use std::{
    env, io,
    path::Path,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use base64::{engine::general_purpose::STANDARD, Engine};
use hmac::{Hmac, Mac};
use reqwest::{Client, Url};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::Sha256;
use sqlx_core::migrate::Migrator;
use sqlx_postgres::PgPoolOptions;

use crate::{
    backfill::Backfill,
    helius::Network,
    queue::{Queue, CONSUMERS},
};

type Error = Box<dyn std::error::Error + Send + Sync>;
type HmacSha256 = Hmac<Sha256>;

#[cfg(test)]
mod tests;

struct Consumer {
    url: Url,
    key: Vec<u8>,
}

impl Consumer {
    fn from_env(name: &str) -> Result<Self, Error> {
        let prefix = format!("CHAIN_INDEXER_{}", name.to_uppercase().replace('-', "_"));
        let url = env::var(format!("{prefix}_URL"))
            .ok()
            .and_then(|value| Url::parse(&value).ok())
            .filter(|url| {
                let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"))
                    || url.host_str() == Some(name);
                (url.scheme() == "https" || url.scheme() == "http" && local)
                    && url.host_str().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.fragment().is_none()
            })
            .ok_or_else(|| io::Error::other(format!("invalid {prefix}_URL")))?;
        let key = env::var(format!("{prefix}_SECRET"))
            .ok()
            .and_then(|value| {
                value
                    .strip_prefix("whsec_")
                    .and_then(|key| STANDARD.decode(key).ok())
            })
            .filter(|key| key.len() >= 24)
            .ok_or_else(|| io::Error::other(format!("invalid {prefix}_SECRET")))?;
        Ok(Self { url, key })
    }
}

struct Worker {
    queue: Queue,
    http: Client,
    rpc: Url,
    consumers: [Consumer; 2],
}

#[derive(Deserialize)]
struct StatusResponse {
    result: StatusList,
}

#[derive(Deserialize)]
struct StatusList {
    value: [Option<SignatureStatus>; 1],
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SignatureStatus {
    slot: i64,
    err: Value,
    confirmation_status: Option<String>,
}

impl Worker {
    async fn poll_status(&self) -> Result<(), Error> {
        let Some((signature, observed_slot)) = self.queue.claim_observation().await? else {
            return Ok(());
        };
        let response: StatusResponse = self
            .http
            .post(self.rpc.clone())
            .json(
                &json!({"jsonrpc":"2.0", "id":1, "method":"getSignatureStatuses",
                "params":[[&signature], {"searchTransactionHistory":true}]}),
            )
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        let [Some(status)] = response.result.value else {
            return Ok(());
        };
        let finalized = status.confirmation_status.as_deref() == Some("finalized");
        let commitments: &[&str] = if status.err.is_null() && status.slot == observed_slot {
            match status.confirmation_status.as_deref() {
                Some("confirmed") => &["confirmed"],
                Some("finalized") => &["confirmed", "finalized"],
                _ => &[],
            }
        } else {
            &[]
        };
        if finalized || !commitments.is_empty() {
            self.queue
                .publish(&signature, observed_slot, commitments, finalized)
                .await?;
        }
        Ok(())
    }

    async fn send_delivery(&self) -> Result<(), Error> {
        let Some(delivery) = self.queue.claim_delivery().await? else {
            return Ok(());
        };
        let target = CONSUMERS
            .iter()
            .position(|name| *name == delivery.consumer)
            .ok_or("unknown chain event consumer")?;
        let consumer = &self.consumers[target];
        let timestamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let id = format!("{}-{}", delivery.event_id, delivery.commitment);
        let signature = sign(&consumer.key, &id, timestamp, &delivery.body)?;
        let result = self
            .http
            .post(consumer.url.clone())
            .header("content-type", "application/json")
            .header("webhook-id", &id)
            .header("webhook-timestamp", timestamp.to_string())
            .header("webhook-signature", signature)
            .body(delivery.body.clone())
            .send()
            .await;
        let successful = result.is_ok_and(|response| response.status().is_success());
        self.queue.finish(&delivery, successful).await?;
        if !successful {
            eprintln!("chain delivery to {} will retry", delivery.consumer);
        }
        Ok(())
    }

    async fn run(self) {
        let mut intervals = tokio::time::interval(Duration::from_secs(1));
        intervals.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            intervals.tick().await;
            let (status, delivery) = tokio::join!(self.poll_status(), self.send_delivery());
            if status.is_err() {
                eprintln!("chain confirmation check could not complete");
            }
            if delivery.is_err() {
                eprintln!("chain delivery worker could not complete a job");
            }
        }
    }
}

fn sign(
    key: &[u8],
    id: &str,
    timestamp: u64,
    body: &str,
) -> Result<String, hmac::digest::InvalidLength> {
    let mut mac = HmacSha256::new_from_slice(key)?;
    mac.update(format!("{id}.{timestamp}.").as_bytes());
    mac.update(body.as_bytes());
    Ok(format!(
        "v1,{}",
        STANDARD.encode(mac.finalize().into_bytes())
    ))
}

pub async fn start(
    network: Network,
    watched_accounts: Vec<String>,
) -> Result<Option<Queue>, Error> {
    let database_url = match env::var("CHAIN_INDEXER_DATABASE_URL") {
        Ok(url) => url,
        Err(env::VarError::NotPresent) => {
            let has_destination = CONSUMERS.iter().any(|name| {
                let prefix = format!("CHAIN_INDEXER_{}", name.to_uppercase().replace('-', "_"));
                env::var_os(format!("{prefix}_URL")).is_some()
                    || env::var_os(format!("{prefix}_SECRET")).is_some()
            });
            if has_destination {
                return Err(io::Error::other(
                    "CHAIN_INDEXER_DATABASE_URL is required for delivery",
                )
                .into());
            }
            return Ok(None);
        }
        Err(_) => return Err(io::Error::other("invalid CHAIN_INDEXER_DATABASE_URL").into()),
    };
    let consumers = [
        Consumer::from_env(CONSUMERS[0])?,
        Consumer::from_env(CONSUMERS[1])?,
    ];
    if consumers[0].key == consumers[1].key || consumers[0].url == consumers[1].url {
        return Err(io::Error::other(
            "chain event consumers require distinct destinations and keys",
        )
        .into());
    }
    // The configured validator is restricted to the project's two supported test networks.
    let rpc = match network {
        Network::SolanaDevnet => Url::parse("https://api.devnet.solana.com")?,
        Network::SolanaLocalnet => {
            let value = env::var("CHAIN_INDEXER_RPC_URL")
                .unwrap_or_else(|_| "http://127.0.0.1:8899".into());
            Url::parse(&value)
                .ok()
                .filter(|url| {
                    url.scheme() == "http"
                        && matches!(
                            url.host_str(),
                            Some("127.0.0.1" | "localhost" | "[::1]" | "validator")
                        )
                        && url.username().is_empty()
                        && url.password().is_none()
                })
                .ok_or_else(|| io::Error::other("invalid localnet CHAIN_INDEXER_RPC_URL"))?
        }
    };
    let db = PgPoolOptions::new()
        .connect(&database_url)
        .await
        .map_err(|_| io::Error::other("could not connect to the chain indexer database"))?;
    let migration_dir = env::var("CHAIN_INDEXER_MIGRATIONS_DIR")
        .unwrap_or_else(|_| "services/chain-indexer/migrations".into());
    Migrator::new(Path::new(&migration_dir))
        .await?
        .run(&db)
        .await?;
    let queue = Queue::new(db, network);
    let http = Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(5))
        .build()?;
    tokio::spawn(
        Backfill::new(queue.clone(), http.clone(), rpc.clone(), network)
            .with_watched_accounts(watched_accounts)
            .run(),
    );
    tokio::spawn(
        Worker {
            queue: queue.clone(),
            http,
            rpc,
            consumers,
        }
        .run(),
    );
    Ok(Some(queue))
}
