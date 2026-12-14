// PP-04 integration check: clone the real USDT and USDG mints from mainnet into a
// throwaway local validator, create the mirror mints on that validator, compare
// their shapes, and move a small amount of the mirrored USDG.
//
//   node tools/scripts/pp04-clone-check.mjs
//
// Mainnet is read only. The validator, every key and every transaction are local.
import { spawn, spawnSync } from "node:child_process";
import { closeSync, mkdtempSync, openSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { MIRROR_SPECS } from "./lib/mints.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const MIRROR_SCRIPT = join(root, "tools", "scripts", "mirror-mints.mjs");
const PORT = 18897;
const URL = `http://127.0.0.1:${PORT}`;
const TRANSFER_AMOUNT = 25n;

function run(cmd, args, { capture = true } = {}) {
  const res = spawnSync(cmd, args, {
    cwd: root,
    encoding: "utf8",
    stdio: capture ? ["inherit", "pipe", "pipe"] : "inherit",
  });
  if (res.error) throw new Error(`${cmd} could not start: ${res.error.message}`);
  if (res.status !== 0) {
    const detail = `${res.stdout ?? ""}${res.stderr ?? ""}`.trim();
    throw new Error(`${cmd} ${args[0]} failed (exit ${res.status})${detail ? `: ${detail}` : ""}`);
  }
  return capture ? res.stdout.trim() : "";
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

async function waitFor(fn, label, timeoutMs = 120_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      if (await fn()) return;
    } catch {}
    await sleep(500);
  }
  throw new Error(`Timed out waiting for ${label}`);
}

async function main() {
  const dir = mkdtempSync(join(tmpdir(), "tsix-pp04-"));
  const ledger = join(dir, "ledger");
  const keysDir = join(dir, "keys");
  const recordPath = join(dir, "mirror-mints.json");
  const payer = join(dir, "payer.json");
  const merchant = join(dir, "merchant.json");
  const log = openSync(join(dir, "validator.log"), "w");

  const validator = spawn(
    "solana-test-validator",
    [
      "--reset",
      "--ledger",
      ledger,
      "--quiet",
      "--rpc-port",
      String(PORT),
      "--url",
      "mainnet-beta",
      "--clone",
      MIRROR_SPECS.USDT.source,
      "--clone",
      MIRROR_SPECS.USDG.source,
    ],
    { cwd: root, stdio: ["ignore", log, log] },
  );
  closeSync(log);

  try {
    await waitFor(async () => run("solana", ["cluster-version", "--url", URL]), "local validator");
    console.log(`[pp04] cloned ${MIRROR_SPECS.USDT.source} and ${MIRROR_SPECS.USDG.source} from mainnet into ${URL}`);

    run("solana-keygen", ["new", "--no-bip39-passphrase", "--silent", "--outfile", payer]);
    run("solana-keygen", ["new", "--no-bip39-passphrase", "--silent", "--outfile", merchant]);
    const payerAddress = run("solana-keygen", ["pubkey", payer]);
    const merchantAddress = run("solana-keygen", ["pubkey", merchant]);
    run("solana", ["airdrop", "10", payerAddress, "--url", URL]);

    run(
      process.execPath,
      [
        MIRROR_SCRIPT,
        "--url",
        URL,
        "--wallet",
        payer,
        "--keys-dir",
        keysDir,
        "--record",
        recordPath,
        "--source-rpc",
        URL,
        "--yes",
      ],
      { capture: false },
    );

    const record = JSON.parse(readFileSync(recordPath, "utf8"));
    for (const label of Object.keys(MIRROR_SPECS)) {
      if (record.mints[label]?.sourceChecked !== true) throw new Error(`${label}: source comparison did not run`);
      console.log(`PASS ${label.toLowerCase()}_cloned_mint_matches_mirror`);
    }

    const usdg = record.mints.USDG.address;
    const sourceAta = JSON.parse(run("spl-token", ["address", "--token", usdg, "--owner", payerAddress, "--verbose", "--output", "json", "--url", URL])).associatedTokenAddress;
    const destinationAta = JSON.parse(run("spl-token", ["address", "--token", usdg, "--owner", merchantAddress, "--verbose", "--output", "json", "--url", URL])).associatedTokenAddress;

    run("spl-token", ["create-account", usdg, "--owner", payerAddress, "--fee-payer", payer, "--url", URL]);
    run("spl-token", ["create-account", usdg, "--owner", merchantAddress, "--fee-payer", payer, "--url", URL]);
    run("spl-token", ["mint", usdg, "100", sourceAta, "--mint-authority", payer, "--fee-payer", payer, "--url", URL]);
    run("spl-token", ["transfer", usdg, String(TRANSFER_AMOUNT), destinationAta, "--from", sourceAta, "--owner", payer, "--fee-payer", payer, "--url", URL]);
    const received = BigInt(run("spl-token", ["balance", usdg, "--owner", merchantAddress, "--url", URL]));
    if (received !== TRANSFER_AMOUNT) throw new Error(`USDG mirror transfer: expected ${TRANSFER_AMOUNT}, got ${received}`);
    console.log(`PASS usdg_mirror_transfer: ${TRANSFER_AMOUNT} base units received`);
  } finally {
    validator.kill("SIGTERM");
    await sleep(500);
    rmSync(dir, { recursive: true, force: true });
  }
}

main().catch((error) => {
  console.error(`\n[pp04] ${error.message}`);
  process.exit(1);
});
