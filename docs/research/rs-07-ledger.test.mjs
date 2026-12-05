import assert from "node:assert/strict";
import { execFileSync, spawn } from "node:child_process";
import { randomUUID } from "node:crypto";
import { once } from "node:events";
import { readFile } from "node:fs/promises";
import { createInterface } from "node:readline";
import { test } from "node:test";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const compose = [
  "compose", "-p", "tsix-rs07-form", "-f",
  fileURLToPath(new URL("./rs-07-formance.compose.yaml", import.meta.url)),
];
const rpcURL = "https://api.devnet.solana.com";
const asset = "TESTUSD/6";
const readJSON = async (path) => JSON.parse(await readFile(new URL(path, import.meta.url), "utf8"));

async function send(url, { method = "GET", body, key } = {}) {
  const headers = {};
  if (body !== undefined) headers["Content-Type"] = "application/json";
  if (key) headers["Idempotency-Key"] = key;
  const controller = new AbortController();
  const timeout = setTimeout(() => controller.abort(), 20_000);
  try {
    const response = await fetch(url, {
      method, headers, body: body === undefined ? undefined : JSON.stringify(body), signal: controller.signal,
    });
    return { status: response.status, json: response.status === 204 ? null : await response.json() };
  } finally {
    clearTimeout(timeout);
  }
}

async function readFinalizedSettlement() {
  const deployment = await readJSON("../../deploy/devnet/capstone.json");
  const events = await readJSON("../../services/chain-indexer/tests/fixtures/capstone-devnet-events.json");
  const event = events.find(({ type }) => type === "payment_executed");
  assert.equal(event.network, "solana-devnet");
  assert.equal(event.program, deployment.programId);
  const response = await send(rpcURL, {
    method: "POST",
    body: {
      jsonrpc: "2.0", id: 1, method: "getTransaction",
      params: [event.signature, { commitment: "finalized", encoding: "jsonParsed", maxSupportedTransactionVersion: 0 }],
    },
  });
  assert.equal(response.status, 200);
  assert.equal(response.json.error, undefined);
  const tx = response.json.result;
  assert.ok(tx, "the recorded transaction must be readable at finalized commitment");
  assert.equal(String(tx.slot), event.slot);
  assert.equal(tx.transaction.signatures[0], event.signature);
  assert.equal(tx.meta.err, null);
  assert.ok(tx.transaction.message.instructions.some(({ programId }) => programId === deployment.programId));

  function delta(pubkey, owner) {
    const index = tx.transaction.message.accountKeys.findIndex((account) => account.pubkey === pubkey);
    assert.ok(index >= 0, "expected token account is present");
    const pre = tx.meta.preTokenBalances.find((balance) => balance.accountIndex === index);
    const post = tx.meta.postTokenBalances.find((balance) => balance.accountIndex === index);
    for (const balance of [pre, post]) {
      assert.equal(balance.mint, event.data.asset);
      assert.equal(balance.owner, owner);
      assert.equal(balance.uiTokenAmount.decimals, deployment.decimals);
    }
    return BigInt(post.uiTokenAmount.amount) - BigInt(pre.uiTokenAmount.amount);
  }
  const credit = delta(deployment.destination, event.data.merchant);
  const debit = delta(deployment.source, event.data.owner);
  assert.equal(credit, BigInt(event.data.amount));
  assert.equal(debit, -credit);
  assert.ok(credit > 0n && credit <= BigInt(Number.MAX_SAFE_INTEGER));
  return { ...event, credit, debit };
}

async function withRolledBackApplicationWrite(postSettlement) {
  const process = spawn("docker", [
    ...compose, "exec", "-T", "postgres",
    "psql", "-X", "-qAt", "-v", "ON_ERROR_STOP=1", "-U", "ledger", "-d", "ledger",
  ], { stdio: ["pipe", "pipe", "inherit"], windowsHide: true, timeout: 25_000 });
  const finished = once(process, "close");
  const lines = createInterface({ input: process.stdout });
  const output = lines[Symbol.asyncIterator]();
  try {
    process.stdin.write("CREATE TEMP TABLE payment_commitment (settled boolean); BEGIN;\n"
      + "INSERT INTO payment_commitment VALUES (true); SELECT count(*) FROM payment_commitment;\n");
    assert.equal((await output.next()).value, "1");
    const settlement = await postSettlement();
    process.stdin.end("ROLLBACK; SELECT count(*) FROM payment_commitment;\n");
    assert.equal((await output.next()).value, "0");
    assert.deepEqual(await finished, [0, null]);
    return settlement;
  } finally {
    lines.close();
    if (process.exitCode === null && process.signalCode === null) process.kill();
  }
}

test("Formance matches finalized settlement and records each lifecycle transition once", { timeout: 60_000 }, async (t) => {
  const published = execFileSync("docker", [...compose, "port", "ledger", "3068"], {
    encoding: "utf8", timeout: 5_000,
  }).trim();
  assert.match(published, /^127\.0\.0\.1:\d+$/, "expected a running loopback-only Compose service");
  const ledgerURL = "http://" + published;
  const info = await send(ledgerURL + "/_info").catch(async () => {
    await delay(500);
    return send(ledgerURL + "/_info");
  });
  assert.equal(info.status, 200);
  assert.equal(info.json.data.version, "v2.4.18");
  const event = await readFinalizedSettlement();
  const amount = Number(event.credit);
  const root = ledgerURL + "/v2/rs07-" + randomUUID();
  assert.equal((await send(root, { method: "POST", body: {} })).status, 204);

  const request = (phase, postings) => ({
    postings,
    reference: `${event.signature}:${phase}`,
    metadata: { network: event.network, mint: event.data.asset, signature: event.signature, slot: event.slot },
  });
  const posting = (source, destination) => ({ source, destination, asset, amount });
  const post = (body, key = body.reference) => send(root + "/transactions", { method: "POST", body, key });
  const balance = async (account) => {
    const response = await send(root + "/accounts/" + account + "?expand=volumes");
    assert.equal(response.status, 200);
    return response.json.data.volumes?.[asset]?.balance ?? 0;
  };

  const confirmed = request("confirmed", [
    posting("world", "payer:clearing"),
    posting("payer:clearing", "merchant:pending"),
  ]);
  const hold = await post(confirmed);
  assert.equal(hold.status, 200, JSON.stringify(hold.json));
  assert.equal(await balance("merchant:pending"), amount);
  const availableBeforeFinality = await send(root + "/accounts/merchant:available?expand=volumes");
  assert.equal(availableBeforeFinality.status, 404);
  assert.equal(availableBeforeFinality.json.errorCode, "NOT_FOUND");
  const confirmationRetry = await post(confirmed);
  assert.equal(confirmationRetry.status, 200);
  assert.equal(confirmationRetry.json.data.id, hold.json.data.id);
  const duplicate = await post(confirmed, randomUUID());
  assert.equal(duplicate.status, 409);
  assert.equal(duplicate.json.errorCode, "CONFLICT");

  const finalized = request("finalized", [posting("merchant:pending", "merchant:available")]);
  const settled = await withRolledBackApplicationWrite(() => post(finalized));
  assert.equal(settled.status, 200, JSON.stringify(settled.json));
  const readPosting = async (id, expected) => {
    const response = await send(root + "/transactions/" + id);
    assert.equal(response.status, 200);
    assert.equal(response.json.data.reference, expected.reference);
    assert.deepEqual(response.json.data.postings, expected.postings);
    assert.deepEqual(response.json.data.metadata, expected.metadata);
  };
  await readPosting(settled.json.data.id, finalized);
  const settlementRetry = await post(finalized);
  assert.equal(settlementRetry.status, 200);
  assert.equal(settlementRetry.json.data.id, settled.json.data.id);
  await readPosting(hold.json.data.id, confirmed);
  const balances = {
    world: await balance("world"),
    clearing: await balance("payer:clearing"),
    pending: await balance("merchant:pending"),
    available: await balance("merchant:available"),
  };
  assert.deepEqual(balances, { world: Number(event.debit), clearing: 0, pending: 0, available: amount });
  const log = await send(root + "/transactions");
  assert.equal(log.status, 200);
  assert.deepEqual(
    new Set(log.json.cursor.data.map(({ reference }) => reference)),
    new Set([confirmed.reference, finalized.reference]),
  );
  assert.equal(log.json.cursor.data.length, 2);
  t.diagnostic(JSON.stringify({
    version: info.json.data.version, signature: event.signature, slot: event.slot,
    mint: event.data.asset, chainDebit: event.debit.toString(), chainCredit: event.credit.toString(),
    confirmed: hold.json.data.id, finalized: settled.json.data.id, duplicateStatus: duplicate.status,
    applicationRowsAfterRollback: 0, balances,
  }));
});
