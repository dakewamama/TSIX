// AP-04 / AP-05: create (or reuse) a Swig wallet for one TSIX agent with a spending limit on one
// mint, fund it with a small amount, and print the Agent Control and MCP configuration for a live
// `get_budget` check.
//
//   node tools/scripts/swig-agent-devnet.mjs --organization <org> --agent <agent> --limit <base units> \
//     [--url devnet] [--wallet <keypair.json | usb://ledger | prompt://>] [--mint <address>] [--fund <base units>] \
//     [--recurring-limit <base units> --window-slots <slots>] [--request-key <path>] [--agent-authority <address>]
//
// Human only on devnet: it needs an interactive terminal and a typed "devnet". The funding wallet is
// passed to the Agave CLIs (`solana`, `spl-token`) and never opened here. The Swig root authority,
// the agent's on-chain authority and the agent's request key are generated into --keys-dir
// (default .keys/<cluster>/, gitignored); only the root key is opened, to sign the Swig instructions.
// The request key path may instead point outside the repository. Its contents are never printed.
import { generateKeyPairSync, createPrivateKey, createPublicKey } from "node:crypto";
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { formatTokenAmount } from "./lib/devnet.mjs";
import {
  AGENT_ROLE_ID,
  agentActions,
  bindingValue,
  checkAddress,
  checkGenesis,
  checkId,
  checkKeysDir,
  checkRecordPath,
  checkRequestKeyPath,
  envLines,
  expectedBudget,
  limitRecord,
  parseLimit,
  parseUnits,
  planProvision,
  RECORD_PENDING,
  RECORD_READY,
  recordDifferences,
  registrationRequests,
  renderRecord,
  resolveSwigCluster,
  swigAccountProblems,
  swigIdHex,
  TOKEN_2022_PROGRAM,
  TOKEN_PROGRAM,
} from "./lib/swig-agent.mjs";

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const ATA_PROGRAM = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";
const SYSTEM_PROGRAM = "11111111111111111111111111111111";
const ROOT_MIN_LAMPORTS = 30_000_000n;
const ROOT_TOP_UP_SOL = "0.05";

let kitPromise;
const loadKit = () =>
  (kitPromise ??= import(
    pathToFileURL(
      createRequire(new URL("../../apps/capstone-cli/package.json", import.meta.url)).resolve("@solana/kit"),
    ).href
  ));

const log = (line) => console.log(`[swig-agent] ${line}`);

function run(cmd, args, { capture = true } = {}) {
  const res = spawnSync(cmd, args, {
    cwd: repoRoot,
    encoding: "utf8",
    stdio: capture ? ["inherit", "pipe", "pipe"] : "inherit",
  });
  if (res.error) throw new Error(`${cmd} could not start: ${res.error.message}. Is it on PATH?`);
  if (res.status !== 0) {
    const detail = `${res.stdout ?? ""}${res.stderr ?? ""}`.trim();
    throw new Error(`${cmd} ${args[0]} failed (exit ${res.status})${detail ? `: ${detail}` : ""}`);
  }
  return capture ? res.stdout.trim() : "";
}

function buildEncoder() {
  run(process.platform === "win32" ? "cargo.exe" : "cargo", [
    "build", "--locked", "-p", "agent-control", "--bin", "swig-encode",
  ]);
  return join(repoRoot, "target", "debug", process.platform === "win32" ? "swig-encode.exe" : "swig-encode");
}

function encode(binary, input) {
  const result = spawnSync(binary, [], { input: JSON.stringify(input), encoding: "utf8" });
  if (result.status !== 0) throw new Error(`swig-encode ${input.kind}: ${(result.stderr ?? "").trim()}`);
  return JSON.parse(result.stdout);
}

function rpcClient(url) {
  return async function rpc(method, params = []) {
    const res = await fetch(url, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
    });
    const body = await res.json();
    if (body.error) throw new Error(`${method}: ${body.error.message}`);
    return body.result;
  };
}

async function confirmHuman(cluster, wallet) {
  if (cluster.name !== "devnet") return;
  if (!process.stdin.isTTY || !process.stdout.isTTY) {
    throw new Error("the devnet Swig wallet must be created by a person in an interactive terminal (AGENTS.md)");
  }
  const { createInterface } = await import("node:readline/promises");
  const rl = createInterface({ input: process.stdin, output: process.stdout });
  const answer = await rl.question(`Type "devnet" to create and fund a Swig agent wallet with ${wallet}: `);
  rl.close();
  if (answer.trim() !== "devnet") throw new Error("not confirmed");
}

function ensureSolanaKey(path) {
  if (!existsSync(path)) {
    mkdirSync(dirname(path), { recursive: true });
    run("solana-keygen", ["new", "--no-bip39-passphrase", "--silent", "--outfile", path]);
  }
  return run("solana-keygen", ["pubkey", path]);
}

/** Creates the request key when missing. Returns only the public key; the file is never printed. */
async function ensureRequestKey(path) {
  if (!existsSync(path)) {
    mkdirSync(dirname(path), { recursive: true });
    const { privateKey } = generateKeyPairSync("ed25519");
    const pkcs8 = privateKey.export({ format: "der", type: "pkcs8" }).toString("base64");
    writeFileSync(path, `${pkcs8}\n`, { mode: 0o600, flag: "wx" });
  }
  const der = Buffer.from(readFileSync(path, "utf8").trim(), "base64");
  const publicDer = createPublicKey(createPrivateKey({ key: der, format: "der", type: "pkcs8" })).export({
    format: "der",
    type: "spki",
  });
  const { getAddressDecoder } = await loadKit();
  return getAddressDecoder().decode(new Uint8Array(publicDer.subarray(publicDer.length - 32)));
}

async function loadRootSigner(path) {
  const { createKeyPairSignerFromBytes } = await loadKit();
  return createKeyPairSignerFromBytes(new Uint8Array(JSON.parse(readFileSync(path, "utf8"))));
}

async function ataOf(owner, mint, tokenProgram) {
  const { address, getAddressEncoder, getProgramDerivedAddress } = await loadKit();
  const enc = getAddressEncoder();
  const [ata] = await getProgramDerivedAddress({
    programAddress: address(ATA_PROGRAM),
    seeds: [enc.encode(address(owner)), enc.encode(address(tokenProgram)), enc.encode(address(mint))],
  });
  return ata;
}

async function toKitInstruction(encoded) {
  const { AccountRole, address } = await loadKit();
  return {
    programAddress: address(encoded.program_id),
    accounts: encoded.accounts.map((account) => ({
      address: address(account.pubkey),
      role: account.is_signer
        ? account.is_writable ? AccountRole.WRITABLE_SIGNER : AccountRole.READONLY_SIGNER
        : account.is_writable ? AccountRole.WRITABLE : AccountRole.READONLY,
    })),
    data: new Uint8Array(Buffer.from(encoded.data, "base64")),
  };
}

async function createAtaIdempotentIx(payer, ata, owner, mint, tokenProgram) {
  const { AccountRole, address } = await loadKit();
  return {
    programAddress: address(ATA_PROGRAM),
    accounts: [
      { address: payer, role: AccountRole.WRITABLE_SIGNER },
      { address: address(ata), role: AccountRole.WRITABLE },
      { address: address(owner), role: AccountRole.READONLY },
      { address: address(mint), role: AccountRole.READONLY },
      { address: address(SYSTEM_PROGRAM), role: AccountRole.READONLY },
      { address: address(tokenProgram), role: AccountRole.READONLY },
    ],
    data: new Uint8Array([1]),
  };
}

async function sendInstructions(rpc, signer, instructions) {
  const kit = await loadKit();
  const latest = await rpc("getLatestBlockhash", [{ commitment: "confirmed" }]);
  const lifetime = { blockhash: latest.value.blockhash, lastValidBlockHeight: BigInt(latest.value.lastValidBlockHeight) };
  const message = kit.pipe(
    kit.createTransactionMessage({ version: 0 }),
    (m) => kit.setTransactionMessageFeePayerSigner(signer, m),
    (m) => kit.setTransactionMessageLifetimeUsingBlockhash(lifetime, m),
    (m) => kit.appendTransactionMessageInstructions(instructions, m),
  );
  const signed = await kit.signTransactionMessageWithSigners(message);
  const signature = kit.getSignatureFromTransaction(signed);
  await rpc("sendTransaction", [kit.getBase64EncodedWireTransaction(signed), { encoding: "base64", preflightCommitment: "confirmed" }]);
  const deadline = Date.now() + 90_000;
  while (Date.now() < deadline) {
    const { value } = await rpc("getSignatureStatuses", [[signature]]);
    const status = value[0];
    if (status?.err) throw new Error(`transaction ${signature} failed: ${JSON.stringify(status.err)}`);
    if (status && ["confirmed", "finalized"].includes(status.confirmationStatus)) return signature;
    await new Promise((r) => setTimeout(r, 500));
  }
  throw new Error(`transaction ${signature} is unresolved after 90 s; check it on the explorer before rerunning`);
}

async function readMint(rpc, mint) {
  const info = await rpc("getAccountInfo", [mint, { encoding: "base64", commitment: "confirmed" }]);
  if (!info.value) throw new Error(`mint ${mint} does not exist on this cluster`);
  const tokenProgram = info.value.owner;
  if (![TOKEN_PROGRAM, TOKEN_2022_PROGRAM].includes(tokenProgram)) throw new Error(`${mint} is not an SPL token mint`);
  const data = Buffer.from(info.value.data[0], "base64");
  if (data.length < 82 || data[45] !== 1) throw new Error(`${mint} is not an initialized mint`);
  return { tokenProgram, decimals: data[44] };
}

async function tokenBalance(rpc, account) {
  const info = await rpc("getAccountInfo", [account, { encoding: "base64", commitment: "confirmed" }]);
  if (!info.value) return null;
  return Buffer.from(info.value.data[0], "base64").readBigUInt64LE(64);
}

function defaultMint() {
  const path = join(repoRoot, "deploy", "devnet", "capstone.json");
  if (!existsSync(path)) throw new Error("no --mint and no deploy/devnet/capstone.json to take the capstone test mint from");
  return JSON.parse(readFileSync(path, "utf8")).mint;
}

/**
 * Creates or reuses the Swig wallet and returns the record plus the values to configure.
 * `options` mirrors the CLI flags; `confirm` is false only for loopback rehearsals.
 */
export async function provision(options) {
  const cluster = options.cluster ?? resolveSwigCluster(options.url);
  if (options.cluster && !/^http:\/\/(127\.0\.0\.1|localhost)(:\d+)?\/?$/.test(cluster.url)) {
    throw new Error("a programmatic cluster must be a loopback URL");
  }
  const organizationId = checkId(options.organization, "--organization");
  const agentId = checkId(options.agent, "--agent");
  const limit = parseLimit({ limit: options.limit, recurringLimit: options["recurring-limit"], windowSlots: options["window-slots"] });
  const fund = parseUnits(options.fund ?? "1000000", "--fund");
  const mint = checkAddress(options.mint ?? defaultMint(), "--mint");
  const keysDir = checkKeysDir(options["keys-dir"] ?? join(repoRoot, ".keys", cluster.name), repoRoot);
  const recordPath = checkRecordPath(
    options.record ?? join(repoRoot, "deploy", cluster.name, "swig-agent.json"),
    repoRoot,
    cluster.name,
  );
  const wallet = options.wallet ?? join(homedir(), ".config", "solana", "id.json");
  const requestKeyPath = checkRequestKeyPath(
    options["request-key"] ?? join(keysDir, `${organizationId}-${agentId}-request-key.b64`),
    repoRoot,
  );
  const rpc = rpcClient(cluster.url);

  log(`cluster ${cluster.name} (${cluster.url})`);
  checkGenesis(cluster, await rpc("getGenesisHash"));
  if (options.confirm !== false) await confirmHuman(cluster, wallet);
  if (!/^[a-z]+:\/\//.test(wallet) && !existsSync(wallet)) throw new Error(`wallet ${wallet} not found (pass --wallet)`);
  const walletAddress = run("solana-keygen", ["pubkey", wallet]);

  const { tokenProgram, decimals } = await readMint(rpc, mint);
  const rootPath = join(keysDir, `swig-${organizationId}-${agentId}-root.json`);
  const rootAuthority = ensureSolanaKey(rootPath);
  const agentAuthority = options["agent-authority"]
    ? checkAddress(options["agent-authority"], "--agent-authority")
    : ensureSolanaKey(join(keysDir, `swig-${organizationId}-${agentId}-authority.json`));
  const requestKey = await ensureRequestKey(requestKeyPath);

  const request = { cluster: cluster.name, organizationId, agentId, mint, limit, agentAuthority, requestKey };
  let record = existsSync(recordPath) ? JSON.parse(readFileSync(recordPath, "utf8")) : null;
  if (record) {
    const differences = recordDifferences(record, request);
    if (record.rootAuthority !== rootAuthority) differences.push(`rootAuthority: record ${record.rootAuthority} != key file ${rootAuthority}`);
    if (differences.length) {
      throw new Error(`${recordPath} describes a different wallet: ${differences.join("; ")}. Use another --record or agent ID.`);
    }
  }

  const lamports = BigInt((await rpc("getBalance", [rootAuthority, { commitment: "confirmed" }])).value);
  if (lamports < ROOT_MIN_LAMPORTS) {
    log(`funding the Swig root authority ${rootAuthority} with ${ROOT_TOP_UP_SOL} SOL from ${walletAddress}`);
    run("solana", [
      "transfer", rootAuthority, ROOT_TOP_UP_SOL, "--from", wallet, "--fee-payer", wallet,
      "--allow-unfunded-recipient", "--url", cluster.url, "--commitment", "confirmed",
    ], { capture: false });
  }

  const encoder = options.encoder ?? buildEncoder();
  const root = await loadRootSigner(rootPath);
  if (root.address !== rootAuthority) throw new Error("root key file does not match its public key");
  const signatures = { ...(record?.signatures ?? {}) };
  const swigId = record?.swigId ?? swigIdHex(crypto.getRandomValues(new Uint8Array(32)));
  const create = await toKitInstruction(encode(encoder, { kind: "create_v1", payer: root.address, id: swigId, authority: root.address }));
  const swig = create.accounts[0].address;
  const swigWallet = create.accounts[2].address;
  if (record && (record.swig !== swig || record.wallet !== swigWallet)) {
    throw new Error(`${recordPath} names Swig ${record.swig} (wallet ${record.wallet}) but its swigId derives ${swig} (wallet ${swigWallet})`);
  }
  const walletTokenAccount = await ataOf(swigWallet, mint, tokenProgram);
  const binding = bindingValue({ organizationId, agentId, swig, roleId: AGENT_ROLE_ID, agentAuthority });
  const writeRecord = (status, fundedUnits) => {
    record = JSON.parse(renderRecord({
      status,
      cluster: cluster.name,
      updatedAt: new Date().toISOString(),
      organizationId,
      agentId,
      mint,
      tokenProgram,
      decimals,
      limit: limitRecord(limit),
      swigId,
      swig,
      wallet: swigWallet,
      walletTokenAccount,
      rootAuthority,
      roleId: AGENT_ROLE_ID,
      agentAuthority,
      requestKey,
      fundedUnits,
      binding,
      signatures,
    }));
    mkdirSync(dirname(recordPath), { recursive: true });
    writeFileSync(recordPath, `${JSON.stringify(record, null, 2)}\n`);
  };

  const account = (await rpc("getAccountInfo", [swig, { encoding: "base64", commitment: "confirmed" }])).value;
  const plan = planProvision({
    record,
    swigExists: Boolean(account),
    balance: await tokenBalance(rpc, walletTokenAccount),
    fund,
  });
  if (plan.writePending) {
    writeRecord(RECORD_PENDING, null);
    log(`pending record for Swig ${swig} written to ${recordPath} before sending`);
  }
  if (plan.verify) {
    const { getAddressEncoder } = await loadKit();
    const enc = getAddressEncoder();
    const problems = swigAccountProblems({
      owner: account.owner,
      data: Buffer.from(account.data[0], "base64"),
      authority: enc.encode(agentAuthority),
      mint: enc.encode(mint),
      limit,
    });
    if (problems.length) throw new Error(`Swig ${swig} does not match ${recordPath}: ${problems.join("; ")}`);
    log(`reusing Swig ${swig} from ${recordPath}; role ${AGENT_ROLE_ID} and its limit match the record`);
  }
  if (plan.create) {
    const addAgent = await toKitInstruction(encode(encoder, {
      kind: "add_authority_v1",
      swig,
      payer: root.address,
      acting_authority: root.address,
      acting_role_id: 0,
      new_authority: agentAuthority,
      actions: agentActions(mint, tokenProgram, limit),
    }));
    const createAta = await createAtaIdempotentIx(root.address, walletTokenAccount, swigWallet, mint, tokenProgram);
    signatures.create = await sendInstructions(rpc, root, [create, addAgent, createAta]);
    writeRecord(RECORD_PENDING, null);
    log(`created Swig ${swig} (wallet ${swigWallet}) with agent role ${AGENT_ROLE_ID}: ${signatures.create}`);
  }

  if (plan.fund > 0n) {
    log(`funding ${walletTokenAccount} with ${plan.fund} base units of ${mint} from ${walletAddress}`);
    const out = run("spl-token", [
      "transfer", mint, formatTokenAmount(plan.fund, decimals), walletTokenAccount,
      "--owner", wallet, "--fee-payer", wallet, "--program-id", tokenProgram,
      "--url", cluster.url, "--output", "json",
    ]);
    signatures.fund = JSON.parse(out).signature ?? signatures.fund ?? null;
  }
  const funded = (await tokenBalance(rpc, walletTokenAccount)) ?? 0n;
  writeRecord(RECORD_READY, funded.toString());
  log(`recorded in ${recordPath}`);

  return {
    record,
    recordPath,
    requestKeyPath,
    expected: expectedBudget(mint, limit),
    env: envLines({ cluster: cluster.name, rpcUrl: cluster.url, binding, organizationId, agentId }),
    registration: registrationRequests({ organizationId, agentId, wallet: swigWallet, requestKey }),
  };
}

function printSummary({ record, requestKeyPath, expected, env, registration }) {
  console.log("\nAgent Control environment:");
  for (const line of env.agentControl) console.log(`  ${line}`);
  console.log("\nRegister the organization and agent (operator, AGENT_CONTROL_REGISTRY_TOKEN):");
  for (const { method, path, body } of registration) {
    console.log(`  ${method} ${path}${body ? ` ${JSON.stringify(body)}` : ""}`);
  }
  console.log("\nMCP server environment (stdio and HTTP):");
  for (const line of env.mcp) console.log(`  ${line}`);
  console.log(`  TSIX_AGENT_REQUEST_KEY_FILE=${requestKeyPath}  (never commit the file or paste its contents into a chat)`);
  console.log("\nget_budget should return:");
  console.log(`  ${JSON.stringify(expected)}`);
  console.log(`\nSwig ${record.swig} holds ${record.fundedUnits} base units in ${record.walletTokenAccount}.`);
  if (record.cluster === "devnet") console.log("Commit deploy/devnet/swig-agent.json. Never commit .keys/.");
}

const isMain = process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href;
if (isMain) {
  const { values } = parseArgs({
    options: {
      url: { type: "string", default: "devnet" },
      wallet: { type: "string" },
      organization: { type: "string" },
      agent: { type: "string" },
      mint: { type: "string" },
      limit: { type: "string" },
      "recurring-limit": { type: "string" },
      "window-slots": { type: "string" },
      fund: { type: "string" },
      "agent-authority": { type: "string" },
      "request-key": { type: "string" },
      "keys-dir": { type: "string" },
      record: { type: "string" },
      encoder: { type: "string" },
    },
  });
  provision(values).then(printSummary).catch((error) => {
    console.error(`\n[swig-agent] ${error.message}`);
    process.exit(1);
  });
}
