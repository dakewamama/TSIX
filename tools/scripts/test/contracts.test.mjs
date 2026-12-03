// F-11: every contract record schema compiles, accepts its documented example in
// contracts/events/examples/, and rejects the shapes the money and evidence rules forbid.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import Ajv2020 from "ajv/dist/2020.js";
import addFormats from "ajv-formats";

const dir = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..", "contracts", "events");
const read = (path) => JSON.parse(readFileSync(path, "utf8"));

const ajv = new Ajv2020({ allErrors: true, strict: true, strictRequired: false });
addFormats(ajv);
const schemaFiles = readdirSync(dir).filter((f) => f.endsWith(".schema.json"));
for (const file of schemaFiles) ajv.addSchema(read(join(dir, file)));

const RECORDS = [
  "payment-intent",
  "provider-quote",
  "authorization-decision",
  "financial-commitment",
  "execution-receipt",
  "reconciliation-record",
];
const validator = (record) => ajv.getSchema(`https://tsix.dev/schemas/events/${record}.v1.json`);
const example = (record) => read(join(dir, "examples", `${record}.json`));
const errorsOf = (record, doc) => (validator(record)(doc) ? [] : validator(record).errors);

test("all six spec records have a schema and an example", () => {
  for (const record of RECORDS) {
    assert.ok(schemaFiles.includes(`${record}.schema.json`), `${record} schema missing`);
    assert.ok(validator(record), `${record} schema did not compile`);
  }
  const examples = readdirSync(join(dir, "examples")).filter((f) => f.endsWith(".json")).map((f) => f.replace(".json", ""));
  assert.deepEqual(examples.sort(), [...RECORDS].sort());
});

for (const record of RECORDS) {
  test(`${record}: documented example is valid`, () => {
    assert.deepEqual(errorsOf(record, example(record)), []);
  });
}

const with_ = (record, patch) => {
  const doc = structuredClone(example(record));
  patch(doc.data, doc);
  return doc;
};

const invalid = [
  ["payment-intent", "float amount", (d) => (d.amount = "12.5")],
  ["payment-intent", "numeric amount", (d) => (d.amount = 1000000)],
  ["payment-intent", "amount with leading zero", (d) => (d.amount = "0100")],
  ["payment-intent", "amount above u64", (d) => (d.amount = "184467440737095516160")],
  ["payment-intent", "currency symbol as asset", (d) => (d.asset = "USDC")],
  ["payment-intent", "amount without its asset", (d) => delete d.asset],
  ["payment-intent", "mainnet network", (d) => (d.network = "solana-mainnet")],
  ["payment-intent", "unknown field", (d) => (d.memo = "x")],
  ["payment-intent", "wrong record type", (_, e) => (e.type = "provider_quote")],
  ["payment-intent", "missing envelope id", (_, e) => delete e.id],
  ["provider-quote", "missing validity", (d) => delete d.valid_until],
  ["authorization-decision", "pending approval without expiry", (d) => { d.decision = "pending_approval"; delete d.expires_at; }],
  ["authorization-decision", "unknown decision", (d) => (d.decision = "maybe")],
  ["financial-commitment", "closed with unresolved exposure", (d) => {
    d.status = "closed";
    d.closure_evidence = { closed_at: "2026-12-02T16:00:00Z", receipt_ids: ["rcpt_01JEXAMPLE"] };
  }],
  ["financial-commitment", "closed without evidence", (d) => { d.status = "closed"; d.unresolved = "0"; }],
  ["financial-commitment", "open with closure evidence", (d) => (d.closure_evidence = { closed_at: "2026-12-02T16:00:00Z", receipt_ids: [] })],
  ["execution-receipt", "confirmed without verification", (d) => delete d.verification],
  ["execution-receipt", "on-chain rail without signature", (d) => delete d.signature],
  ["execution-receipt", "unknown outcome", (d) => (d.outcome = "timeout")],
  ["reconciliation-record", "matched without settlement receipt", (d) => delete d.receipt_id],
  ["reconciliation-record", "correction without the corrected record", (d) => { d.status = "correction"; d.note = "fee fix"; }],
];

for (const [record, rule, patch] of invalid) {
  test(`${record}: rejects ${rule}`, () => {
    assert.notDeepEqual(errorsOf(record, with_(record, patch)), [], `${rule} was accepted`);
  });
}

test("accepted variants stay valid", () => {
  const closed = with_("financial-commitment", (d) => {
    d.status = "closed";
    d.unresolved = "0";
    d.settled = "1000000";
    d.closure_evidence = { closed_at: "2026-12-02T16:00:00Z", receipt_ids: ["rcpt_01JEXAMPLE"] };
  });
  assert.deepEqual(errorsOf("financial-commitment", closed), []);

  const unresolved = with_("execution-receipt", (d) => {
    d.outcome = "unresolved";
    delete d.verification;
    delete d.settled_at;
  });
  assert.deepEqual(errorsOf("execution-receipt", unresolved), []);

  const rejected = with_("authorization-decision", (d) => {
    d.decision = "rejected";
    d.reason = "exceeds_daily_limit";
    delete d.expires_at;
  });
  assert.deepEqual(errorsOf("authorization-decision", rejected), []);
});

test("recorded devnet chain events pass the capstone chain event schema", () => {
  const fixture = join(dir, "..", "..", "services", "chain-indexer", "tests", "fixtures", "capstone-devnet-events.json");
  const [registration, payment] = read(fixture);
  for (const event of [registration, payment]) assert.deepEqual(errorsOf("capstone-chain-event", event), []);
  for (const commitment of ["confirmed", "finalized"]) {
    assert.deepEqual(errorsOf("chain-event-delivery", { commitment, event: payment }), []);
  }
  assert.notDeepEqual(errorsOf("chain-event-delivery", { commitment: "processed", event: payment }), []);
  const invalidPayment = structuredClone(payment);
  delete invalidPayment.data.asset;
  assert.notDeepEqual(errorsOf("capstone-chain-event", invalidPayment), []);
});
