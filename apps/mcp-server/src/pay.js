import { requireScopes } from "@modelcontextprotocol/server";
import { Money, signAgentRequest } from "@tsix/sdk";
import { z } from "zod";
import { isLoopbackHost } from "./config.js";

export const PAY_SCOPE = "payments:write";

const DEFAULT_PAY_TIMEOUT_MS = 15_000;
const U64_MAX = (1n << 64n) - 1n;

const idempotencyKeySchema = z.string().min(1).max(128).regex(/^[\x21-\x7E]+$/);
const approvalIdSchema = z.string().min(1).max(128).regex(/^[A-Za-z0-9_-]+$/);
const executionIdSchema = z.string().min(1).max(128).regex(/^[A-Za-z0-9_-]+$/);
const base58SignatureSchema = z.string().min(1).max(128).regex(/^[1-9A-HJ-NP-Za-km-z]+$/);

function isSolanaAddress(value) {
  if (typeof value !== "string") return false;
  try {
    new Money("1", value);
    return true;
  } catch {
    return false;
  }
}

const solanaAddressSchema = z.string().refine(
  isSolanaAddress,
  "Must be a canonical Base58 Solana address.",
);

const positiveAmountSchema = z.string()
  .regex(/^[1-9][0-9]{0,19}$/, "Amount must be a positive integer string in base units.")
  .refine((value) => BigInt(value) <= U64_MAX, "Amount exceeds unsigned 64-bit base units.");

const networkSchema = z.enum(["solana-devnet", "solana-localnet"]);

const payInputSchema = z.strictObject({
  idempotency_key: idempotencyKeySchema,
  amount: positiveAmountSchema,
  mint: solanaAddressSchema,
  network: networkSchema,
  destination: solanaAddressSchema,
  approval_id: approvalIdSchema.optional(),
});

const expiresAtSchema = z.union([z.string().min(1).max(64), z.number().int().nonnegative()]);

const payOutputSchema = z.object({
  outcome: z.enum(["submitted", "confirmed", "requires_approval", "unresolved"]),
  execution_id: executionIdSchema.optional(),
  signature: base58SignatureSchema.optional(),
  approval_id: approvalIdSchema.optional(),
  approval_url: z.string().optional(),
  expires_at: expiresAtSchema.optional(),
  idempotency_key: idempotencyKeySchema.optional(),
  guidance: z.string().optional(),
});

const upstreamSubmittedSchema = z.object({
  outcome: z.enum(["submitted", "confirmed"]),
  execution_id: executionIdSchema,
  signature: base58SignatureSchema.optional(),
});

const upstreamApprovalSchema = z.object({
  outcome: z.literal("requires_approval"),
  approval_id: approvalIdSchema,
  approval_url: z.string().optional(),
  magic_link_url: z.string().optional(),
  expires_at: expiresAtSchema,
  execution_id: executionIdSchema.optional(),
});

const upstreamUnresolvedSchema = z.object({
  outcome: z.literal("unresolved"),
  execution_id: executionIdSchema.optional(),
});

const upstreamDeniedSchema = z.object({
  outcome: z.literal("denied"),
});

const SAFE_DENIAL_ERRORS = new Map([
  [400, "Agent Control rejected the payment request."],
  [401, "Agent Control rejected the agent credential."],
  [403, "Payment was denied by Agent Control policy."],
  [404, "No payment execution policy is configured for this agent."],
  [409, "Payment conflicts with an existing idempotency key or approval state."],
  [422, "Agent Control rejected the payment request."],
]);

const UNRESOLVED_GUIDANCE =
  "Payment outcome is unresolved. Do not retry with a new idempotency_key; reconcile this payment before taking further action.";

const APPROVAL_GUIDANCE =
  "Human owner approval is required before this payment can execute. Share approval_url with the owner and retry with the same idempotency_key and approval_id once approved.";

function validApprovalUrl(value) {
  if (typeof value !== "string") return undefined;
  const url = URL.parse(value);
  if (!url || url.username || url.password || url.hash) return undefined;
  if (url.protocol === "https:") return url.href;
  if (url.protocol === "http:" && isLoopbackHost(url.hostname)) return url.href;
  return undefined;
}

function structuredResult(payload) {
  return {
    structuredContent: payload,
    content: [{ type: "text", text: JSON.stringify(payload) }],
  };
}

function unresolvedResult(idempotencyKey, executionId) {
  return structuredResult({
    outcome: "unresolved",
    idempotency_key: idempotencyKey,
    ...(executionId ? { execution_id: executionId } : {}),
    guidance: UNRESOLVED_GUIDANCE,
  });
}

function deniedResult(text) {
  return { isError: true, content: [{ type: "text", text }] };
}

export function registerPayTool(server, credential, { timeoutMs = DEFAULT_PAY_TIMEOUT_MS } = {}) {
  server.registerTool("pay", {
    description:
      "Execute a structured payment through Agent Control on devnet or localnet. " +
      "Requires an idempotency_key, canonical integer base-unit amount string, canonical Base58 mint and destination, and network. " +
      "Returns a receipt, an approval handoff URL when human approval is required, or an unresolved status if the outcome is uncertain.",
    inputSchema: payInputSchema,
    outputSchema: payOutputSchema,
    annotations: {
      readOnlyHint: false,
      destructiveHint: true,
      idempotentHint: true,
      openWorldHint: true,
    },
    scopeChallenge: requireScopes(PAY_SCOPE),
  }, async (input, { mcpReq }) => {
    const endpoint =
      `${credential.baseUrl}/v1/organizations/${credential.organizationId}/agents/${credential.agentId}/executions`;
    const body = JSON.stringify({
      amount: input.amount,
      mint: input.mint,
      network: input.network,
      destination: input.destination,
      ...(input.approval_id === undefined ? {} : { approval_id: input.approval_id }),
    });
    const unsigned = new Request(endpoint, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Idempotency-Key": input.idempotency_key,
      },
      body,
    });
    const signed = await signAgentRequest(unsigned, credential.privateKey);
    const signal = AbortSignal.any([mcpReq.signal, AbortSignal.timeout(timeoutMs)]);

    let response;
    let data;
    try {
      response = await fetch(signed, { signal, redirect: "error" });
      data = await response.json().catch(() => undefined);
    } catch (error) {
      if (mcpReq.signal.aborted) throw error;
      return unresolvedResult(input.idempotency_key);
    }

    const approvedOrSubmitted = upstreamSubmittedSchema.safeParse(data);
    if ((response.status === 200 || response.status === 201 || response.status === 202) && approvedOrSubmitted.success) {
      const { outcome, execution_id, signature } = approvedOrSubmitted.data;
      return structuredResult({
        outcome,
        execution_id,
        ...(signature === undefined ? {} : { signature }),
      });
    }

    const approval = upstreamApprovalSchema.safeParse(data);
    if ((response.status === 200 || response.status === 202 || response.status === 409) && approval.success) {
      const approvalUrl = validApprovalUrl(approval.data.approval_url ?? approval.data.magic_link_url);
      if (!approvalUrl) {
        return unresolvedResult(input.idempotency_key, approval.data.execution_id);
      }
      return structuredResult({
        outcome: "requires_approval",
        approval_id: approval.data.approval_id,
        approval_url: approvalUrl,
        expires_at: approval.data.expires_at,
        ...(approval.data.execution_id === undefined ? {} : { execution_id: approval.data.execution_id }),
        guidance: APPROVAL_GUIDANCE,
      });
    }

    const unresolved = upstreamUnresolvedSchema.safeParse(data);
    if (unresolved.success) {
      return unresolvedResult(input.idempotency_key, unresolved.data.execution_id);
    }

    if (upstreamDeniedSchema.safeParse(data).success) {
      return deniedResult("Payment was denied by Agent Control policy.");
    }

    const safeDenial = SAFE_DENIAL_ERRORS.get(response.status);
    if (safeDenial) {
      return deniedResult(safeDenial);
    }

    return unresolvedResult(input.idempotency_key);
  });
}
