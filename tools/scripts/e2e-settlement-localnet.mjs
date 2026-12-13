import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { requireAgaveForSbpfV3 } from "./lib/agave.mjs";

const root = fileURLToPath(new URL("../../", import.meta.url));
const require = createRequire(join(root, "apps/capstone-cli/package.json"));
const kit = require("@solana/kit");
const idl = JSON.parse(await readFile(join(root, "target/idl/tsix_payments.json"), "utf8"));
const program = idl.address;
const system = "11111111111111111111111111111111";
const token = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
const loader = "BPFLoaderUpgradeab1e11111111111111111111111";
const rpcPort = 18896;
const encoder = kit.getAddressEncoder();
const [admin, merchant, payer, other, mint, source, otherSource, destination, treasury, reference] =
  await Promise.all(Array.from({ length: 10 }, () => kit.generateKeyPairSigner()));

async function rpc(method, params = []) {
  const response = await fetch(`http://127.0.0.1:${rpcPort}`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
    signal: AbortSignal.timeout(2_000),
  });
  assert.ok(response.ok, `${method}: HTTP ${response.status}`);
  const reply = await response.json();
  assert.equal(reply.error, undefined, JSON.stringify(reply.error));
  return reply.result;
}

async function derive(programAddress, ...seeds) {
  const [address] = await kit.getProgramDerivedAddress({ programAddress, seeds });
  return address;
}

function instruction(name, keys, data = Buffer.alloc(0)) {
  const spec = idl.instructions.find((entry) => entry.name === name);
  assert.ok(spec, `IDL instruction missing: ${name}`);
  return {
    programAddress: program,
    data: Buffer.concat([Buffer.from(spec.discriminator), data]),
    accounts: spec.accounts.map((account) => {
      const value = keys[account.name];
      assert.ok(value, `Missing instruction account: ${account.name}`);
      if (account.signer) {
        return {
          address: value.address,
          role: account.writable ? kit.AccountRole.WRITABLE_SIGNER : kit.AccountRole.READONLY_SIGNER,
          signer: value,
        };
      }
      return {
        address: typeof value === "string" ? value : value.address,
        role: account.writable ? kit.AccountRole.WRITABLE : kit.AccountRole.READONLY,
      };
    }),
  };
}

function tokenData(owner, amount) {
  const data = Buffer.alloc(165);
  data.set(encoder.encode(mint.address), 0);
  data.set(encoder.encode(owner.address), 32);
  data.writeBigUInt64LE(amount, 64);
  data[108] = 1;
  return data;
}

const dir = await mkdtemp(join(tmpdir(), "tsix-pp01-"));
let validator;
let stopped;
let spawnError;

async function genesis(name, address, owner, data) {
  const path = join(dir, name + ".json");
  const account = { lamports: 10_000_000_000, owner, executable: false, rentEpoch: 0,
    data: [data.toString("base64"), "base64"], space: data.length };
  await writeFile(path, JSON.stringify({ pubkey: address, account }));
  return ["--account", address, path];
}

async function waitFor(check, label) {
  const deadline = Date.now() + 45_000;
  while (Date.now() < deadline) {
    if (spawnError) throw spawnError;
    if (validator.exitCode !== null) throw new Error("Local validator exited");
    const result = await check().catch(() => null);
    if (result) return result;
    await delay(250);
  }
  throw new Error(`Timed out waiting for ${label}`);
}

async function submit(signer, ix) {
  const { value: lifetime } = await rpc("getLatestBlockhash", [{ commitment: "confirmed" }]);
  let message = kit.createTransactionMessage({ version: "legacy" });
  message = kit.setTransactionMessageFeePayerSigner(signer, message);
  message = kit.setTransactionMessageLifetimeUsingBlockhash({
    ...lifetime, lastValidBlockHeight: BigInt(lifetime.lastValidBlockHeight),
  }, message);
  message = kit.appendTransactionMessageInstruction(ix, message);
  const tx = await kit.signTransactionMessageWithSigners(message);
  const signature = await rpc("sendTransaction", [kit.getBase64EncodedWireTransaction(tx), {
    encoding: "base64", preflightCommitment: "confirmed", skipPreflight: true,
  }]);
  const status = await waitFor(async () => {
    const { value: [current] } = await rpc("getSignatureStatuses", [[signature]]);
    return ["confirmed", "finalized"].includes(current?.confirmationStatus) && current;
  }, signature);
  return { signature, error: status.err };
}

try {
  const mintData = Buffer.alloc(82);
  mintData.writeBigUInt64LE(200n, 36);
  mintData[44] = 6;
  mintData[45] = 1;
  const sourceData = tokenData(payer, 100n);
  const accounts = await Promise.all([
    genesis("mint", mint.address, token, mintData),
    genesis("source", source.address, token, sourceData),
    genesis("other-source", otherSource.address, token, tokenData(other, 100n)),
    genesis("destination", destination.address, token, tokenData(merchant, 0n)),
    genesis("treasury", treasury.address, token, tokenData(admin, 0n)),
    ...[admin, merchant, payer, other].map((signer, index) =>
      genesis(`signer-${index}`, signer.address, system, Buffer.alloc(0))),
  ]);
  requireAgaveForSbpfV3("solana-test-validator");
  validator = spawn("solana-test-validator", [
    "--quiet", "--bind-address", "127.0.0.1", "--ledger", join(dir, "ledger"),
    "--rpc-port", String(rpcPort), "--faucet-port", String(rpcPort + 2),
    "--upgradeable-program", program, join(root, "target/deploy/tsix_payments.so"), admin.address,
    ...accounts.flat(),
  ], { cwd: dir, stdio: ["ignore", "ignore", "inherit"] });
  validator.once("error", (error) => { spawnError = error; });
  stopped = new Promise((resolve) => validator.once("close", resolve));
  await waitFor(async () => {
    const { value } = await rpc("getAccountInfo", [source.address, { encoding: "base64" }]);
    return value?.owner === token && value.data[0] === sourceData.toString("base64");
  }, "the fixture account on this validator");

  const config = await derive(program, Buffer.from("config"));
  const programData = await derive(loader, encoder.encode(program));
  const merchantPda = await derive(program, Buffer.from("merchant"), encoder.encode(merchant.address));
  const uuid = Buffer.alloc(16, 7);
  const intent = await derive(program, Buffer.from("intent"), encoder.encode(merchantPda), uuid);
  const eventAuthority = await derive(program, Buffer.from("__event_authority"));
  const fee = Buffer.alloc(2);
  fee.writeUInt16LE(1_000);
  const init = instruction("initialize_config", {
    authority: admin, program, program_data: programData, config, mint, treasury, system_program: system,
  }, fee);
  assert.equal((await submit(admin, init)).error, null, "initialize config");
  const register = instruction("register_merchant", {
    authority: merchant, config, merchant: merchantPda, destination, system_program: system,
  });
  assert.equal((await submit(merchant, register)).error, null, "register merchant");
  const terms = Buffer.alloc(64);
  terms.set(uuid);
  terms.writeBigUInt64LE(30n, 16);
  terms.writeBigInt64LE(BigInt(Math.floor(Date.now() / 1000) + 120), 24);
  terms.set(encoder.encode(reference.address), 32);
  const create = instruction("create_intent", {
    authority: merchant, config, merchant: merchantPda, intent, system_program: system,
  }, terms);
  assert.equal((await submit(merchant, create)).error, null, "create intent");

  const pay = (signer, from) => instruction("pay_intent", {
    payer: signer, config, merchant: merchantPda, intent, mint, reference, source: from,
    destination, treasury, token_program: token, event_authority: eventAuthority, program,
  });
  const paid = await submit(payer, pay(payer, source));
  assert.equal(paid.error, null);
  const replay = await submit(other, pay(other, otherSource));
  const refusal = idl.errors.find((error) => error.name === "IntentNotOpen");
  assert.ok(refusal);
  assert.deepEqual(replay.error, { InstructionError: [0, { Custom: refusal.code }] });
  const balances = await Promise.all([source, destination, treasury, otherSource].map(async (account) => {
    const { value } = await rpc("getTokenAccountBalance", [account.address, { commitment: "confirmed" }]);
    return value.amount;
  }));
  assert.deepEqual(balances, ["70", "27", "3", "100"]);
  const version = (await rpc("getVersion"))["solana-core"];
  console.log(JSON.stringify({ validator: version, paid: paid.signature, replay: replay.signature, balances }));
} finally {
  if (validator?.exitCode === null && validator.pid) validator.kill();
  if (stopped) await stopped;
  await rm(dir, { recursive: true, force: true });
}
