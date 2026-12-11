import assert from "node:assert/strict";
import { createHash, verify } from "node:crypto";
import { once } from "node:events";
import { createServer } from "node:http";
import { test } from "node:test";
import { agentCredential } from "@tsix/sdk/agent-budget";
import { AgentInspectionError, inspectAgentTransaction } from "@tsix/sdk/agent-inspection";

const inspectionPath = "/v1/organizations/acme/agents/worker/inspections";
const leaked = "upstream-detail-must-not-leak";
const transaction = Buffer.from("fixture wire transaction bytes").toString("base64");
const intent = {
  payer: "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU",
  source_token_account: "9WzDXwBbmkg8ZTbNMqUxvQRAyrZzDsGYdLVL9zYtAWWM",
  destination_token_account: "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB",
  mint: "So11111111111111111111111111111111111111112",
  amount: "250000",
  decimals: 9,
};
const allowed = { organization_id: "acme", agent_id: "worker", verdict: "allow", reasons: [], as_of_slot: "412000017" };
const denied = {
  organization_id: "acme",
  agent_id: "worker",
  verdict: "deny",
  reasons: [{ code: "unknown_inner_program", instruction: 1, program: "MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr" }],
  as_of_slot: "412000018",
};

function decodeBase58(encoded) {
  const alphabet = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
  const value = [...encoded].reduce((total, char) => total * 58n + BigInt(alphabet.indexOf(char)), 0n);
  return Buffer.from(value.toString(16).padStart(128, "0"), "hex");
}

async function startAgentControl(t, reply) {
  const requests = [];
  const server = createServer(async (request, response) => {
    const chunks = [];
    for await (const chunk of request) chunks.push(chunk);
    const body = Buffer.concat(chunks);
    requests.push({ method: request.method, path: request.url, headers: request.headers, body });
    const [status, payload] = reply(request);
    response.statusCode = status;
    response.setHeader("Content-Type", "application/json");
    response.end(JSON.stringify(payload));
  }).listen(0, "127.0.0.1");
  t.after(() => server.close());
  await once(server, "listening");
  return { requests, baseUrl: `http://127.0.0.1:${server.address().port}` };
}

async function credential(baseUrl) {
  const keys = await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"]);
  return { keys, credential: agentCredential({ baseUrl, organizationId: "acme", agentId: "worker", privateKey: keys.privateKey }) };
}

test("inspectAgentTransaction signs the declared payment and returns an allow verdict", async (t) => {
  const agentControl = await startAgentControl(t, () => [200, { ...allowed, internal: leaked }]);
  const { keys, credential: agent } = await credential(agentControl.baseUrl);
  assert.deepEqual(await inspectAgentTransaction(agent, { transaction, intent }), allowed);
  const [request] = agentControl.requests;
  assert.equal(request.method, "POST");
  assert.equal(request.path, inspectionPath);
  assert.equal(request.headers.authorization, undefined);
  assert.equal(request.headers["content-type"], "application/json");
  assert.deepEqual(JSON.parse(request.body.toString("utf8")), {
    transaction: "Zml4dHVyZSB3aXJlIHRyYW5zYWN0aW9uIGJ5dGVz",
    intent: {
      payer: "7xKXtg2CW87d97TXJSDpbD5jBkheTqA83TZRuJosgAsU",
      source_token_account: "9WzDXwBbmkg8ZTbNMqUxvQRAyrZzDsGYdLVL9zYtAWWM",
      destination_token_account: "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB",
      mint: "So11111111111111111111111111111111111111112",
      amount: "250000",
      decimals: 9,
    },
  });
  const message = ["tsix-agent-request-v1", "POST", inspectionPath, createHash("sha256").update(request.body).digest("hex"),
    request.headers["x-tsix-timestamp"], request.headers["x-tsix-nonce"]].join("\n");
  assert.ok(verify(null, Buffer.from(message), keys.publicKey, decodeBase58(request.headers["x-tsix-signature"])));
});

test("inspectAgentTransaction returns a deny verdict with its code, instruction and program", async (t) => {
  const agentControl = await startAgentControl(t, () => [200, denied]);
  const { credential: agent } = await credential(agentControl.baseUrl);
  const verdict = await inspectAgentTransaction(agent, { transaction, intent: { ...intent, amount: 250000n } });
  assert.deepEqual(verdict, {
    organization_id: "acme",
    agent_id: "worker",
    verdict: "deny",
    reasons: [{ code: "unknown_inner_program", instruction: 1, program: "MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr" }],
    as_of_slot: "412000018",
  });
  assert.equal(JSON.parse(agentControl.requests[0].body.toString("utf8")).intent.amount, "250000");
});

test("inspectAgentTransaction maps statuses to fixed messages and rejects malformed verdicts", async (t) => {
  for (const [status, body, message] of [
    [400, { message: leaked }, "Agent Control rejected the transaction or the declared payment as malformed."],
    [401, { message: leaked }, "Agent Control rejected the agent credential."],
    [404, { message: leaked }, "No policy is configured for this agent."],
    [503, { message: leaked }, "Agent Control policy data is unavailable."],
    [500, { message: leaked }, "Transaction inspection is unavailable."],
    [200, { ...allowed, agent_id: "other" }, "Transaction inspection is unavailable."],
    [200, { ...allowed, verdict: "needs_approval" }, "Transaction inspection is unavailable."],
    [200, { ...allowed, reasons: denied.reasons }, "Transaction inspection is unavailable."],
    [200, { ...denied, reasons: [] }, "Transaction inspection is unavailable."],
    [200, { ...denied, reasons: [{ code: "Unknown Program" }] }, "Transaction inspection is unavailable."],
    [200, { ...denied, reasons: [{ code: "unknown_program", instruction: "1" }] }, "Transaction inspection is unavailable."],
    [200, { ...denied, reasons: [{ code: "unknown_program", instruction: -1 }] }, "Transaction inspection is unavailable."],
    [200, { ...denied, reasons: [{ code: "unknown_program", program: "not-a-program" }] }, "Transaction inspection is unavailable."],
    [200, { ...allowed, as_of_slot: 412000017 }, "Transaction inspection is unavailable."],
    [200, { ...allowed, as_of_slot: "18446744073709551616" }, "Transaction inspection is unavailable."],
  ]) {
    const agentControl = await startAgentControl(t, () => [status, body]);
    const { credential: agent } = await credential(agentControl.baseUrl);
    await assert.rejects(inspectAgentTransaction(agent, { transaction, intent }), (error) => {
      assert.ok(error instanceof AgentInspectionError);
      assert.equal(error.message, message);
      assert.equal(error.status, status);
      return true;
    });
    assert.equal(agentControl.requests.length, 1);
  }
});

test("inspectAgentTransaction rejects float amounts and malformed intents before any request", async (t) => {
  const agentControl = await startAgentControl(t, () => [200, allowed]);
  const { credential: agent } = await credential(agentControl.baseUrl);
  for (const [request, error] of [
    [{ transaction, intent: { ...intent, amount: 250000 } }, TypeError],
    [{ transaction, intent: { ...intent, amount: 1.5 } }, TypeError],
    [{ transaction, intent: { ...intent, amount: "1.5" } }, TypeError],
    [{ transaction, intent: { ...intent, amount: "-1" } }, TypeError],
    [{ transaction, intent: { ...intent, amount: "18446744073709551616" } }, RangeError],
    [{ transaction, intent: { ...intent, mint: "USDC" } }, TypeError],
    [{ transaction, intent: { ...intent, decimals: 6.5 } }, RangeError],
    [{ transaction, intent: { ...intent, decimals: 256 } }, RangeError],
    [{ transaction: "not base64!", intent }, TypeError],
    [{ transaction: "A".repeat(1648), intent }, TypeError],
    [{ transaction, intent: undefined }, TypeError],
  ]) {
    await assert.rejects(inspectAgentTransaction(agent, request), error, JSON.stringify(request.intent?.amount));
  }
  assert.deepEqual(agentControl.requests, []);
});
