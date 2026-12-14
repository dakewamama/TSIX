// CP-10: repeatable capstone provisioning and deploy. Run by a human with their
// own wallet; agents must not run it (it spends the wallet's SOL).
//
//   node tools/scripts/devnet.mjs [--url devnet|localnet|<url>] [--wallet <keypair.json>|usb://ledger|prompt://]
//                                 [--skip-build] [--skip-deploy] [--smoke]
//
// Every step checks chain state first, so a rerun only does what is missing.
// The script passes key file paths to the Solana CLIs and never opens them.
// Keys it creates (test mint, agent, merchant) go to .keys/<cluster>/ (gitignored).
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { requireAgaveForSbpfV3 } from "./lib/agave.mjs";
import {
  DECIMALS,
  formatTokenAmount,
  fundingShortfall,
  parseCliSummary,
  renderMintToml,
  renderRecordDoc,
  resolveCluster,
} from "./lib/devnet.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const PROGRAM = "tsix_agent_payments";
const PLATFORM_TOOLS = "v1.56";
const SBPF_ARCH = "v3";
const SMOKE_AMOUNT = "1000000";

const { values: opts } = parseArgs({
  options: {
    url: { type: "string", default: "devnet" },
    wallet: { type: "string", default: join(homedir(), ".config", "solana", "id.json") },
    "skip-build": { type: "boolean", default: false },
    "skip-deploy": { type: "boolean", default: false },
    smoke: { type: "boolean", default: false },
  },
});

const fail = (error) => {
  console.error(`\n[devnet] ${error.message}`);
  process.exit(1);
};

let cluster;
try {
  cluster = resolveCluster(opts.url);
} catch (error) {
  fail(error);
}
const keysDir = join(root, ".keys", cluster.name);
const keyPath = (name) => join(keysDir, `${name}-keypair.json`);
const step = (msg) => console.log(`\n[devnet] ${msg}`);

function run(cmd, args, { capture = true, env } = {}) {
  const res = spawnSync(cmd, args, {
    cwd: root,
    encoding: "utf8",
    // stderr stays on the terminal so Ledger and passphrase prompts are visible.
    stdio: capture ? ["inherit", "pipe", "inherit"] : "inherit",
    env: env ? { ...process.env, ...env } : process.env,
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

const accountExists = async (address) =>
  (await rpc("getAccountInfo", [address, { encoding: "base64", commitment: "confirmed" }])).value !== null;
const lamports = async (address) => BigInt((await rpc("getBalance", [address, { commitment: "confirmed" }])).value);
const tokenBalance = async (address) =>
  BigInt((await rpc("getTokenAccountBalance", [address, { commitment: "confirmed" }])).value.amount);
const pubkeyOf = (path) => run("solana-keygen", ["pubkey", path]);
const ata = (mint, owner) =>
  JSON.parse(run("spl-token", ["address", "--token", mint, "--owner", owner, "--verbose", "--output", "json", "--url", cluster.url]))
    .associatedTokenAddress;

function ensureKey(name) {
  const path = keyPath(name);
  if (!existsSync(path)) {
    mkdirSync(keysDir, { recursive: true });
    run("solana-keygen", ["new", "--no-bip39-passphrase", "--silent", "--outfile", path]);
  }
  return { path, address: pubkeyOf(path) };
}

function declaredProgramId() {
  const toml = readFileSync(join(root, "Anchor.toml"), "utf8");
  const section = new RegExp(`\\[programs\\.${cluster.name}\\][^\\[]*?${PROGRAM}\\s*=\\s*"(\\w+)"`).exec(toml);
  if (!section) throw new Error(`Anchor.toml has no [programs.${cluster.name}] ${PROGRAM} entry`);
  return section[1];
}

// Speed bump, not a security boundary: a TTY can be emulated. The boundary is the
// signer itself; use --wallet usb://ledger or prompt:// so signing needs the person.
async function confirmHuman() {
  if (!process.stdin.isTTY || !process.stdout.isTTY) {
    throw new Error("must be run by a person in an interactive terminal (AGENTS.md: deploys are human only)");
  }
  const { createInterface } = await import("node:readline/promises");
  const rl = createInterface({ input: process.stdin, output: process.stdout });
  const answer = await rl.question(`Type "${cluster.name}" to provision and deploy with ${opts.wallet}: `);
  rl.close();
  if (answer.trim() !== cluster.name) throw new Error("not confirmed");
}

async function main() {
  step(`cluster ${cluster.name} (${cluster.url})`);
  requireAgaveForSbpfV3("solana");
  await confirmHuman();
  const signerUri = /^(usb|prompt):\/\//.test(opts.wallet);
  if (!signerUri && !existsSync(opts.wallet)) throw new Error(`wallet ${opts.wallet} not found (pass --wallet)`);
  if (signerUri && opts.smoke) {
    throw new Error("--smoke signs with a keypair file; with a Ledger or prompt:// wallet run apps/capstone-cli by hand");
  }
  const owner = pubkeyOf(opts.wallet);
  const sol = await lamports(owner);
  console.log(`owner wallet ${owner}, ${Number(sol) / 1e9} SOL`);
  if (sol < 3_000_000_000n && !opts["skip-deploy"]) {
    if (cluster.name !== "localnet") {
      throw new Error("deploying needs about 3 SOL. Fund the wallet at https://faucet.solana.com and rerun.");
    }
    run("solana", ["airdrop", "10", owner, "--url", cluster.url]);
  }

  step("keys (.keys/ is gitignored)");
  const mintKey = ensureKey("test-mint");
  const agent = ensureKey("agent");
  const merchant = ensureKey("merchant");
  console.log(`test mint ${mintKey.address}\nagent     ${agent.address}\nmerchant  ${merchant.address}`);

  step("test mint");
  if (await accountExists(mintKey.address)) {
    console.log("exists");
  } else {
    run("spl-token", ["create-token", mintKey.path, "--decimals", String(DECIMALS), "--mint-authority", owner,
      "--fee-payer", opts.wallet, "--url", cluster.url], { capture: false });
  }

  step("token accounts");
  const source = ata(mintKey.address, owner);
  const destination = ata(mintKey.address, merchant.address);
  for (const [label, address, holder] of [["source", source, owner], ["destination", destination, merchant.address]]) {
    if (await accountExists(address)) {
      console.log(`${label} ${address} exists`);
    } else {
      run("spl-token", ["create-account", mintKey.address, "--owner", holder, "--fee-payer", opts.wallet,
        "--url", cluster.url], { capture: false });
    }
  }

  step("fund source with 100 tokens");
  const shortfall = fundingShortfall(await tokenBalance(source));
  if (shortfall === 0n) {
    console.log("already funded");
  } else {
    run("spl-token", ["mint", mintKey.address, formatTokenAmount(shortfall), source, "--mint-authority", opts.wallet,
      "--fee-payer", opts.wallet, "--url", cluster.url], { capture: false });
  }

  step("program mint config");
  const mintToml = join(root, "programs", PROGRAM, "test-mint.toml");
  const current = readFileSync(mintToml, "utf8");
  const next = renderMintToml(current, mintKey.address);
  if (next !== current.replaceAll("\r\n", "\n")) writeFileSync(mintToml, next);
  console.log(`test-mint.toml -> ${mintKey.address}`);

  const programId = declaredProgramId();
  const programKey = join(root, "target", "deploy", `${PROGRAM}-keypair.json`);
  if (!opts["skip-build"]) {
    // cargo build-sbf, not anchor build: Anchor's solana_version check tries to
    // self-install agave-install, which fails on Windows. Deploy needs only the .so.
    step(`cargo build-sbf (TSIX_TEST_MINT=${mintKey.address})`);
    run("cargo", ["build-sbf", "--manifest-path", join(root, "programs", PROGRAM, "Cargo.toml"),
      "--tools-version", PLATFORM_TOOLS, "--arch", SBPF_ARCH, "--sbf-out-dir", join(root, "target", "deploy")],
      { capture: false, env: { TSIX_TEST_MINT: mintKey.address } });
  }

  let deploySignature = null;
  if (!opts["skip-deploy"]) {
    step(`deploy ${programId}`);
    if (!existsSync(programKey)) throw new Error(`${programKey} missing; it holds the program ID (ADR 0009)`);
    if (pubkeyOf(programKey) !== programId) {
      throw new Error(`target/deploy keypair is ${pubkeyOf(programKey)} but Anchor.toml declares ${programId}`);
    }
    // A fixed buffer keypair lets a rerun resume an interrupted upload instead of
    // starting a new buffer. A priority fee and extra re-sign attempts keep the
    // write transactions landing on a busy public devnet RPC.
    const buffer = ensureKey("deploy-buffer");
    const out = JSON.parse(run("solana", ["program", "deploy", join(root, "target", "deploy", `${PROGRAM}.so`),
      "--program-id", programKey, "--buffer", buffer.path, "--keypair", opts.wallet, "--upgrade-authority", opts.wallet,
      "--url", cluster.url, "--with-compute-unit-price", "20000", "--max-sign-attempts", "50", "--output", "json"]));
    deploySignature = out.signature ?? null;
    console.log(`deployed ${out.programId}${deploySignature ? ` in ${deploySignature}` : ""}`);
  }

  const recordPath = join(root, "deploy", cluster.name, "capstone.json");
  const previous = existsSync(recordPath) ? JSON.parse(readFileSync(recordPath, "utf8")) : {};
  const record = {
    cluster: cluster.name,
    updatedAt: new Date().toISOString(),
    programId,
    mint: mintKey.address,
    decimals: DECIMALS,
    owner,
    agent: agent.address,
    merchant: merchant.address,
    source,
    destination,
    deploySignature: deploySignature ?? previous.deploySignature ?? null,
    smoke: previous.mint === mintKey.address ? previous.smoke : undefined,
  };

  if (opts.smoke) {
    step("smoke: register agent and pay 1 token through apps/capstone-cli");
    run("pnpm", ["--filter", "./clients/*/js", "build"], { capture: false });
    const cli = join(root, "apps", "capstone-cli", "src", "cli.mjs");
    const common = ["--owner", opts.wallet, "--url", cluster.url, "--yes"];
    console.log(run(process.execPath, [cli, "register", "--agent", agent.address, ...common]));
    const paid = run(process.execPath, [cli, "pay", "--agent", agent.path, "--merchant", merchant.address,
      "--mint", mintKey.address, "--source", source, "--destination", destination, "--amount", SMOKE_AMOUNT, ...common]);
    console.log(paid);
    record.smoke = { ...parseCliSummary(paid), amount: SMOKE_AMOUNT };
  }

  mkdirSync(dirname(recordPath), { recursive: true });
  writeFileSync(recordPath, `${JSON.stringify(record, null, 2)}\n`);
  if (cluster.name === "devnet") writeFileSync(join(root, "docs", "capstone", "devnet.md"), renderRecordDoc(record));
  step(`recorded in deploy/${cluster.name}/capstone.json${cluster.name === "devnet" ? " and docs/capstone/devnet.md" : ""}`);
  console.log("Commit test-mint.toml and the record. Never commit .keys/.");
}

main().catch(fail);
