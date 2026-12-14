import { McpServer, requireScopes } from "@modelcontextprotocol/server";
import { AgentBudgetError, agentCredential, readAgentBudget } from "@tsix/sdk/agent-budget";
import { getPaymentIntent } from "@tsix/sdk/payments";
import { z } from "zod";
import { PAY_SCOPE, registerPayTool } from "./pay.js";

export { PAY_SCOPE };

export const SERVER_NAME = "tsix-mcp";

const intentId = z.string().min(1).max(128).regex(/^[A-Za-z0-9_-]+$/);
const paymentStatus = z.enum([
  "requires_payment", "processing", "requires_action", "succeeded", "expired",
  "canceled", "failed", "refund_pending", "refunded",
]);
const paymentResponse = z.object({ intent: z.object({ intent_id: intentId }), status: paymentStatus });

const paymentErrors = new Map([
  [401, "Payments rejected the configured credential."],
  [403, "The configured credential cannot read this payment."],
  [404, "Payment intent was not found."],
  [501, "This Payments deployment does not provide intent status."],
]);

const units = z.string().regex(/^(0|[1-9][0-9]{0,19})$/);
const budgetOutput = z.object({
  organization_id: z.string(),
  agent_id: z.string(),
  as_of_slot: units,
  limits: z.array(z.object({
    mint: z.string(),
    limit: units,
    remaining: units,
    settled: units,
    unresolved: units,
    window_slots: z.string().regex(/^[1-9][0-9]{0,19}$/).nullable(),
  })),
});

export function createServer({ baseUrl, token, agent, enablePay = false, payTimeoutMs } = {}) {
  const server = new McpServer({ name: SERVER_NAME, version: "0.0.0" });
  if (agent) {
    const credential = agentCredential(agent);
    registerBudgetTool(server, credential);
    if (enablePay === true) registerPayTool(server, credential, { timeoutMs: payTimeoutMs });
  }
  if (!baseUrl || !token) return server;
  server.registerTool("get_payment_status", {
    description: "Read the current status of a payment intent.",
    inputSchema: z.strictObject({ intent_id: intentId }),
    outputSchema: z.object({ intent_id: intentId, status: paymentStatus }),
    annotations: { readOnlyHint: true, openWorldHint: true },
    scopeChallenge: requireScopes("payments:read"),
  }, async ({ intent_id }, { mcpReq }) => {
    const { data, response } = await getPaymentIntent({
      auth: token,
      baseUrl,
      path: { intent_id },
      signal: AbortSignal.any([mcpReq.signal, AbortSignal.timeout(5_000)]),
      fetch: (request) => fetch(request, { redirect: "error" }),
    }).catch(() => ({}));
    const parsed = paymentResponse.safeParse(data);
    if (response?.status !== 200 || !parsed.success || parsed.data.intent.intent_id !== intent_id) {
      const text = paymentErrors.get(response?.status) ?? "Payment status is unavailable.";
      return { isError: true, content: [{ type: "text", text }] };
    }
    const status = { intent_id, status: parsed.data.status };
    return { structuredContent: status, content: [{ type: "text", text: JSON.stringify(status) }] };
  });
  return server;
}

function registerBudgetTool(server, credential) {
  server.registerTool("get_budget", {
    description: "Read this agent's spending limits per mint. Amounts are integer base units as decimal strings; " +
      "window_slots is the window length in slots, or null for a limit that never resets.",
    inputSchema: z.strictObject({}),
    outputSchema: budgetOutput,
    annotations: { readOnlyHint: true, openWorldHint: true },
    scopeChallenge: requireScopes("budget:read"),
  }, async (_input, { mcpReq }) => {
    try {
      const budget = await readAgentBudget(credential, { signal: AbortSignal.any([mcpReq.signal, AbortSignal.timeout(5_000)]) });
      return { structuredContent: budget, content: [{ type: "text", text: JSON.stringify(budget) }] };
    } catch (error) {
      const text = error instanceof AgentBudgetError ? error.message : "Agent budget is unavailable.";
      return { isError: true, content: [{ type: "text", text }] };
    }
  });
}
