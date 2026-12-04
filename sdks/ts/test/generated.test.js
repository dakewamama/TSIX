import assert from "node:assert/strict";
import { test } from "node:test";
import { getAgentIdentity } from "@tsix/sdk/agent-control";
import { getHealth } from "@tsix/sdk/payments";
import { signAgentRequest } from "../src/index.js";

test("generated Agent Control operation supports signed Fetch requests", async () => {
  const key = await crypto.subtle.generateKey("Ed25519", false, ["sign", "verify"]);
  const identity = { organization_id: "org", agent_id: "agent", registration_grants_transfer: false };
  const result = await getAgentIdentity({
    baseUrl: "https://agents.example",
    path: { organization_id: "org", agent_id: "agent" },
    headers: { "X-TSIX-Timestamp": "", "X-TSIX-Nonce": "", "X-TSIX-Signature": "" },
    fetch: async (request) => {
      const signed = await signAgentRequest(request, key.privateKey);
      assert.equal(signed.url, "https://agents.example/v1/organizations/org/agents/agent");
      assert.equal(signed.method, "GET");
      assert.match(signed.headers.get("X-TSIX-Signature"), /^[1-9A-HJ-NP-Za-km-z]{64,88}$/);
      return Response.json(identity);
    },
  });
  assert.deepEqual(result.data, identity);
});

test("generated Payments operation uses its own origin and route", async () => {
  const result = await getHealth({
    baseUrl: "https://payments.example",
    fetch: async (request) => {
      assert.equal(request.url, "https://payments.example/healthz");
      assert.equal(request.method, "GET");
      return Response.json({ status: "ok" });
    },
  });
  assert.deepEqual(result.data, { status: "ok" });
});
