import { McpServer, requireScopes } from "@modelcontextprotocol/server";
import { getPaymentIntent } from "@tsix/sdk/payments";
import { z } from "zod";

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

export function createServer({ baseUrl, token }) {
  const server = new McpServer({ name: SERVER_NAME, version: "0.0.0" });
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
