use std::{collections::HashSet, time::Duration};

use reqwest::{Client, Url};
use serde::Deserialize;
use serde_json::{json, Value};
use tsix_agent_payments_client::programs::TSIX_AGENT_PAYMENTS_ID;

use crate::{
    helius::{self, Network, Transaction},
    queue::Queue,
};

type Error = Box<dyn std::error::Error + Send + Sync>;
const PAGE_SIZE: usize = 10;

#[cfg(test)]
mod tests;

pub struct Backfill {
    queue: Queue,
    http: Client,
    rpc: Url,
    network: Network,
    program: String,
    watched_accounts: Vec<String>,
}

#[derive(Deserialize)]
struct SignatureInfo {
    signature: String,
    slot: u64,
    err: Value,
}

#[derive(Deserialize)]
struct RpcReply<T> {
    result: T,
}

impl Backfill {
    pub fn new(queue: Queue, http: Client, rpc: Url, network: Network) -> Self {
        Self {
            queue,
            http,
            rpc,
            network,
            program: TSIX_AGENT_PAYMENTS_ID.to_string(),
            watched_accounts: Vec::new(),
        }
    }

    pub fn with_watched_accounts(mut self, watched_accounts: Vec<String>) -> Self {
        self.watched_accounts = watched_accounts;
        self
    }

    async fn request<T: serde::de::DeserializeOwned>(
        &self,
        method: &str,
        params: Value,
    ) -> Result<T, Error> {
        let reply: RpcReply<T> = self
            .http
            .post(self.rpc.clone())
            .json(&json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params}))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(reply.result)
    }

    async fn scan_page(&self) -> Result<(), Error> {
        let mut cursor = self.queue.backfill_cursor(&self.program).await?;
        let mut config = json!({"commitment": "finalized", "limit": PAGE_SIZE});
        if let Some(before) = &cursor.before {
            config["before"] = json!(before);
        }
        let page: Vec<SignatureInfo> = self
            .request("getSignaturesForAddress", json!([&self.program, config]))
            .await?;
        let mut signatures = HashSet::new();
        if page.len() > PAGE_SIZE
            || page.iter().any(|entry| {
                cursor.before.as_ref() == Some(&entry.signature)
                    || !(64..=88).contains(&entry.signature.len())
                    || bs58::decode(&entry.signature).onto(&mut [0; 64]).ok() != Some(64)
                    || !signatures.insert(&entry.signature)
            })
        {
            return Err("invalid signature page".into());
        }
        let boundary = page
            .iter()
            .position(|entry| cursor.checkpoint.as_ref() == Some(&entry.signature));
        if cursor.head.is_none()
            && (boundary == Some(0) || (page.is_empty() && cursor.checkpoint.is_none()))
        {
            return Ok(());
        }
        if page.is_empty() && cursor.checkpoint.is_some() {
            return Err("finalized backfill history did not reach the saved checkpoint".into());
        }
        for entry in page
            .iter()
            .take(boundary.unwrap_or(page.len()))
            .filter(|entry| entry.err.is_null())
        {
            let tx: Transaction = self.request(
                "getTransaction",
                json!([&entry.signature, {"commitment": "finalized", "encoding": "jsonParsed", "maxSupportedTransactionVersion": 0}]),
            ).await?;
            if !tx.matches_successful(&entry.signature, entry.slot) {
                return Err("backfill transaction differs from signature history".into());
            }
            self.queue
                .stage(&helius::decode(&[tx], self.network)?)
                .await?;
        }
        let head = cursor
            .head
            .take()
            .or_else(|| page.first().map(|entry| entry.signature.clone()));
        if boundary.is_some() || page.is_empty() {
            cursor.checkpoint = head;
            cursor.before = None;
        } else {
            cursor.head = head;
            cursor.before = page.last().map(|entry| entry.signature.clone());
        }
        self.queue.advance_backfill(&self.program, &cursor).await?;
        Ok(())
    }

    async fn scan_policy_account(&self, account: &str) -> Result<(), Error> {
        let mut cursor = self.queue.backfill_cursor(account).await?;
        let mut config = json!({"commitment": "finalized", "limit": PAGE_SIZE});
        if let Some(before) = &cursor.before {
            config["before"] = json!(before);
        }
        let page: Vec<SignatureInfo> = self
            .request("getSignaturesForAddress", json!([account, config]))
            .await?;
        let mut signatures = HashSet::new();
        if page.len() > PAGE_SIZE
            || page.iter().any(|entry| {
                cursor.before.as_ref() == Some(&entry.signature)
                    || !(64..=88).contains(&entry.signature.len())
                    || bs58::decode(&entry.signature).onto(&mut [0; 64]).ok() != Some(64)
                    || !signatures.insert(&entry.signature)
            })
        {
            return Err("invalid signature page".into());
        }
        let boundary = page
            .iter()
            .position(|entry| cursor.checkpoint.as_ref() == Some(&entry.signature));
        if cursor.head.is_none()
            && (boundary == Some(0) || (page.is_empty() && cursor.checkpoint.is_none()))
        {
            return Ok(());
        }
        if page.is_empty() && cursor.checkpoint.is_some() {
            return Err("finalized backfill history did not reach the saved checkpoint".into());
        }
        for entry in page
            .iter()
            .take(boundary.unwrap_or(page.len()))
            .filter(|entry| entry.err.is_null())
        {
            let info: Value = self
                .request(
                    "getAccountInfo",
                    json!([account, {"commitment": "finalized", "encoding": "base64"}]),
                )
                .await?;
            let context_slot = info
                .pointer("/context/slot")
                .and_then(Value::as_u64)
                .ok_or("missing context slot in getAccountInfo reply")?;
            let value = info
                .get("value")
                .ok_or("missing value in getAccountInfo reply")?;
            let (data_base64, lamports) = if value.is_null() {
                (String::new(), 0)
            } else {
                if value.get("owner").and_then(Value::as_str) != Some(helius::SWIG_PROGRAM_ID) {
                    continue;
                }
                let data_base64 = match value
                    .get("data")
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                {
                    Some([Value::String(data), Value::String(encoding)])
                        if encoding == "base64" =>
                    {
                        data.clone()
                    }
                    _ => return Err("malformed base64 data in getAccountInfo reply".into()),
                };
                let lamports = value
                    .get("lamports")
                    .and_then(Value::as_u64)
                    .ok_or("missing lamports in getAccountInfo reply")?;
                (data_base64, lamports)
            };
            let event = helius::policy_account_changed_event(
                self.network,
                entry.signature.clone(),
                context_slot.max(entry.slot),
                0,
                account.to_owned(),
                "finalized",
                data_base64,
                lamports,
            )?;
            self.queue.stage(&[event]).await?;
        }
        let head = cursor
            .head
            .take()
            .or_else(|| page.first().map(|entry| entry.signature.clone()));
        if boundary.is_some() || page.is_empty() {
            cursor.checkpoint = head;
            cursor.before = None;
        } else {
            cursor.head = head;
            cursor.before = page.last().map(|entry| entry.signature.clone());
        }
        self.queue.advance_backfill(account, &cursor).await?;
        Ok(())
    }

    pub async fn run(self) {
        let mut interval = tokio::time::interval(Duration::from_secs(20));
        interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            interval.tick().await;
            if let Err(error) = self.scan_page().await {
                if error.is::<reqwest::Error>() || error.is::<sqlx_core::Error>() {
                    eprintln!("chain backfill scan could not complete; will retry");
                } else {
                    eprintln!("chain backfill scan will retry: {error}");
                }
            }
            for account in &self.watched_accounts {
                if let Err(error) = self.scan_policy_account(account).await {
                    if error.is::<reqwest::Error>() || error.is::<sqlx_core::Error>() {
                        eprintln!("policy account backfill scan could not complete; will retry");
                    } else {
                        eprintln!("policy account backfill scan will retry: {error}");
                    }
                }
            }
        }
    }
}
