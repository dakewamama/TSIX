// PP-01: deploy the tsix_payments settlement program, create its treasury token
// account and initialize its config. Run by a human with their own wallet; agents
// must not run it (it spends the wallet's SOL).
//
//   node tools/scripts/settlement-devnet.mjs --fee-bps <0..9999> [--url devnet|localnet|<url>]
//     [--wallet <keypair.json>|usb://ledger|prompt://] [--mint <address>] [--treasury-owner <address>] [--skip-build]
//
// Every chain step is checked first, so a rerun only does what is missing. The deploy
// and treasury steps pass key file paths to the Agave CLIs. initialize_config must be
// signed by the upgrade authority in this process, so that step loads the wallet file
// (as apps/capstone-cli does) and never prints it. The program keypair lives in .keys/.
import { spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { formatTokenAmount, resolveCluster } from "./lib/devnet.mjs";
import {
  PROGRAM,
  TOKEN_PROGRAM,
  decodePayConfig,
  diffRecord,
  initializeConfigData,
  nextRecord,
  parseProgramAccount,
  parseProgramData,
  planSteps,
  programMatches,
  syncAnchorToml,
  syncDeclareId,
  validateOptions,
} from "./lib/settlement.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const PLATFORM_TOOLS = "v1.52";
const SBPF_ARCH = "v0";
const SYSTEM_PROGRAM = "11111111111111111111111111111111";
const LOADER = "BPFLoaderUpgradeab1e11111111111111111111111";

const { values: opts } = parseArgs({
  options: {
    url: { type: "string", default: "devnet" },
    wallet: { type: "string", default: join(homedir(), ".config", "solana", "id.json") },
    mint: { type: "string" },
    "fee-bps": { type: "string" },
    "treasury-owner": { type: "string" },
    "skip-build": { type: "boolean", default: false },
  },
});

const fail = (error) => {
  console.error(`\n[settlement] ${error.message}`);
  process.exit(1);
};
const step = (msg) => console.log(`\n[settlement] ${msg}`);

let params;
try {
  const { name } = resolveCluster(opts.url);
  const capstone = join(root, "deploy", name, "capstone.json");
  const defaultMint = existsSync(capstone) ? JSON.parse(readFileSync(capstone, "utf8")).mint : undefined;
  params = validateOptions(opts, defaultMint);
} catch (error) {
  fail(error);
}
const { cluster } = params;
const programKey = join(root, ".keys", `${PROGRAM}-program.json`);
const soPath = join(root, "target", "deploy", `${PROGRAM}.so`);
const recordPath = join(root, "deploy", cluster.name, "settlement.json");

function run(cmd, args, { capture = true } = {}) {
  const res = spawnSync(cmd, args, {
    cwd: root,
    encoding: "utf8",
    stdio: capture ? ["inherit", "pipe", "inherit"] : "inherit",
  });
  if (res.error) throw new Error(`${cmd} could not start: ${res.error.message}. Is the Agave CLI on PATH?`);
  if (res.status !== 0) {
    if (capture) console.error(res.stdout);
    throw new Error(`${cmd} ${args[0]} failed (exit ${res.status})`);
  }
  return capture ? res.stdout.trim() : "";
}

async function rpc(method, params) {
  const res = await fetch(cluster.url, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  });
  const body = await res.json();
  if (body.error) throw new Error(`${method}: ${body.error.message}`);
  return body.result;
}

const accountBytes = async (address) => {
  const { value } = await rpc("getAccountInfo", [address, { encoding: "base64", commitment: "confirmed" }]);
  return value ? { owner: value.owner, data: Buffer.from(value.data[0], "base64") } : null;
};
const parsedAccount = async (address) =>
  (await rpc("getAccountInfo", [address, { encoding: "jsonParsed", commitment: "confirmed" }])).value;
const lamports = async (address) => BigInt((await rpc("getBalance", [address, { commitment: "confirmed" }])).value);
const rentFor = async (size) => BigInt(await rpc("getMinimumBalanceForRentExemption", [size]));
const pubkeyOf = (path) => run("solana-keygen", ["pubkey", path]);
const ata = (mint, owner) =>
  JSON.parse(run("spl-token", ["address", "--token", mint, "--owner", owner, "--verbose", "--output", "json", "--url", cluster.url]))
    .associatedTokenAddress;

// Speed bump, not a security boundary (docs/runbooks/capstone-devnet.md).
async function confirmHuman() {
  if (!process.stdin.isTTY || !process.stdout.isTTY) {
    throw new Error("must be run by a person in an interactive terminal (AGENTS.md: deploys are human only)");
  }
  const { createInterface } = await import("node:readline/promises");
  const rl = createInterface({ input: process.stdin, output: process.stdout });
  const answer = await rl.question(`Type "${cluster.name}" to deploy ${PROGRAM} and initialize its config with ${opts.wallet}: `);
  rl.close();
  if (answer.trim() !== cluster.name) throw new Error("not confirmed");
}

function writeIfChanged(path, next) {
  const current = readFileSync(path, "utf8");
  if (next === current || next === current.replaceAll("\r\n", "\n")) return false;
  writeFileSync(path, next);
  return true;
}

async function readProgram(programId, so) {
  const account = await accountBytes(programId);
  if (!account) return null;
  if (account.owner !== LOADER) throw new Error(`${programId} exists but is not an upgradeable program`);
  const { programData } = parseProgramAccount(account.data);
  const data = await accountBytes(programData);
  if (!data) throw new Error(`program data account ${programData} is missing`);
  const parsed = parseProgramData(data.data);
  return { programData, authority: parsed.authority, matches: programMatches(parsed.elf, so) };
}

async function readTreasury(address) {
  const value = await parsedAccount(address);
  if (!value) return null;
  if (value.owner !== TOKEN_PROGRAM) throw new Error(`treasury ${address} is not a classic SPL token account`);
  const { mint, owner } = value.data.parsed.info;
  return { mint, owner };
}

async function readConfig(address) {
  const account = await accountBytes(address);
  return account ? decodePayConfig(account.data) : null;
}

async function initializeConfig(kit, { wallet, programId, programData, config, treasury }) {
  if (/^(usb|prompt):\/\//.test(opts.wallet)) {
    throw new Error("initialize_config is signed in this process and needs --wallet <keypair.json> for the upgrade authority");
  }
  const signer = await kit.createKeyPairSignerFromBytes(Uint8Array.from(JSON.parse(readFileSync(opts.wallet, "utf8"))));
  if (signer.address !== wallet) throw new Error(`wallet file holds ${signer.address}, expected ${wallet}`);
  const ro = kit.AccountRole.READONLY;
  const ix = {
    programAddress: programId,
    data: initializeConfigData(params.feeBps),
    accounts: [
      { address: signer.address, role: kit.AccountRole.WRITABLE_SIGNER, signer },
      { address: programId, role: ro },
      { address: programData, role: ro },
      { address: config, role: kit.AccountRole.WRITABLE },
      { address: params.mint, role: ro },
      { address: treasury, role: ro },
      { address: SYSTEM_PROGRAM, role: ro },
    ],
  };
  const { value: lifetime } = await rpc("getLatestBlockhash", [{ commitment: "confirmed" }]);
  let message = kit.createTransactionMessage({ version: "legacy" });
  message = kit.setTransactionMessageFeePayerSigner(signer, message);
  message = kit.setTransactionMessageLifetimeUsingBlockhash(
    { ...lifetime, lastValidBlockHeight: BigInt(lifetime.lastValidBlockHeight) }, message);
  message = kit.appendTransactionMessageInstruction(ix, message);
  const tx = await kit.signTransactionMessageWithSigners(message);
  const signature = kit.getSignatureFromTransaction(tx);
  await rpc("sendTransaction", [kit.getBase64EncodedWireTransaction(tx),
    { encoding: "base64", preflightCommitment: "confirmed" }]);
  const deadline = Date.now() + 90_000;
  while (Date.now() < deadline) {
    const { value: [status] } = await rpc("getSignatureStatuses", [[signature]]);
    if (status?.err) throw new Error(`initialize_config ${signature} failed: ${JSON.stringify(status.err)}`);
    if (["confirmed", "finalized"].includes(status?.confirmationStatus)) return { signature };
    await delay(1_000);
  }
  return { signature, unresolved: true };
}

async function main() {
  step(`cluster ${cluster.name} (${cluster.url}), mint ${params.mint}, fee ${params.feeBps} bps`);
  await confirmHuman();
  const signerUri = /^(usb|prompt):\/\//.test(opts.wallet);
  if (!signerUri && !existsSync(opts.wallet)) throw new Error(`wallet ${opts.wallet} not found (pass --wallet)`);
  const wallet = pubkeyOf(opts.wallet);
  const treasuryOwner = params.treasuryOwner ?? wallet;
  console.log(`wallet ${wallet}, ${formatTokenAmount(await lamports(wallet), 9)} SOL`);

  step(`program keypair (.keys/${PROGRAM}-program.json, gitignored)`);
  if (!existsSync(programKey)) {
    mkdirSync(dirname(programKey), { recursive: true });
    run("solana-keygen", ["new", "--no-bip39-passphrase", "-o", programKey], { capture: false });
  }
  const programId = pubkeyOf(programKey);
  console.log(`program id ${programId}`);

  step("sync program id into declare_id! and Anchor.toml");
  const libRs = join(root, "programs", PROGRAM, "src", "lib.rs");
  const anchorToml = join(root, "Anchor.toml");
  const changedLib = writeIfChanged(libRs, syncDeclareId(readFileSync(libRs, "utf8").replaceAll("\r\n", "\n"), programId));
  const changedToml = writeIfChanged(anchorToml, syncAnchorToml(readFileSync(anchorToml, "utf8"), programId));
  console.log(changedLib || changedToml ? "updated; commit lib.rs and Anchor.toml" : "already in sync");

  if (!opts["skip-build"]) {
    // cargo build-sbf, not anchor build: the deploy needs only the .so, and Anchor's
    // solana_version check tries to self-install agave-install on Windows.
    step("cargo build-sbf");
    run("cargo", ["build-sbf", "--manifest-path", join(root, "programs", PROGRAM, "Cargo.toml"),
      "--tools-version", PLATFORM_TOOLS, "--arch", SBPF_ARCH, "--sbf-out-dir", join(root, "target", "deploy")],
      { capture: false });
  }
  if (!existsSync(soPath)) throw new Error(`${soPath} missing; build first`);
  const so = readFileSync(soPath);
  const soSha256 = createHash("sha256").update(so).digest("hex");
  console.log(`${PROGRAM}.so ${so.length} bytes, sha256 ${soSha256}`);

  const require = createRequire(join(root, "apps", "capstone-cli", "package.json"));
  const kit = require("@solana/kit");
  const encoder = kit.getAddressEncoder();
  const [config] = await kit.getProgramDerivedAddress({ programAddress: programId, seeds: [Buffer.from("config")] });
  const [programData] = await kit.getProgramDerivedAddress({ programAddress: LOADER, seeds: [encoder.encode(programId)] });
  const treasury = ata(params.mint, treasuryOwner);

  step("read chain state");
  const record = existsSync(recordPath) ? JSON.parse(readFileSync(recordPath, "utf8")) : null;
  const mintAccount = await parsedAccount(params.mint);
  const chain = {
    mint: mintAccount ? { owner: mintAccount.owner, decimals: mintAccount.data.parsed?.info?.decimals } : null,
    program: await readProgram(programId, so),
    treasury: await readTreasury(treasury),
    config: await readConfig(config),
  };
  const expected = { mint: params.mint, treasury, treasuryOwner, feeBps: params.feeBps };
  const plan = planSteps({ record, programId, wallet, expected, chain });
  for (const s of plan) console.log(`${s.action === "run" ? "RUN " : "skip"} ${s.name}: ${s.reason}`);
  const todo = Object.fromEntries(plan.map((s) => [s.name, s.action === "run"]));

  if (todo.deploy) {
    const need = (await rentFor(so.length + 45)) + (await rentFor(so.length + 37)) + 100_000_000n;
    const have = await lamports(wallet);
    if (have < need) {
      if (cluster.name !== "localnet") {
        throw new Error(`deploying needs about ${formatTokenAmount(need, 9)} SOL. Fund the wallet at https://faucet.solana.com and rerun.`);
      }
      run("solana", ["airdrop", "10", wallet, "--url", cluster.url]);
    }
  }

  const ran = {};
  if (todo.deploy) {
    step(`deploy ${programId}`);
    // A fixed buffer keypair lets a rerun resume an interrupted upload.
    const buffer = join(root, ".keys", cluster.name, `${PROGRAM}-deploy-buffer-keypair.json`);
    if (!existsSync(buffer)) {
      mkdirSync(dirname(buffer), { recursive: true });
      run("solana-keygen", ["new", "--no-bip39-passphrase", "--silent", "--outfile", buffer]);
    }
    const out = JSON.parse(run("solana", ["program", "deploy", soPath, "--program-id", programKey, "--buffer", buffer,
      "--keypair", opts.wallet, "--upgrade-authority", opts.wallet, "--url", cluster.url,
      "--with-compute-unit-price", "20000", "--max-sign-attempts", "50", "--output", "json"]));
    ran.deploy = { signature: out.signature ?? null };
    const deployed = await readProgram(programId, so);
    if (!deployed?.matches || deployed.authority !== wallet) throw new Error("deployed program does not match the local build");
    console.log(`deployed${ran.deploy.signature ? ` in ${ran.deploy.signature}` : ""}`);
  }

  if (todo.treasury) {
    step(`treasury token account ${treasury} for ${treasuryOwner}`);
    run("spl-token", ["create-account", params.mint, "--owner", treasuryOwner, "--fee-payer", opts.wallet,
      "--url", cluster.url], { capture: false });
    const created = await readTreasury(treasury);
    if (created?.mint !== params.mint || created.owner !== treasuryOwner) throw new Error(`treasury ${treasury} was not created`);
  }

  let unresolved = null;
  if (todo.initialize) {
    step(`initialize_config at ${config}`);
    const result = await initializeConfig(kit, { wallet, programId, programData, config, treasury });
    if (result.unresolved) {
      unresolved = result.signature;
    } else {
      ran.initialize = result;
      const written = await readConfig(config);
      if (!written || written.feeBps !== params.feeBps || written.treasury !== treasury || written.mint !== params.mint) {
        throw new Error(`config at ${config} does not hold the requested values after ${result.signature}`);
      }
      console.log(`initialized in ${result.signature}`);
    }
  }

  const facts = {
    cluster: cluster.name,
    programId,
    upgradeAuthority: wallet,
    programDataAddress: programData,
    soSha256,
    configAddress: config,
    mint: params.mint,
    decimals: chain.mint.decimals,
    treasury,
    treasuryOwner,
    feeBps: params.feeBps,
  };
  const next = nextRecord(record, facts, ran, new Date().toISOString());
  if (unresolved) {
    next.initSignature = null;
    next.initializedAt = null;
  }
  const changed = diffRecord(record, next);
  mkdirSync(dirname(recordPath), { recursive: true });
  writeFileSync(recordPath, `${JSON.stringify(next, null, 2)}\n`);
  step(`recorded in deploy/${cluster.name}/settlement.json${changed.length ? ` (changed: ${changed.join(", ")})` : ""}`);
  if (unresolved) {
    console.log(`initialize_config ${unresolved} is not confirmed yet. It may still land: check it on the explorer, then rerun.`);
    process.exitCode = 2;
  }
  console.log("Commit the record, programs/tsix_payments/src/lib.rs and Anchor.toml. Never commit .keys/.");
}

main().catch(fail);
