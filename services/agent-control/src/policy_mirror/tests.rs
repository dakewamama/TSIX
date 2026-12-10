use std::{
    future::{pending, Future},
    pin::pin,
    sync::{
        atomic::{AtomicUsize, Ordering},
        Mutex,
    },
    task::{Context, Poll, Waker},
};

use super::*;

const ACCOUNT: Address = Address([7; 32]);
const OTHER_ACCOUNT: Address = Address([8; 32]);
const MINT: Address = Address([1; 32]);

fn active(per_payment_limit: u64, available: u64, committed: u64) -> PolicyState {
    PolicyState::Active(PolicyRecord {
        mints: vec![MintBudget {
            mint: MINT,
            per_payment_limit,
            available,
            committed,
            settled: 250_000,
        }],
        max_priority_fee_lamports: 5_000,
    })
}

fn finalized(slot: u64, state: PolicyState) -> AccountSnapshot {
    AccountSnapshot {
        account: ACCOUNT,
        slot: Slot(slot),
        commitment: Commitment::Finalized,
        state,
    }
}

struct Source {
    reply: Result<AccountSnapshot, SourceError>,
    calls: AtomicUsize,
}

impl Source {
    fn new(reply: Result<AccountSnapshot, SourceError>) -> Self {
        Self {
            reply,
            calls: AtomicUsize::new(0),
        }
    }
}

impl PolicySource for Source {
    fn read_finalized(
        &self,
        _account: Address,
    ) -> impl Future<Output = Result<AccountSnapshot, SourceError>> + Send {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let reply = self.reply.clone();
        async move { reply }
    }
}

struct Stalled;

impl PolicySource for Stalled {
    fn read_finalized(
        &self,
        _account: Address,
    ) -> impl Future<Output = Result<AccountSnapshot, SourceError>> + Send {
        pending()
    }
}

#[tokio::test]
async fn fresh_mirror_is_served_up_to_the_lag_bound_without_rpc() {
    let mirror = Mutex::new(PolicyMirror::new(2, Slot(100)));
    let source = Source::new(Err(SourceError::Unreachable));
    {
        let mut mirror = mirror.lock().unwrap();
        assert_eq!(
            mirror.deliver(finalized(100, active(800_000, 1_000_000, 0))),
            Delivery::Applied
        );
        mirror.observe(Slot(102));
    }

    let read = read_policy(&mirror, &source, ACCOUNT).await;

    assert_eq!(
        read,
        Read::Mirror {
            snapshot: finalized(100, active(800_000, 1_000_000, 0)),
            watermark: Slot(102),
        }
    );
    assert_eq!(source.calls.load(Ordering::SeqCst), 0);
    assert_eq!(
        read.authorize(),
        Ok(PolicySnapshot {
            mints: vec![MintLimit {
                mint: MINT,
                per_payment_limit: 800_000,
            }],
            max_priority_fee_lamports: 5_000,
        })
    );
}

#[tokio::test]
async fn stale_mirror_reads_rpc_and_fails_closed_when_rpc_fails() {
    let mirror = Mutex::new(PolicyMirror::new(2, Slot(100)));
    let source = Source::new(Err(SourceError::Unreachable));
    {
        let mut mirror = mirror.lock().unwrap();
        mirror.deliver(finalized(100, active(800_000, 1_000_000, 0)));
        mirror.observe(Slot(103));
    }

    let read = read_policy(&mirror, &source, ACCOUNT).await;

    assert_eq!(source.calls.load(Ordering::SeqCst), 1);
    assert_eq!(
        read,
        Read::Unavailable {
            reason: Unavailable::SourceFailed(SourceError::Unreachable),
            watermark: Slot(103),
        }
    );
    assert_eq!(
        read.authorize(),
        Err(Refusal::Unavailable(Unavailable::SourceFailed(
            SourceError::Unreachable
        )))
    );
    assert_eq!(
        mirror.lock().unwrap().cached(&ACCOUNT),
        Some(&finalized(100, active(800_000, 1_000_000, 0)))
    );
}

#[tokio::test]
async fn mirror_miss_reads_rpc_once_then_serves_from_the_mirror() {
    let mirror = Mutex::new(PolicyMirror::new(2, Slot(105)));
    let source = Source::new(Ok(finalized(105, active(300_000, 1_000_000, 0))));

    let first = read_policy(&mirror, &source, ACCOUNT).await;
    let second = read_policy(&mirror, &source, ACCOUNT).await;

    assert_eq!(
        first,
        Read::Rpc {
            snapshot: finalized(105, active(300_000, 1_000_000, 0)),
            watermark: Slot(105),
            divergent: false,
        }
    );
    assert_eq!(
        second,
        Read::Mirror {
            snapshot: finalized(105, active(300_000, 1_000_000, 0)),
            watermark: Slot(105),
        }
    );
    assert_eq!(source.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn rpc_wins_when_it_diverges_from_the_mirror() {
    let mirror = Mutex::new(PolicyMirror::new(2, Slot(100)));
    let source = Source::new(Ok(finalized(110, PolicyState::Revoked)));
    {
        let mut mirror = mirror.lock().unwrap();
        mirror.deliver(finalized(100, active(800_000, 1_000_000, 0)));
        mirror.observe(Slot(110));
    }

    let read = read_policy(&mirror, &source, ACCOUNT).await;

    assert_eq!(
        read,
        Read::Rpc {
            snapshot: finalized(110, PolicyState::Revoked),
            watermark: Slot(110),
            divergent: true,
        }
    );
    assert_eq!(read.authorize(), Err(Refusal::Revoked));
    assert_eq!(
        mirror.lock().unwrap().cached(&ACCOUNT),
        Some(&finalized(110, PolicyState::Revoked))
    );
}

#[tokio::test]
async fn rpc_snapshot_older_than_the_watermark_is_refused() {
    let mirror = Mutex::new(PolicyMirror::new(2, Slot(110)));
    let source = Source::new(Ok(finalized(108, active(800_000, 1_000_000, 0))));

    let read = read_policy(&mirror, &source, ACCOUNT).await;

    assert_eq!(
        read,
        Read::Unavailable {
            reason: Unavailable::BehindWatermark {
                snapshot: Slot(108),
                watermark: Slot(110),
            },
            watermark: Slot(110),
        }
    );
    assert_eq!(mirror.lock().unwrap().cached(&ACCOUNT), None);
}

#[test]
fn watermark_advanced_during_the_rpc_read_refuses_the_older_snapshot() {
    let mut mirror = PolicyMirror::new(2, Slot(120));
    mirror.deliver(finalized(117, active(800_000, 1_000_000, 0)));
    assert_eq!(mirror.request(ACCOUNT), Lookup::Fallback);
    mirror.observe(Slot(124));

    let read = mirror.finish_rpc(ACCOUNT, Ok(finalized(122, PolicyState::Closed)));

    assert_eq!(
        read,
        Read::Unavailable {
            reason: Unavailable::BehindWatermark {
                snapshot: Slot(122),
                watermark: Slot(124),
            },
            watermark: Slot(124),
        }
    );
    assert_eq!(
        mirror.cached(&ACCOUNT),
        Some(&finalized(117, active(800_000, 1_000_000, 0)))
    );
}

#[test]
fn rpc_snapshot_older_than_a_delivery_made_during_the_read_is_refused() {
    let mut mirror = PolicyMirror::new(2, Slot(126));
    mirror.deliver(finalized(120, active(800_000, 1_000_000, 0)));
    assert_eq!(mirror.request(ACCOUNT), Lookup::Fallback);
    assert_eq!(
        mirror.deliver(finalized(130, PolicyState::Revoked)),
        Delivery::Applied
    );

    let read = mirror.finish_rpc(ACCOUNT, Ok(finalized(127, active(800_000, 1_000_000, 0))));

    assert_eq!(
        read,
        Read::Unavailable {
            reason: Unavailable::BehindMirror {
                snapshot: Slot(127),
                mirror: Slot(130),
            },
            watermark: Slot(126),
        }
    );
    assert_eq!(
        mirror.cached(&ACCOUNT),
        Some(&finalized(130, PolicyState::Revoked))
    );
}

#[test]
fn slot_regressions_are_ignored() {
    let mut mirror = PolicyMirror::new(2, Slot(100));
    assert_eq!(
        mirror.deliver(finalized(100, active(800_000, 1_000_000, 0))),
        Delivery::Applied
    );
    assert_eq!(
        mirror.deliver(finalized(90, PolicyState::Revoked)),
        Delivery::IgnoredRegression
    );
    assert_eq!(
        mirror.deliver(finalized(100, PolicyState::Closed)),
        Delivery::IgnoredRegression
    );
    mirror.observe(Slot(110));
    mirror.observe(Slot(105));

    assert_eq!(mirror.watermark(), Slot(110));
    assert_eq!(
        mirror.cached(&ACCOUNT),
        Some(&finalized(100, active(800_000, 1_000_000, 0)))
    );
}

#[test]
fn confirmed_snapshots_never_enter_the_mirror_or_answer_a_fallback() {
    let mut mirror = PolicyMirror::new(2, Slot(100));
    let confirmed = AccountSnapshot {
        commitment: Commitment::Confirmed,
        ..finalized(101, active(800_000, 1_000_000, 0))
    };
    assert_eq!(mirror.deliver(confirmed.clone()), Delivery::NotFinalized);
    assert_eq!(mirror.request(ACCOUNT), Lookup::Fallback);

    let read = mirror.finish_rpc(ACCOUNT, Ok(confirmed));

    assert_eq!(
        read,
        Read::Unavailable {
            reason: Unavailable::NotFinalized,
            watermark: Slot(100),
        }
    );
    assert_eq!(mirror.cached(&ACCOUNT), None);
}

#[test]
fn rpc_snapshot_for_another_account_is_refused() {
    let mut mirror = PolicyMirror::new(2, Slot(100));
    assert_eq!(mirror.request(ACCOUNT), Lookup::Fallback);
    let snapshot = AccountSnapshot {
        account: OTHER_ACCOUNT,
        ..finalized(100, active(800_000, 1_000_000, 0))
    };

    assert_eq!(
        mirror.finish_rpc(ACCOUNT, Ok(snapshot)),
        Read::Unavailable {
            reason: Unavailable::WrongAccount,
            watermark: Slot(100),
        }
    );
}

#[test]
fn mirror_converges_once_the_tip_is_delivered_and_observed() {
    let mut mirror = PolicyMirror::new(1, Slot(1));
    for slot in 2..=4 {
        mirror.observe(Slot(slot));
    }
    mirror.deliver(finalized(3, active(800_000, 1_000_000, 0)));
    assert_eq!(
        mirror.request(ACCOUNT),
        Lookup::Served(Read::Mirror {
            snapshot: finalized(3, active(800_000, 1_000_000, 0)),
            watermark: Slot(4),
        })
    );
    mirror.observe(Slot(5));
    assert_eq!(mirror.request(ACCOUNT), Lookup::Fallback);
    assert_eq!(
        mirror.finish_rpc(ACCOUNT, Err(SourceError::Undecodable)),
        Read::Unavailable {
            reason: Unavailable::SourceFailed(SourceError::Undecodable),
            watermark: Slot(5),
        }
    );

    mirror.deliver(finalized(5, PolicyState::Closed));

    assert_eq!(
        mirror.request(ACCOUNT),
        Lookup::Served(Read::Mirror {
            snapshot: finalized(5, PolicyState::Closed),
            watermark: Slot(5),
        })
    );
}

#[test]
fn a_second_request_during_a_fallback_fails_closed() {
    let mut mirror = PolicyMirror::new(2, Slot(100));
    assert_eq!(mirror.request(ACCOUNT), Lookup::Fallback);

    assert_eq!(
        mirror.request(ACCOUNT),
        Lookup::InFlight(Read::Unavailable {
            reason: Unavailable::FallbackInFlight,
            watermark: Slot(100),
        })
    );
    assert_eq!(mirror.request(OTHER_ACCOUNT), Lookup::Fallback);
}

#[test]
fn finishing_without_a_pending_fallback_is_refused() {
    let mut mirror = PolicyMirror::new(2, Slot(100));

    assert_eq!(
        mirror.finish_rpc(ACCOUNT, Ok(finalized(100, PolicyState::Closed))),
        Read::Unavailable {
            reason: Unavailable::NoFallbackPending,
            watermark: Slot(100),
        }
    );
    assert_eq!(mirror.cached(&ACCOUNT), None);
}

#[test]
fn dropped_fallback_is_completed_as_cancelled() {
    let mirror = Mutex::new(PolicyMirror::new(2, Slot(100)));
    {
        let mut read = pin!(read_policy(&mirror, &Stalled, ACCOUNT));
        let mut context = Context::from_waker(Waker::noop());
        assert!(matches!(read.as_mut().poll(&mut context), Poll::Pending));
    }

    assert_eq!(mirror.lock().unwrap().request(ACCOUNT), Lookup::Fallback);
}

#[test]
fn authorize_limits_each_mint_to_its_uncommitted_amount() {
    let read = Read::Mirror {
        snapshot: finalized(100, active(800_000, 1_000_000, 400_000)),
        watermark: Slot(100),
    };

    assert_eq!(
        read.authorize(),
        Ok(PolicySnapshot {
            mints: vec![MintLimit {
                mint: MINT,
                per_payment_limit: 600_000,
            }],
            max_priority_fee_lamports: 5_000,
        })
    );
}

#[test]
fn authorize_refuses_a_closed_account_and_overcommitted_budget() {
    let closed = Read::Rpc {
        snapshot: finalized(100, PolicyState::Closed),
        watermark: Slot(100),
        divergent: false,
    };
    let overcommitted = Read::Mirror {
        snapshot: finalized(100, active(800_000, 1_000_000, 1_000_001)),
        watermark: Slot(100),
    };

    assert_eq!(closed.authorize(), Err(Refusal::Closed));
    assert_eq!(
        overcommitted.authorize(),
        Err(Refusal::CommittedExceedsAvailable { mint: MINT })
    );
}
