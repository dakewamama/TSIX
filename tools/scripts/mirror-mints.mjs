// PP-04: create USDT and USDG mirror mints on a non-mainnet cluster and verify
// their shape against the real mainnet mints (read-only) or a local clone.
//
//   node tools/scripts/mirror-mints.mjs --url devnet [--wallet <keypair.json>] [--yes]
//   node tools/scripts/mirror-mints.mjs --url localnet --wallet <keypair.json> --yes
//
// Mints are created only when they do not exist. Devnet runs need an interactive
// terminal; agents must not run them (AGENTS.md).
import { spawnSync } from "node:child_process";
import { existsSync, mkdirSync, writeFileSync } from "node:fs";
import { homedir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { resolveCluster } from "./lib/devnet.mjs";
import {
  MIRROR_SPECS,
  commandAddress,
  compareMintToSpec,
  compareMints,
  createTokenArgs,
  displayArgs,
  initializeMetadataArgs,
} from "./lib/mints.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

const { values: opts } = parseArgs({
  options: {
    url: { type: "string", default: "devnet" },
    wallet: { type: "string", default: join(homedir(), ".config", "solana", "id.json") },
    "keys-dir": { type: "string" },
    record: { type: "string" },
    "source-rpc": { type: "string", default: "https://api.mainnet-beta.solana.com" },
    "skip-source": { type: "boolean", default: false },
    yes: { type: "boolean", default: false },
  },
});

const fail = (error) => {
  console.error(`\n[mirrors] ${error.message}`);
  process.exit(1);
};

function run(cmd, args, { capture = true } = {}) {
  const res = spawnSync(cmd, args, {
    cwd: root,
    encoding: "utf8",
    stdio: capture ? ["inherit", "pipe", "pipe"] : "inherit",
  });
  if (res.error) throw new Error(`${cmd} could not start: ${res.error.message}. Is the Agave CLI on PATH?`);
  if (res.status !== 0) {
    const detail = `${res.stdout ?? ""}${res.stderr ?? ""}`.trim();
    throw new Error(`${cmd} ${args[0]} failed (exit ${res.status})${detail ? `: ${detail}` : ""}`);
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

function ensureKey(name) {
  const path = join(keysDir, `${name}.json`);
  if (!existsSync(path)) {
    mkdirSync(keysDir, { recursive: true });
    run("solana-keygen", ["new", "--no-bip39-passphrase", "--silent", "--outfile", path]);
  }
  return { path, address: run("solana-keygen", ["pubkey", path]) };
}

function readMint(address, url) {
  return JSON.parse(run("spl-token", displayArgs(address, url)));
}

function readSource(spec) {
  try {
    return readMint(spec.source, opts["source-rpc"]);
  } catch (error) {
    if (opts["skip-source"]) {
      console.warn(`[mirrors] ${spec.label}: source read skipped (${error.message})`);
      return null;
    }
    throw new Error(
      `cannot read source mint ${spec.source} from ${opts["source-rpc"]}: ${error.message}. Pass --skip-source to verify against the built-in spec only.`,
    );
  }
}

async function confirmHuman() {
  if (cluster.name !== "devnet") return;
  if (!process.stdin.isTTY || !process.stdout.isTTY) {
    throw new Error("devnet mints must be created by a person in an interactive terminal (AGENTS.md)");
  }
  const { createInterface } = await import("node:readline/promises");
  const rl = createInterface({ input: process.stdin, output: process.stdout });
  const answer = await rl.question(`Type "devnet" to create mirror mints with ${opts.wallet}: `);
  rl.close();
  if (answer.trim() !== "devnet") throw new Error("not confirmed");
}

let cluster;
try {
  cluster = resolveCluster(opts.url);
} catch (error) {
  fail(error);
}
const keysDir = opts["keys-dir"] ?? join(root, ".keys", cluster.name);
const recordPath = opts.record ?? join(root, "deploy", cluster.name, "mirror-mints.json");

async function main() {
  console.log(`[mirrors] cluster ${cluster.name} (${cluster.url})`);
  console.log(`[mirrors] source ${opts["skip-source"] ? "skipped" : `${opts["source-rpc"]} (read-only)`}`);
  await confirmHuman();

  if (!existsSync(opts.wallet)) throw new Error(`wallet ${opts.wallet} not found (pass --wallet)`);
  const owner = run("solana-keygen", ["pubkey", opts.wallet]);
  const sol = await lamports(owner);
  if (cluster.name === "localnet" && sol < 2_000_000_000n) {
    run("solana", ["airdrop", "5", owner, "--url", cluster.url], { capture: false });
  } else if (cluster.name === "devnet" && sol < 50_000_000n) {
    throw new Error("creating two mints needs about 0.05 SOL. Fund the wallet at https://faucet.solana.com and rerun.");
  }

  const mints = {};
  for (const spec of Object.values(MIRROR_SPECS)) {
    const key = ensureKey(`mirror-${spec.label.toLowerCase()}`);
    if (await accountExists(key.address)) {
      console.log(`[mirrors] ${spec.label}: exists ${key.address}`);
    } else {
      const address = commandAddress(run("spl-token", createTokenArgs(spec, {
        mintKeypair: key.path,
        owner,
        wallet: opts.wallet,
        url: cluster.url,
      })));
      if (address !== key.address) throw new Error(`${spec.label}: spl-token returned ${address}, expected ${key.address}`);
      console.log(`[mirrors] ${spec.label}: created ${key.address}`);
    }

    let mirror = readMint(key.address, cluster.url);
    const hasMetadata = (mirror.extensions ?? []).some((entry) => entry.extension === "tokenMetadata");
    if (spec.metadata && !hasMetadata) {
      run("spl-token", initializeMetadataArgs(spec, { mint: key.address, authority: opts.wallet, url: cluster.url }));
      mirror = readMint(key.address, cluster.url);
    }

    const specDifferences = compareMintToSpec(mirror, spec);
    if (specDifferences.length) throw new Error(`${spec.label} does not match the PP-04 spec: ${specDifferences.join("; ")}`);

    const source = readSource(spec);
    const sourceDifferences = source ? compareMints(source, mirror) : [];
    if (sourceDifferences.length) {
      throw new Error(`${spec.label} mirror differs from source ${spec.source}: ${sourceDifferences.join("; ")}`);
    }
    if (source) console.log(`[mirrors] ${spec.label}: matches ${spec.source}`);

    mints[spec.label] = {
      address: key.address,
      source: spec.source,
      programId: mirror.programId,
      decimals: mirror.decimals,
      extensions: (mirror.extensions ?? []).map((entry) => entry.extension),
      sourceChecked: source !== null,
    };
    const suffix = cluster.name === "devnet" ? "?cluster=devnet" : "";
    console.log(`[mirrors] ${spec.label}: https://explorer.solana.com/address/${key.address}${suffix}`);
  }

  const record = {
    cluster: cluster.name,
    updatedAt: new Date().toISOString(),
    owner,
    sourceRpc: opts["skip-source"] ? null : opts["source-rpc"],
    mints,
  };
  mkdirSync(dirname(recordPath), { recursive: true });
  writeFileSync(recordPath, `${JSON.stringify(record, null, 2)}\n`);
  console.log(`[mirrors] recorded in ${recordPath}`);
  if (cluster.name === "devnet") console.log("Commit the record. Never commit .keys/.");
}

main().catch(fail);
