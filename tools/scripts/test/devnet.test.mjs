import assert from "node:assert/strict";
import { test } from "node:test";
import { formatTokenAmount, fundingShortfall, isLoopbackUrl, parseCliSummary, renderMintToml, renderRecordDoc, resolveCluster } from "../lib/devnet.mjs";

test("clusters: devnet and localnet resolve, mainnet is refused", () => {
  assert.deepEqual(resolveCluster(), { name: "devnet", url: "https://api.devnet.solana.com" });
  assert.equal(resolveCluster("localnet").url, "http://127.0.0.1:8899");
  assert.equal(resolveCluster("http://localhost:8899").name, "localnet");
  assert.equal(resolveCluster("https://devnet.helius-rpc.com/?api-key=x").name, "devnet");
  assert.throws(() => resolveCluster("mainnet-beta"), /unknown cluster/);
  assert.throws(() => resolveCluster("https://api.mainnet-beta.solana.com"), /mainnet/);
  assert.throws(() => resolveCluster("https://rpc.example.com"), /refusing/);
});

test("clusters: only an exact loopback hostname is localnet; lookalikes are refused", () => {
  assert.deepEqual(resolveCluster("http://127.0.0.1:18989"), { name: "localnet", url: "http://127.0.0.1:18989" });
  assert.deepEqual(resolveCluster("http://[::1]:8899"), { name: "localnet", url: "http://[::1]:8899" });
  assert.deepEqual(resolveCluster("http://LOCALHOST:8899/"), { name: "localnet", url: "http://LOCALHOST:8899/" });
  assert.throws(() => resolveCluster("http://localhost.evil.example:8899"), /refusing http:\/\/localhost\.evil\.example:8899/);
  assert.throws(() => resolveCluster("http://127.0.0.1.evil.example/"), /refusing http:\/\/127\.0\.0\.1\.evil\.example\//);
  assert.throws(() => resolveCluster("http://evil.example/127.0.0.1"), /refusing/);
  assert.throws(() => resolveCluster("http://evil.example/?devnet=localhost"), /refusing/);
  assert.throws(() => resolveCluster("http://127.0.0.1@evil.example:8899"), /refusing/);
  assert.throws(() => resolveCluster("http://[::1"), /unknown cluster/);
  assert.equal(isLoopbackUrl("http://localhost.evil.example:8899"), false);
  assert.equal(isLoopbackUrl("ftp://127.0.0.1/"), false);
  assert.equal(isLoopbackUrl("http://[::1]/"), true);
  assert.deepEqual(resolveCluster("http://127.0.0.1.devnet.example/"), { name: "devnet", url: "http://127.0.0.1.devnet.example/" });
});

test("funding mints only the shortfall to 100 whole tokens", () => {
  assert.equal(fundingShortfall(0n), 100_000_000n);
  assert.equal(fundingShortfall(40_000_000n), 60_000_000n);
  assert.equal(fundingShortfall(100_000_000n), 0n);
  assert.equal(fundingShortfall(250_000_000n), 0n);
});

test("mint config keeps its header and replaces only the mint line", () => {
  const current = '# header\r\n# Default: Circle devnet USDC.\r\nmint = "OLD"\r\n';
  const next = renderMintToml(current, "NEW");
  assert.equal(next, '# header\n# Default: Circle devnet USDC.\nmint = "NEW"\n');
  assert.equal(renderMintToml("# only a header\n", "NEW"), '# only a header\nmint = "NEW"\n');
});

test("CLI summary lines are parsed", () => {
  const out = "Completed and verified. Payment ID 00ff\nSignature 5sig\nReceipt Rcpt1\n";
  assert.deepEqual(parseCliSummary(out), { signature: "5sig", receipt: "Rcpt1", paymentId: "00ff" });
  assert.equal(parseCliSummary("Registered. Signature 3abc\n").signature, "3abc");
});

test("record doc links devnet explorer and marks missing items", () => {
  const doc = renderRecordDoc({
    cluster: "devnet",
    updatedAt: "2026-12-02T00:00:00.000Z",
    programId: "Prog",
    mint: "Mint",
    decimals: 6,
    owner: "Own",
    agent: "Agt",
    merchant: "Mer",
    source: "Src",
    destination: "Dst",
    deploySignature: null,
  });
  assert.match(doc, /\[`Prog`\]\(https:\/\/explorer\.solana\.com\/address\/Prog\?cluster=devnet\)/);
  assert.match(doc, /\| Last deploy transaction \| not run \|/);
  assert.doesNotMatch(doc, /Smoke payment/);
});

test("mint amounts are exact decimal strings, never floats", () => {
  assert.equal(formatTokenAmount(100_000_000n), "100");
  assert.equal(formatTokenAmount(1n), "0.000001");
  assert.equal(formatTokenAmount(99_999_990n), "99.99999");
  assert.equal(formatTokenAmount(18_446_744_073_709_551_615n), "18446744073709.551615");
  assert.equal(formatTokenAmount(0n), "0");
  assert.throws(() => formatTokenAmount(1), TypeError);
  assert.throws(() => formatTokenAmount(-1n), TypeError);
});
