#!/usr/bin/env node
// Capstone client (CP-09). Registers an agent and runs an owner-and-agent
// co-signed payment with a preview, signature check and receipt verification.
//
//   tsix-capstone register --owner <keypair.json> --agent <address> [--force]
//   tsix-capstone pay --owner <keypair.json> --agent <keypair.json> --merchant <address>
//       --mint <address> --source <address> --destination <address> --amount <base units>
//       [--payment-id <32 hex>] [--expires-in <seconds>]
//   Common: [--url localnet|devnet|<http url>] [--yes]
//
// `--force` sends registration even when the agent is already registered, so a
// test can reach the program's AgentAlreadyRegistered refusal.
import { randomBytes } from "node:crypto";
import { readFileSync } from "node:fs";
import { createInterface } from "node:readline/promises";
import { parseArgs } from "node:util";
import {
  address,
  createKeyPairSignerFromBytes,
  createSolanaRpc,
  createSolanaRpcSubscriptions,
  sendAndConfirmTransactionFactory,
} from "@solana/kit";
import { fetchMaybeAgentRegistration, fetchMaybePaymentReceipt } from "@tsix/agent-payments-client";
import {
  buildPayment,
  buildRegistration,
  formatPreview,
  parseAmount,
  parsePaymentId,
  previewTransaction,
  programRefusal,
  signatureOf,
  signWith,
  toHex,
  verifyPaymentOutcome,
  verifySignedMatchesPreview,
} from "./payment.mjs";

const CLUSTERS = {
  localnet: ["http://127.0.0.1:8899", "ws://127.0.0.1:8900"],
  devnet: ["https://api.devnet.solana.com", "wss://api.devnet.solana.com"],
};

// Validators serve websockets on the RPC port + 1; hosted RPCs use the same host and port.
function wsUrlFor(http) {
  const url = new URL(http);
  url.protocol = url.protocol === "https:" ? "wss:" : "ws:";
  if (url.port) url.port = String(Number(url.port) + 1);
  return url.toString();
}

function connect(url = "localnet") {
  const [http, ws] = CLUSTERS[url] ?? [url, wsUrlFor(url)];
  if (/mainnet/i.test(http)) throw new Error("mainnet is not allowed");
  const rpc = createSolanaRpc(http);
  const rpcSubscriptions = createSolanaRpcSubscriptions(ws);
  return { rpc, send: sendAndConfirmTransactionFactory({ rpc, rpcSubscriptions }) };
}

const loadSigner = (path) => createKeyPairSignerFromBytes(Uint8Array.from(JSON.parse(readFileSync(path, "utf8"))));

async function confirm(question, yes) {
  if (yes) return;
  const rl = createInterface({ input: process.stdin, output: process.stdout });
  const answer = await rl.question(`${question} [y/N] `);
  rl.close();
  if (!/^y(es)?$/i.test(answer.trim())) throw new Error("declined");
}

function explain(error, signed, feePayer) {
  const refusal = programRefusal(error);
  if (refusal) return new Error(`Refused by the program: ${refusal.name} (${refusal.code}). ${refusal.message}`);
  return new Error(`Outcome unknown: ${error.message}\nCheck signature ${signatureOf(signed, feePayer)} before retrying.`);
}

async function balance(rpc, account) {
  const { value } = await rpc.getTokenAccountBalance(account, { commitment: "confirmed" }).send();
  return BigInt(value.amount);
}

async function register(opts) {
  const { rpc, send } = connect(opts.url);
  const owner = await loadSigner(opts.owner);
  const agent = address(opts.agent);
  const { value: lifetime } = await rpc.getLatestBlockhash().send();

  const unsigned = await buildRegistration({ owner, agent, lifetime });
  const preview = previewTransaction(unsigned);
  const existing = await fetchMaybeAgentRegistration(rpc, preview.registration, { commitment: "confirmed" });
  if (existing.exists && !opts.force) {
    console.log(`Agent ${agent} is already registered at ${preview.registration}`);
    console.log(`Organization identifier for the agent: ${owner.address}`);
    return;
  }
  console.log(`Register agent\n${formatPreview(preview)}`);
  await confirm(`Owner ${owner.address}: register agent ${preview.agent}?`, opts.yes);

  const signed = await signWith(owner, unsigned);
  const problems = await verifySignedMatchesPreview(signed, unsigned.messageBytes);
  if (problems.length) throw new Error(problems.join("\n"));
  try {
    await send(signed, { commitment: "confirmed" });
  } catch (error) {
    throw explain(error, signed, owner.address);
  }

  const record = await fetchMaybeAgentRegistration(rpc, preview.registration, { commitment: "confirmed" });
  if (!record.exists || record.data.owner !== owner.address || record.data.agent !== agent) {
    throw new Error("registration not found on chain after confirmation");
  }
  console.log(`Registered. Signature ${signatureOf(signed, owner.address)}`);
  console.log(`Organization identifier for the agent: ${owner.address}`);
}

async function pay(opts) {
  const { rpc, send } = connect(opts.url);
  const owner = await loadSigner(opts.owner);
  const agent = await loadSigner(opts.agent);
  const now = BigInt(Math.floor(Date.now() / 1000));
  const terms = {
    merchant: address(opts.merchant),
    mint: address(opts.mint),
    source: address(opts.source),
    destination: address(opts.destination),
    amount: parseAmount(opts.amount),
    paymentId: opts["payment-id"] ? parsePaymentId(opts["payment-id"]) : Uint8Array.from(randomBytes(16)),
    expiresAt: now + BigInt(opts["expires-in"] ?? "600"),
  };
  const { value: lifetime } = await rpc.getLatestBlockhash().send();

  const unsigned = await buildPayment({ owner, agent, terms, lifetime });
  const preview = previewTransaction(unsigned);
  console.log(`Payment for review (decoded from the message both parties sign)\n${formatPreview(preview)}`);
  await confirm(`Agent ${agent.address}: sign this payment?`, opts.yes);
  await confirm(`Owner ${owner.address}: co-sign this payment?`, opts.yes);

  const signed = await signWith(owner, await signWith(agent, unsigned));
  const problems = await verifySignedMatchesPreview(signed, unsigned.messageBytes);
  if (problems.length) throw new Error(problems.join("\n"));

  const before = { source: await balance(rpc, preview.source), destination: await balance(rpc, preview.destination) };
  try {
    await send(signed, { commitment: "confirmed" });
  } catch (error) {
    throw explain(error, signed, owner.address);
  }

  const receipt = await fetchMaybePaymentReceipt(rpc, preview.receipt, { commitment: "confirmed" });
  const after = { source: await balance(rpc, preview.source), destination: await balance(rpc, preview.destination) };
  const outcome = verifyPaymentOutcome(preview, receipt.exists ? receipt.data : null, before, after);
  if (outcome.length) throw new Error(`Payment confirmed but verification failed:\n${outcome.join("\n")}`);

  console.log(`Completed and verified. Payment ID ${toHex(terms.paymentId)}`);
  console.log(`Signature ${signatureOf(signed, owner.address)}`);
  console.log(`Receipt ${preview.receipt}`);
}

const { positionals, values } = parseArgs({
  allowPositionals: true,
  options: {
    owner: { type: "string" },
    agent: { type: "string" },
    merchant: { type: "string" },
    mint: { type: "string" },
    source: { type: "string" },
    destination: { type: "string" },
    amount: { type: "string" },
    "payment-id": { type: "string" },
    "expires-in": { type: "string" },
    url: { type: "string" },
    yes: { type: "boolean", default: false },
    force: { type: "boolean", default: false },
  },
});

const commands = { register, pay };
const command = commands[positionals[0]];
if (!command) {
  console.error("usage: tsix-capstone <register|pay> [options]  (see the header of src/cli.mjs)");
  process.exit(2);
}
try {
  await command(values);
} catch (error) {
  console.error(error.message ?? error);
  process.exit(1);
}
