// AP-04 / AP-05 rehearsal of the live get_budget check on a Surfpool fork of devnet.
//
// Runs the same provisioning code as swig-agent-devnet.mjs with generated throwaway signers in a
// temporary directory (no wallet, no .keys/), then starts agent-control against the fork, registers
// the agents, reads each budget with the TS SDK signed request and through the MCP stdio server's
// get_budget tool, and asserts the literal limit and remaining values.
//
//   node tools/scripts/ap04-budget-surfpool.mjs --rpc http://127.0.0.1:8899 \
//     --database-url postgres://USER@127.0.0.1:PORT/agents
//
// Needs a running Surfpool (`surfpool start --network devnet --no-deploy --ci`), a throwaway
// Postgres database, cargo, and the Agave CLI (`solana`, `solana-keygen`, `spl-token`) on PATH.
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { startDevIssuer } from "./mcp-dev-issuer.mjs";
import { provision } from "./swig-agent-devnet.mjs";

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const { values: opts } = parseArgs({
  options: {
    rpc: { type: "string", default: "http://127.0.0.1:8899" },
    "database-url": { type: "string" },
    port: { type: "string", default: "18081" },
  },
});
if (!/^http:\/\/(127\.0\.0\.1|localhost):\d+$/.test(opts.rpc)) throw new Error("--rpc must be a loopback Surfpool URL");
if (!opts["database-url"]) throw new Error("--database-url is required (a throwaway Postgres database)");

const mcpRequire = createRequire(join(repoRoot, "apps", "mcp-server", "package.json"));
const load = (name) => import(pathToFileURL(mcpRequire.resolve(name)).href);
const { agentCredential, readAgentBudget } = await load("@tsix/sdk/agent-budget");
const { Client } = await load("@modelcontextprotocol/client");
const { StdioClientTransport } = await load("@modelcontextprotocol/client/stdio");
const { StreamableHTTPClientTransport } = await load("@modelcontextprotocol/client");

const exe = (name) => (process.platform === "win32" ? `${name}.exe` : name);
const say = (line) => console.log(line);

function run(cmd, args) {
  const res = spawnSync(cmd, args, { cwd: repoRoot, encoding: "utf8" });
  if (res.status !== 0) throw new Error(`${cmd} ${args[0]} failed: ${res.stdout}${res.stderr}`);
  return res.stdout.trim();
}

async function rpc(method, params = []) {
  const res = await fetch(opts.rpc, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  });
  const body = await res.json();
  if (body.error) throw new Error(`${method}: ${body.error.message}`);
  return body.result;
}

async function waitFor(check, label, timeoutMs = 60_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      if (await check()) return;
    } catch {
      // Retry until the deadline.
    }
    await new Promise((r) => setTimeout(r, 400));
  }
  throw new Error(`timed out waiting for ${label}`);
}

const work = mkdtempSync(join(tmpdir(), "tsix-ap04-"));
const children = [];
const closers = [];

async function main() {
  run(exe("cargo"), ["build", "--locked", "-p", "agent-control", "--bin", "agent-control", "--bin", "swig-encode"]);
  const encoder = join(repoRoot, "target", "debug", exe("swig-encode"));

  const wallet = join(work, "funding-wallet.json");
  run("solana-keygen", ["new", "--no-bip39-passphrase", "--silent", "--outfile", wallet]);
  const funder = run("solana-keygen", ["pubkey", wallet]);
  await rpc("requestAirdrop", [funder, 5_000_000_000]);
  await waitFor(async () => (await rpc("getBalance", [funder, { commitment: "confirmed" }])).value >= 5_000_000_000, "airdrop");

  const mintKey = join(work, "mint.json");
  run("solana-keygen", ["new", "--no-bip39-passphrase", "--silent", "--outfile", mintKey]);
  const common = ["--url", opts.rpc, "--fee-payer", wallet];
  run("spl-token", ["create-token", "--decimals", "6", "--mint-authority", funder, ...common, mintKey]);
  const mint = run("solana-keygen", ["pubkey", mintKey]);
  run("spl-token", ["create-account", mint, "--owner", funder, ...common]);
  const funderAccount = run("spl-token", ["address", "--token", mint, "--owner", funder, "--verbose", "--url", opts.rpc])
    .match(/Associated token address: (\S+)/)[1];
  run("spl-token", ["mint", mint, "100", funderAccount, "--mint-authority", wallet, ...common]);
  say(`SETUP funder=${funder} mint=${mint} decimals=6 funder_balance=100000000`);

  const cluster = { name: "surfpool", url: opts.rpc };
  const base = { cluster, confirm: false, wallet, mint, encoder, "keys-dir": join(work, "keys"), fund: "5000000" };
  const organization = `ap04-${Date.now().toString(36)}`;
  const agents = [
    { organization, agent: "worker", limit: "25000000" },
    { organization, agent: "subscriber", "recurring-limit": "7000000", "window-slots": "216000" },
  ];
  const results = [];
  for (const agent of agents) {
    const options = { ...base, ...agent, record: join(work, `${agent.agent}.json`) };
    const first = await provision(options);
    const again = await provision(options);
    assert.equal(again.record.swig, first.record.swig);
    assert.equal(again.record.signatures.create, first.record.signatures.create);
    assert.equal(again.record.fundedUnits, "5000000");
    say(`PASS provision ${agent.agent} swig=${first.record.swig} role=${first.record.roleId} funded=${first.record.fundedUnits} (rerun reused it)`);
    results.push(first);
  }

  const registryToken = `ap04-${crypto.randomUUID()}`;
  const baseUrl = `http://127.0.0.1:${opts.port}`;
  const agentControl = spawn(join(repoRoot, "target", "debug", exe("agent-control")), [], {
    cwd: repoRoot,
    env: {
      ...process.env,
      AGENT_CONTROL_DATABASE_URL: opts["database-url"],
      AGENT_CONTROL_ADDR: `127.0.0.1:${opts.port}`,
      AGENT_CONTROL_REGISTRY_TOKEN: registryToken,
      AGENT_CONTROL_SOLANA_RPC_URL: opts.rpc,
      AGENT_CONTROL_SOLANA_LOCALNET: "true",
      AGENT_CONTROL_SWIG_BINDINGS: results.map((r) => r.record.binding).join(","),
    },
    stdio: ["ignore", "inherit", "inherit"],
  });
  children.push(agentControl);
  await waitFor(async () => (await fetch(`${baseUrl}/healthz`)).ok, "agent-control");
  say(`PASS agent-control up on ${baseUrl} with ${results.length} Swig bindings`);

  for (const result of results) {
    for (const { method, path, body } of result.registration) {
      const response = await fetch(`${baseUrl}${path}`, {
        method,
        headers: { authorization: `Bearer ${registryToken}`, ...(body ? { "content-type": "application/json" } : {}) },
        body: body ? JSON.stringify(body) : undefined,
      });
      assert.equal(response.status, 204, `${method} ${path}`);
    }
  }
  say(`PASS registered organization ${organization} and agents worker, subscriber`);

  for (const result of results) {
    const { organizationId, agentId } = result.record;
    const pkcs8 = readFileSync(result.requestKeyPath, "utf8").trim();
    const privateKey = await crypto.subtle.importKey("pkcs8", Buffer.from(pkcs8, "base64"), "Ed25519", false, ["sign"]);
    const budget = await readAgentBudget(agentCredential({ baseUrl, organizationId, agentId, privateKey }));
    assert.deepEqual(budget.limits, [result.expected]);
    say(`PASS sdk GET budget ${organizationId}/${agentId} as_of_slot=${budget.as_of_slot} ${JSON.stringify(budget.limits)}`);

    const client = new Client({ name: "ap04-surfpool", version: "1.0.0" });
    await client.connect(new StdioClientTransport({
      command: process.execPath,
      args: [join(repoRoot, "apps", "mcp-server", "src", "stdio.js")],
      env: {
        ...process.env,
        TSIX_AGENT_CONTROL_BASE_URL: baseUrl,
        TSIX_AGENT_ORGANIZATION_ID: organizationId,
        TSIX_AGENT_ID: agentId,
        TSIX_AGENT_REQUEST_KEY: pkcs8,
      },
    }));
    try {
      const { tools } = await client.listTools();
      assert.deepEqual(tools.map((t) => t.name), ["get_budget"]);
      const call = await client.callTool({ name: "get_budget", arguments: {} });
      assert.ok(!call.isError, JSON.stringify(call.content));
      assert.equal(call.structuredContent.organization_id, organizationId);
      assert.equal(call.structuredContent.agent_id, agentId);
      assert.deepEqual(call.structuredContent.limits, [result.expected]);
      say(`PASS mcp stdio get_budget ${organizationId}/${agentId} as_of_slot=${call.structuredContent.as_of_slot} ${JSON.stringify(call.structuredContent.limits)}`);
    } finally {
      await client.close();
    }
  }

  const [worker] = results;
  const issuer = await startDevIssuer();
  closers.push(() => issuer.close());
  const resource = `http://127.0.0.1:${Number(opts.port) + 1}/mcp`;
  const http = spawn(process.execPath, [join(repoRoot, "apps", "mcp-server", "src", "http.js")], {
    cwd: repoRoot,
    env: {
      ...process.env,
      TSIX_MCP_RESOURCE_URL: resource,
      TSIX_MCP_OAUTH_ISSUER: issuer.issuer,
      TSIX_MCP_OAUTH_JWKS_URL: issuer.jwksUrl,
      TSIX_MCP_PORT: String(Number(opts.port) + 1),
      TSIX_AGENT_CONTROL_BASE_URL: baseUrl,
      TSIX_AGENT_ORGANIZATION_ID: worker.record.organizationId,
      TSIX_AGENT_ID: worker.record.agentId,
      TSIX_AGENT_REQUEST_KEY: readFileSync(worker.requestKeyPath, "utf8").trim(),
    },
    stdio: ["ignore", "inherit", "inherit"],
  });
  children.push(http);
  await waitFor(async () => (await fetch(resource, { method: "POST" })).status === 401, "MCP HTTP server");
  const httpClient = async (subject, scope) => {
    const token = await issuer.sign({ resource, subject, scope });
    const client = new Client({ name: "ap04-surfpool-http", version: "1.0.0" });
    await client.connect(new StreamableHTTPClientTransport(new URL(resource), { authProvider: { token: async () => token } }));
    return client;
  };
  const subject = `${worker.record.organizationId}/${worker.record.agentId}`;
  const allowed = await httpClient(subject, "budget:read");
  try {
    const call = await allowed.callTool({ name: "get_budget", arguments: {} });
    assert.ok(!call.isError, JSON.stringify(call.content));
    assert.deepEqual(call.structuredContent.limits, [worker.expected]);
    say(`PASS mcp http get_budget sub=${subject} as_of_slot=${call.structuredContent.as_of_slot} ${JSON.stringify(call.structuredContent.limits)}`);
  } finally {
    await allowed.close();
  }
  const otherSubject = `${results[1].record.organizationId}/${results[1].record.agentId}`;
  const other = await httpClient(otherSubject, "budget:read");
  try {
    assert.deepEqual((await other.listTools()).tools.map((t) => t.name), []);
    say(`PASS mcp http hides get_budget from a token for another agent (sub=${otherSubject})`);
  } finally {
    await other.close();
  }
  say("ALL CHECKS PASSED");
}

try {
  await main();
} finally {
  for (const child of children) child.kill();
  for (const close of closers) close();
  await new Promise((r) => setTimeout(r, 300));
  rmSync(work, { recursive: true, force: true });
}
