import assert from "node:assert/strict";
import { createHash, verify } from "node:crypto";
import { once } from "node:events";
import { createServer } from "node:http";
import { test } from "node:test";
import { AgentBudgetError, agentCredential, readAgentBudget } from "@tsix/sdk/agent-budget";

const budgetPath = "/v1/organizations/acme/agents/worker/budget";
const leaked = "upstream-detail-must-not-leak";
const budget = {
  organization_id: "acme",
  agent_id: "worker",
  as_of_slot: "412000017",
  limits: [
    { mint: "So11111111111111111111111111111111111111112", limit: "5000000", remaining: "1250000", settled: "3750000", unresolved: "0", window_slots: "216000" },
    { mint: "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB", limit: "18446744073709551615", remaining: "0", settled: "18446744073709551615", unresolved: "0", window_slots: null },
  ],
};

function decodeBase58(encoded) {
  const alphabet = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
  const value = [...encoded].reduce((total, char) => total * 58n + BigInt(alphabet.indexOf(char)), 0n);
  return Buffer.from(value.toString(16).padStart(128, "0"), "hex");
}

async function startAgentControl(t, reply) {
  const requests = [];
  const server = createServer((request, response) => {
    requests.push({ method: request.method, path: request.url, headers: request.headers });
    const [status, body] = reply(request);
    response.statusCode = status;
    response.setHeader("Content-Type", "application/json");
    response.end(JSON.stringify(body));
  }).listen(0, "127.0.0.1");
  t.after(() => server.close());
  await once(server, "listening");
  return { requests, baseUrl: `http://127.0.0.1:${server.address().port}` };
}

async function credential(baseUrl) {
  const keys = await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"]);
  return { keys, credential: agentCredential({ baseUrl, organizationId: "acme", agentId: "worker", privateKey: keys.privateKey }) };
}

test("readAgentBudget signs the budget read and returns decimal strings with their mint", async (t) => {
  const agentControl = await startAgentControl(t, () => [200, { ...budget, internal: leaked }]);
  const { keys, credential: agent } = await credential(agentControl.baseUrl);
  assert.deepEqual(await readAgentBudget(agent), budget);
  const [request] = agentControl.requests;
  assert.equal(request.method, "GET");
  assert.equal(request.path, budgetPath);
  assert.equal(request.headers.authorization, undefined);
  const message = ["tsix-agent-request-v1", "GET", budgetPath, createHash("sha256").digest("hex"),
    request.headers["x-tsix-timestamp"], request.headers["x-tsix-nonce"]].join("\n");
  assert.ok(verify(null, Buffer.from(message), keys.publicKey, decodeBase58(request.headers["x-tsix-signature"])));
});

test("readAgentBudget maps statuses to fixed messages and rejects inconsistent bodies", async (t) => {
  for (const [status, body, message] of [
    [401, { message: leaked }, "Agent Control rejected the agent credential."],
    [404, { message: leaked }, "No budget is configured for this agent."],
    [503, { message: leaked }, "Agent Control budget data is unavailable."],
    [500, { message: leaked }, "Agent budget is unavailable."],
    [200, { ...budget, organization_id: "other" }, "Agent budget is unavailable."],
    [200, { ...budget, limits: [{ ...budget.limits[0], remaining: "5000001" }] }, "Agent budget is unavailable."],
    [200, { ...budget, limits: [{ ...budget.limits[0], limit: 5000000 }] }, "Agent budget is unavailable."],
    [200, { ...budget, limits: [{ ...budget.limits[0], limit: "18446744073709551616" }] }, "Agent budget is unavailable."],
    [200, { ...budget, limits: [{ ...budget.limits[0], settled: "1.5" }] }, "Agent budget is unavailable."],
    [200, { ...budget, limits: [{ ...budget.limits[0], unresolved: 0 }] }, "Agent budget is unavailable."],
    [200, { ...budget, limits: [{ ...budget.limits[0], window_slots: "0" }] }, "Agent budget is unavailable."],
  ]) {
    const agentControl = await startAgentControl(t, () => [status, body]);
    const { credential: agent } = await credential(agentControl.baseUrl);
    await assert.rejects(readAgentBudget(agent), (error) => {
      assert.ok(error instanceof AgentBudgetError);
      assert.equal(error.message, message);
      assert.ok(!error.message.includes(leaked));
      return true;
    });
  }
});

test("agentCredential refuses remote HTTP, bad IDs and keys that cannot sign", async () => {
  const keys = await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"]);
  const valid = { baseUrl: "https://agents.example", organizationId: "acme", agentId: "worker", privateKey: keys.privateKey };
  assert.equal(agentCredential(valid).baseUrl, "https://agents.example");
  assert.throws(() => agentCredential({ ...valid, baseUrl: "http://agents.example" }), TypeError);
  assert.throws(() => agentCredential({ ...valid, organizationId: "Acme" }), TypeError);
  assert.throws(() => agentCredential({ ...valid, agentId: "../worker" }), TypeError);
  assert.throws(() => agentCredential({ ...valid, privateKey: keys.publicKey }), TypeError);
});
