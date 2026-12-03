import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { createInterface } from "node:readline";
import { setTimeout as delay } from "node:timers/promises";
import { fileURLToPath } from "node:url";

const rpcUrl = "https://402.surfnet.dev:8899";
const x402SandboxNetwork = "solana:EtWTRABZaYq6iMfeYKouRu166VU2xqa1";
const mint = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v";
const tokenProgram = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
const gateway = "http://127.0.0.1:14204";
const amount = "1000";
const fixture = fileURLToPath(new URL("./rs-04-exact.yaml", import.meta.url));

function fromHeader(value) {
  assert.ok(value, "expected a payment protocol header");
  return JSON.parse(Buffer.from(value, "base64").toString("utf8"));
}

async function rpc(method, params) {
  const response = await fetch(rpcUrl, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
    signal: AbortSignal.timeout(15_000),
  });
  assert.ok(response.ok, `sandbox RPC HTTP ${response.status}`);
  const { error, result } = await response.json();
  assert.equal(error, undefined, JSON.stringify(error));
  return result;
}

async function callPay(exe, env, origin, cap) {
  const child = spawn(exe, ["--sandbox", "mcp", "--allow-origin", origin,
    "--allow-network", "devnet", "--max-payment", cap], { env, windowsHide: true });
  const lines = createInterface({ input: child.stdout });
  const rpcMessages = lines[Symbol.asyncIterator]();
  const timer = setTimeout(() => child.kill("SIGKILL"), 60_000);
  let stderr = "";
  child.stderr.setEncoding("utf8");
  child.stderr.on("data", (chunk) => { stderr = (stderr + chunk).slice(-1200); });
  const send = (method, params, id) => {
    child.stdin.write(`${JSON.stringify({ jsonrpc: "2.0", id, method, params })}\n`);
  };
  async function receive(id) {
    for (;;) {
      const { value, done } = await rpcMessages.next();
      if (done) throw new Error(`Pay MCP closed before replying to request ${id}. ${stderr}`);
      const reply = JSON.parse(value);
      if (reply.id === id && !reply.method) {
        assert.equal(reply.error, undefined, JSON.stringify(reply.error));
        return reply.result;
      }
      assert.equal(reply.id, undefined, `unexpected MCP server request: ${reply.method}`);
    }
  }
  try {
    send("initialize", { protocolVersion: "2025-06-18", capabilities: {},
      clientInfo: { name: "tsix-rs04", version: "1" } }, 1);
    await receive(1);
    send("notifications/initialized", {});
    send("tools/call", { name: "curl", arguments: { url: `${origin}/report` } }, 2);
    return await receive(2);
  } finally {
    clearTimeout(timer);
    lines.close();
    await stop(child);
  }
}

async function stop(child) {
  if (child.exitCode !== null || child.signalCode !== null) return;
  const exited = new Promise((done) => child.once("exit", done));
  child.kill("SIGKILL");
  await exited;
}

async function checkTransfer(signature, offer) {
  assert.match(signature, /^[1-9A-HJ-NP-Za-km-z]{87,88}$/);
  const result = await rpc("getTransaction", [signature, {
    commitment: "confirmed", encoding: "jsonParsed", maxSupportedTransactionVersion: 1,
  }]);
  assert.equal(result?.meta?.err, null, "the receipt must refer to a confirmed transaction");
  const transfers = result.transaction.message.instructions.filter(
    (ix) => ix.programId === tokenProgram && ix.parsed?.type === "transferChecked",
  );
  assert.equal(transfers.length, 1);
  const { destination, authority, mint: observedMint, tokenAmount } = transfers[0].parsed.info;
  assert.equal(observedMint, mint);
  assert.equal(tokenAmount.amount, amount);
  const index = result.transaction.message.accountKeys.findIndex(({ pubkey }) => pubkey === destination);
  const balance = (side) => result.meta[side].find((entry) => entry.accountIndex === index);
  const before = BigInt(balance("preTokenBalances")?.uiTokenAmount.amount ?? "0");
  const after = balance("postTokenBalances");
  assert.equal(after.owner, offer.payTo);
  assert.equal(BigInt(after.uiTokenAmount.amount) - before, BigInt(amount));
  return { signature, slot: result.slot, payer: authority,
    recipient: offer.payTo, destination, mint, tokenProgram, amount, network: offer.network };
}

const [payBinary] = process.argv.slice(2);
assert.notEqual(process.platform, "win32", "run with Linux Node and Pay in WSL to isolate the Pay profile");
assert.ok(payBinary, "pass the absolute path to Pay CLI 0.30.0");
const exe = resolve(payBinary);
const scratch = await mkdtemp(join(tmpdir(), "tsix-rs04-"));
const config = join(scratch, "config.toml");
await writeFile(config, "");
const env = Object.fromEntries(Object.entries(process.env).filter(([key]) => !/^PAY_/i.test(key)));
Object.assign(env, { HOME: scratch, TMPDIR: scratch, PAY_CONFIG: config,
  PAY_NETWORK_ENFORCED: "localnet", PAY_RPC_URL: rpcUrl });
const server = spawn(exe, ["--no-dna", "--sandbox", "gate", "api", fixture, "--bind", new URL(gateway).host,
  "--no-register", "--rpc-url", rpcUrl], { env, windowsHide: true });
server.stdout.resume();
let gatewayLog = "";
server.stderr.setEncoding("utf8");
server.stderr.on("data", (chunk) => { gatewayLog = (gatewayLog + chunk).slice(-1800); });
const observed = [];
const proxy = createServer(async (request, response) => {
  try {
    assert.equal(request.url, "/report");
    const upstream = await fetch(`${gateway}/report`, {
      headers: request.headers, redirect: "error", signal: AbortSignal.timeout(25_000),
    });
    const receipt = upstream.headers.get("payment-response");
    observed.push({ status: upstream.status, signed: Boolean(request.headers["payment-signature"]), receipt });
    response.writeHead(upstream.status, Object.fromEntries(upstream.headers));
    response.end(Buffer.from(await upstream.arrayBuffer()));
  } catch {
    response.writeHead(502).end();
  }
});

try {
  const deadline = Date.now() + 100_000;
  let response;
  while (!response && Date.now() < deadline && server.exitCode === null) {
    response = await fetch(`${gateway}/report`, { signal: AbortSignal.timeout(2000) }).catch(() => null);
    if (!response) await delay(500);
  }
  assert.ok(response, `sandbox gateway did not start. ${gatewayLog}`);
  assert.equal(response.status, 402);
  const challenge = fromHeader(response.headers.get("payment-required"));
  assert.equal(challenge.x402Version, 2);
  assert.equal(challenge.accepts.length, 1);
  const [offer] = challenge.accepts;
  assert.equal(offer.scheme, "exact");
  assert.equal(offer.network, x402SandboxNetwork);
  assert.equal(offer.asset, mint);
  assert.equal(offer.amount, amount);
  await new Promise((done) => proxy.listen(0, "127.0.0.1", done));
  const origin = `http://127.0.0.1:${proxy.address().port}`;

  const denied = await callPay(exe, env, origin, "$0.0005");
  assert.equal(denied.isError, true);
  const denial = denied.content.map(({ text }) => text).join("\n");
  assert.match(denial, /MCP permission denied:.*(cap|maximum|limit)/i);
  assert.deepEqual(observed.splice(0), [{ status: 402, signed: false, receipt: null }]);
  console.log(JSON.stringify({ denial }));

  const allowed = await callPay(exe, env, origin, "$0.001");
  assert.ok(!allowed.isError, JSON.stringify(allowed));
  assert.deepEqual(observed.map(({ status, signed }) => [status, signed]), [[402, false], [200, true]]);
  const { receipt } = observed[1];
  assert.ok(receipt, "missing PAYMENT-RESPONSE header");
  console.log(JSON.stringify({ receipt }));
  console.log(JSON.stringify(await checkTransfer(receipt, offer)));
} finally {
  proxy.close();
  await stop(server);
  await rm(scratch, { recursive: true, force: true });
}
