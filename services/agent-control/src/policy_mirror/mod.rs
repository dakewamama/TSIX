//! Slot-tagged policy mirror with an RPC fallback (AC-04).
//!
//! The on-chain policy account is authoritative. The mirror caches the latest finalized snapshot
//! of each account and serves a precheck only while it is within `max_lag` slots of the latest
//! observed finalized slot (the watermark). A missing or stale snapshot triggers one RPC read, and
//! anything that cannot be verified against the watermark is refused.
//!
//! The rules follow `docs/formal/PolicyMirror.tla`. Each transition names the model action it
//! implements: `Observe`, `Deliver`, `Request` and `FinishRPC`.

pub(crate) mod rpc;
pub(crate) mod swig_account;
#[cfg(test)]
mod tests;

pub use rpc::{rpc_url, RpcPolicySource};
pub use swig_account::RoleBinding;

use std::{
    collections::{HashMap, HashSet},
    future::Future,
    sync::{Arc, Mutex, MutexGuard},
};

use crate::inspection::{Address, MintLimit, PolicySnapshot};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Slot(pub u64);

/// Only `Finalized` snapshots enter the mirror or answer a fallback. The model assumes finalized
/// history is immutable; a confirmed snapshot can still be rolled back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Commitment {
    Confirmed,
    Finalized,
}

/// One mint's budget at the snapshot slot, in integer base units of `mint`. `available` and
/// `settled` come from the account; `committed` is reserved by executions not yet finalized.
/// `window_slots` is the length of a recurring limit's window, or `None` for a limit that never
/// resets.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MintBudget {
    pub mint: Address,
    pub per_payment_limit: u64,
    pub available: u64,
    pub committed: u64,
    pub settled: u64,
    pub window_slots: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyRecord {
    pub mints: Vec<MintBudget>,
    pub max_priority_fee_lamports: u64,
}

/// The model's `Policies`. A finalized closure is a valid snapshot that denies every request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PolicyState {
    Active(PolicyRecord),
    Revoked,
    Closed,
}

/// The model's `Snapshot(slot, policy)`, scoped to one policy account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountSnapshot {
    pub account: Address,
    pub slot: Slot,
    pub commitment: Commitment,
    pub state: PolicyState,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceError {
    Unreachable,
    Undecodable,
    Cancelled,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    SourceFailed(SourceError),
    NotFinalized,
    WrongAccount,
    BehindWatermark {
        snapshot: Slot,
        watermark: Slot,
    },
    BehindMirror {
        snapshot: Slot,
        mirror: Slot,
    },
    NoFallbackPending,
    FallbackInFlight,
    MirrorPoisoned,
    /// The mirror already tracks `capacity` accounts. Entries are never evicted, so a new
    /// account is refused.
    CapacityExhausted,
}

/// Rejected `PolicyMirror::new` arguments.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigError {
    /// The model's `Init` observes slot 1; slot 0 is never a finalized observation.
    ZeroWatermark,
    ZeroCapacity,
}

/// The model's `result`. Only `Mirror` and `Rpc` carry a policy.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Read {
    Mirror {
        snapshot: AccountSnapshot,
        watermark: Slot,
    },
    Rpc {
        snapshot: AccountSnapshot,
        watermark: Slot,
        /// The RPC snapshot replaced a cached snapshot whose policy differed.
        divergent: bool,
    },
    Unavailable {
        reason: Unavailable,
        watermark: Slot,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    Unavailable(Unavailable),
    Revoked,
    Closed,
    CommittedExceedsAvailable { mint: Address },
    DuplicateMint { mint: Address },
}

impl Read {
    /// Fails closed: only a fresh mirror read or a verified RPC read of an active policy yields a
    /// precheck policy. Each mint's limit is the smaller of its per-payment limit and the amount
    /// not yet committed. A record that lists a mint twice is refused, as is any mint whose
    /// committed amount exceeds its available amount.
    pub fn authorize(&self) -> Result<PolicySnapshot, Refusal> {
        let snapshot = match self {
            Read::Mirror { snapshot, .. } | Read::Rpc { snapshot, .. } => snapshot,
            Read::Unavailable { reason, .. } => return Err(Refusal::Unavailable(*reason)),
        };
        let record = match &snapshot.state {
            PolicyState::Active(record) => record,
            PolicyState::Revoked => return Err(Refusal::Revoked),
            PolicyState::Closed => return Err(Refusal::Closed),
        };
        let mut mints = Vec::with_capacity(record.mints.len());
        let mut seen = HashSet::with_capacity(record.mints.len());
        for budget in &record.mints {
            if !seen.insert(budget.mint) {
                return Err(Refusal::DuplicateMint { mint: budget.mint });
            }
            let uncommitted = budget
                .available
                .checked_sub(budget.committed)
                .ok_or(Refusal::CommittedExceedsAvailable { mint: budget.mint })?;
            mints.push(MintLimit {
                mint: budget.mint,
                per_payment_limit: budget.per_payment_limit.min(uncommitted),
            });
        }
        Ok(PolicySnapshot {
            mints,
            max_priority_fee_lamports: record.max_priority_fee_lamports,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delivery {
    Applied,
    IgnoredRegression,
    NotFinalized,
    CapacityExhausted,
}

/// Decoded `policy_account_changed` payload delivered by the chain indexer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolicyAccountChange {
    pub account: Address,
    pub slot: Slot,
    pub commitment: Commitment,
    pub data: Vec<u8>,
    pub lamports: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IngestOutcome {
    Applied,
    IgnoredUnbound,
    IgnoredNotFinalized,
    IgnoredStaleSlot,
    CapacityExhausted,
    DecodeFailed(swig_account::SwigDecodeError),
}

/// Shared handle allowing the chain-event inbox to push `policy_account_changed` updates into the
/// same [`PolicyMirror`] read by prechecks and budget queries.
#[derive(Clone)]
pub struct PolicyMirrorFeed {
    mirror: Arc<Mutex<PolicyMirror>>,
    roles: Arc<HashMap<Address, RoleBinding>>,
}

impl PolicyMirrorFeed {
    pub fn new(mirror: Arc<Mutex<PolicyMirror>>, roles: HashMap<Address, RoleBinding>) -> Self {
        Self {
            mirror,
            roles: Arc::new(roles),
        }
    }

    pub fn ingest(&self, change: &PolicyAccountChange) -> Result<IngestOutcome, Unavailable> {
        let mut mirror = self.mirror.lock().map_err(|_| Unavailable::MirrorPoisoned)?;
        Ok(mirror.ingest_change(change, &self.roles))
    }

    pub fn observe(&self, slot: Slot) -> Result<(), Unavailable> {
        let mut mirror = self.mirror.lock().map_err(|_| Unavailable::MirrorPoisoned)?;
        mirror.observe(slot);
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lookup {
    Served(Read),
    Fallback,
    InFlight(Read),
    Refused(Read),
}

#[derive(Default)]
struct Entry {
    snapshot: Option<AccountSnapshot>,
    pending: bool,
}

/// An entry exists only while it holds a cached snapshot or a pending fallback. At most
/// `capacity` entries exist. Entries are never evicted, because dropping a cached snapshot would
/// let a later RPC read move that account's slot backwards (`NeverRollBack`).
pub struct PolicyMirror {
    max_lag: u64,
    watermark: Slot,
    capacity: usize,
    entries: HashMap<Address, Entry>,
}

impl PolicyMirror {
    /// `Init`: the mirror starts empty at an observed finalized slot, which must be positive.
    pub fn new(max_lag: u64, watermark: Slot, capacity: usize) -> Result<Self, ConfigError> {
        if watermark.0 == 0 {
            return Err(ConfigError::ZeroWatermark);
        }
        if capacity == 0 {
            return Err(ConfigError::ZeroCapacity);
        }
        Ok(Self {
            max_lag,
            watermark,
            capacity,
            entries: HashMap::new(),
        })
    }

    pub fn tracked(&self) -> usize {
        self.entries.len()
    }

    /// The entry for `account`, inserting an empty one only when there is room.
    fn entry_or_insert(&mut self, account: Address) -> Option<&mut Entry> {
        if !self.entries.contains_key(&account) && self.entries.len() >= self.capacity {
            return None;
        }
        Some(self.entries.entry(account).or_default())
    }

    pub fn watermark(&self) -> Slot {
        self.watermark
    }

    pub fn cached(&self, account: &Address) -> Option<&AccountSnapshot> {
        self.entries.get(account)?.snapshot.as_ref()
    }

    /// `Observe(slot)`: the watermark comes from a finalized-slot source separate from deliveries
    /// and never moves backwards.
    pub fn observe(&mut self, slot: Slot) {
        if slot > self.watermark {
            self.watermark = slot;
        }
    }

    /// `Deliver(slot)`: a finalized snapshot replaces the cache only when it is newer. Duplicate,
    /// reordered and older deliveries are ignored (`NeverRollBack`).
    pub fn deliver(&mut self, snapshot: AccountSnapshot) -> Delivery {
        if snapshot.commitment != Commitment::Finalized {
            return Delivery::NotFinalized;
        }
        let Some(entry) = self.entry_or_insert(snapshot.account) else {
            return Delivery::CapacityExhausted;
        };
        if entry
            .snapshot
            .as_ref()
            .is_some_and(|cached| snapshot.slot <= cached.slot)
        {
            return Delivery::IgnoredRegression;
        }
        entry.snapshot = Some(snapshot);
        Delivery::Applied
    }

    /// Ingests a `policy_account_changed` indexer event. Only `Finalized` events with a positive
    /// slot advance the watermark and update bound accounts; stale or out-of-order slots are
    /// ignored without rolling back the mirror (`NeverRollBack`).
    pub fn ingest_change(
        &mut self,
        change: &PolicyAccountChange,
        roles: &HashMap<Address, RoleBinding>,
    ) -> IngestOutcome {
        if change.commitment != Commitment::Finalized {
            return IngestOutcome::IgnoredNotFinalized;
        }
        if change.slot.0 == 0 {
            return IngestOutcome::IgnoredStaleSlot;
        }
        self.observe(change.slot);
        let Some(&binding) = roles.get(&change.account) else {
            return IngestOutcome::IgnoredUnbound;
        };
        if self
            .cached(&change.account)
            .is_some_and(|cached| change.slot <= cached.slot)
        {
            return IngestOutcome::IgnoredStaleSlot;
        }
        let state = if change.lamports == 0 && change.data.is_empty() {
            PolicyState::Closed
        } else {
            match swig_account::decode_role(&change.data, binding, change.slot) {
                Ok(state) => state,
                Err(error) => return IngestOutcome::DecodeFailed(error),
            }
        };
        match self.deliver(AccountSnapshot {
            account: change.account,
            slot: change.slot,
            commitment: Commitment::Finalized,
            state,
        }) {
            Delivery::Applied => IngestOutcome::Applied,
            Delivery::IgnoredRegression => IngestOutcome::IgnoredStaleSlot,
            Delivery::NotFinalized => IngestOutcome::IgnoredNotFinalized,
            Delivery::CapacityExhausted => IngestOutcome::CapacityExhausted,
        }
    }

    /// `Request`: serve the cache when `Fresh`, otherwise mark a fallback pending. The model
    /// disables `Request` while a fallback is pending, so a concurrent request is refused. A new
    /// account needs an entry to hold the pending flag and is refused when the mirror is full.
    pub fn request(&mut self, account: Address) -> Lookup {
        let watermark = self.watermark;
        let max_lag = self.max_lag;
        let Some(entry) = self.entry_or_insert(account) else {
            return Lookup::Refused(Read::Unavailable {
                reason: Unavailable::CapacityExhausted,
                watermark,
            });
        };
        if entry.pending {
            return Lookup::InFlight(Read::Unavailable {
                reason: Unavailable::FallbackInFlight,
                watermark,
            });
        }
        if let Some(snapshot) = &entry.snapshot {
            // `Fresh == mirror.slot > 0 /\ watermark <= mirror.slot + MaxLag`.
            if snapshot.slot.0 > 0 && watermark.0 <= snapshot.slot.0.saturating_add(max_lag) {
                return Lookup::Served(Read::Mirror {
                    snapshot: snapshot.clone(),
                    watermark,
                });
            }
        }
        entry.pending = true;
        Lookup::Fallback
    }

    /// `FinishRPC(slot)`: accept the RPC snapshot only when it is finalized, for this account, at
    /// or after the current watermark and at or after the cached slot. It then replaces the cache.
    /// Anything else is unavailable and leaves the cache unchanged. An entry left with neither a
    /// snapshot nor a pending fallback is removed.
    pub fn finish_rpc(
        &mut self,
        account: Address,
        outcome: Result<AccountSnapshot, SourceError>,
    ) -> Read {
        let watermark = self.watermark;
        let entry = match self.entries.get_mut(&account) {
            Some(entry) if entry.pending => entry,
            _ => {
                return Read::Unavailable {
                    reason: Unavailable::NoFallbackPending,
                    watermark,
                }
            }
        };
        entry.pending = false;
        let read = Self::complete(entry, account, watermark, outcome);
        if entry.snapshot.is_none() {
            self.entries.remove(&account);
        }
        read
    }

    fn complete(
        entry: &mut Entry,
        account: Address,
        watermark: Slot,
        outcome: Result<AccountSnapshot, SourceError>,
    ) -> Read {
        let unavailable = |reason| Read::Unavailable { reason, watermark };
        let snapshot = match outcome {
            Ok(snapshot) => snapshot,
            Err(error) => return unavailable(Unavailable::SourceFailed(error)),
        };
        if snapshot.commitment != Commitment::Finalized {
            return unavailable(Unavailable::NotFinalized);
        }
        if snapshot.account != account {
            return unavailable(Unavailable::WrongAccount);
        }
        if snapshot.slot < watermark {
            return unavailable(Unavailable::BehindWatermark {
                snapshot: snapshot.slot,
                watermark,
            });
        }
        let divergent = match &entry.snapshot {
            Some(cached) if snapshot.slot < cached.slot => {
                return unavailable(Unavailable::BehindMirror {
                    snapshot: snapshot.slot,
                    mirror: cached.slot,
                })
            }
            Some(cached) => cached.state != snapshot.state,
            None => false,
        };
        entry.snapshot = Some(snapshot.clone());
        Read::Rpc {
            snapshot,
            watermark,
            divergent,
        }
    }
}

/// Reads a policy account over RPC at finalized commitment.
pub trait PolicySource {
    fn read_finalized(
        &self,
        account: Address,
    ) -> impl Future<Output = Result<AccountSnapshot, SourceError>> + Send;
}

/// The `Observe` input: the latest finalized slot, read separately from account snapshots.
pub trait WatermarkSource {
    fn finalized_slot(&self) -> impl Future<Output = Result<Slot, SourceError>> + Send;
}

/// Runs `Request` and, on a miss or stale cache, one `FinishRPC` against `source`. If the caller
/// drops this future mid-read, the fallback finishes as cancelled so it never stays pending
/// (`EveryFallbackCompletes`).
pub async fn read_policy<S: PolicySource>(
    mirror: &Mutex<PolicyMirror>,
    source: &S,
    account: Address,
) -> Read {
    match lock(mirror).map(|mut mirror| mirror.request(account)) {
        Ok(Lookup::Served(read) | Lookup::InFlight(read) | Lookup::Refused(read)) => return read,
        Ok(Lookup::Fallback) => {}
        Err(read) => return read,
    }
    let mut fallback = PendingFallback {
        mirror,
        account,
        done: false,
    };
    let outcome = source.read_finalized(account).await;
    fallback.done = true;
    match lock(mirror) {
        Ok(mut mirror) => mirror.finish_rpc(account, outcome),
        Err(read) => read,
    }
}

fn lock(mirror: &Mutex<PolicyMirror>) -> Result<MutexGuard<'_, PolicyMirror>, Read> {
    mirror.lock().map_err(|poisoned| Read::Unavailable {
        reason: Unavailable::MirrorPoisoned,
        watermark: poisoned.get_ref().watermark,
    })
}

struct PendingFallback<'a> {
    mirror: &'a Mutex<PolicyMirror>,
    account: Address,
    done: bool,
}

impl Drop for PendingFallback<'_> {
    fn drop(&mut self) {
        if self.done {
            return;
        }
        if let Ok(mut mirror) = self.mirror.lock() {
            mirror.finish_rpc(self.account, Err(SourceError::Cancelled));
        }
    }
}
