import { tool } from "ai";
import { z } from "zod";
import { createPaymentIntent, getPaymentIntent } from "@tsix/sdk/payments";
import { AgentBudgetError, agentCredential, readAgentBudget } from "./agent-budget.js";
import { AgentInspectionError, inspectAgentTransaction } from "./agent-inspection.js";
import { isSolanaAddress } from "./base58.js";
import { Money } from "./index.js";

const LOOPBACK = new Set(["127.0.0.1", "[::1]"]);
const NETWORKS = new Set(["solana-devnet", "solana-localnet"]);
const MAX_REMEMBERED_KEYS = 1_000;

const intentId = z.string().min(1).max(128).regex(/^[A-Za-z0-9_-]+$/);
const idempotencyKey = z.string().min(16).max(128).regex(/^[A-Za-z0-9_-]+$/);
const amount = z.string().regex(/^[1-9][0-9]{0,19}$/);
const address = z.string().regex(/^[1-9A-HJ-NP-Za-km-z]{32,44}$/).refine(isSolanaAddress);
const base64 = /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;
const paymentStatus = z.enum([
  "requires_payment", "processing", "requires_action", "succeeded", "expired",
  "canceled", "failed", "refund_pending", "refunded",
]);
const paymentResponse = z.object({
  intent: z.object({
    intent_id: intentId,
    amount: z.string(),
    asset: z.string(),
    network: z.string(),
    destination: z.string(),
    expires_at: z.string(),
    idempotency_key: z.string(),
  }),
  status: paymentStatus,
});

const readErrors = new Map([
  [401, "Payments rejected the configured credential."],
  [403, "The configured credential cannot read this payment."],
  [404, "Payment intent was not found."],
  [501, "This Payments deployment does not provide intent status."],
]);

const UNKNOWN_OUTCOME = "The payment intent outcome is unknown. Retry with the same idempotency_key and terms. Do not use a new key.";
const createErrors = new Map([
  [400, "Payments rejected the payment intent request."],
  [401, "Payments rejected the configured credential."],
  [403, "The configured credential cannot create payment intents."],
  [409, "A request with this idempotency_key is still in progress. Retry later with the same idempotency_key and terms."],
  [413, "Payments rejected the payment intent request."],
  [422, "Payments rejected the terms, or this idempotency_key was already used with different terms."],
  [501, "This Payments deployment does not create payment intents."],
  [503, "Payments authentication is unavailable. Retry later with the same idempotency_key and terms."],
]);

/** Error whose message is safe to return to the model. */
export class TsixToolError extends Error {
  name = "TsixToolError";
}

function checkBaseUrl(value) {
  const url = URL.parse(typeof value === "string" ? value : "");
  if (!url || url.username || url.password || url.search || url.hash ||
      (url.protocol !== "https:" && !(url.protocol === "http:" && LOOPBACK.has(url.hostname)))) {
    throw new TypeError("baseUrl must be an HTTPS or loopback HTTP Payments endpoint");
  }
  return url.href.replace(/\/+$/, "");
}

function checkToken(value, name) {
  if (typeof value !== "string" || value.length === 0 || /\s/.test(value)) {
    throw new TypeError(`${name} must be a non-empty bearer token without whitespace`);
  }
  return value;
}

function checkTimeout(value) {
  if (value === undefined) return 5_000;
  if (!Number.isSafeInteger(value) || value < 100 || value > 60_000) {
    throw new RangeError("timeoutMs must be an integer from 100 to 60000");
  }
  return value;
}

function requestOptions(baseUrl, token, timeoutMs, abortSignal) {
  const timeout = AbortSignal.timeout(timeoutMs);
  return {
    auth: token,
    baseUrl,
    signal: abortSignal ? AbortSignal.any([abortSignal, timeout]) : timeout,
    fetch: (request) => fetch(request, { redirect: "error" }),
  };
}

function parseInput(schema, input) {
  const parsed = schema.safeParse(input);
  if (!parsed.success) throw new TsixToolError("The tool arguments are invalid.");
  return parsed.data;
}

function paymentRequestPolicy(config) {
  if (!config || typeof config !== "object") throw new TypeError("paymentRequests must be an object");
  if (!NETWORKS.has(config.network)) throw new TypeError("paymentRequests.network must be solana-devnet or solana-localnet");
  if (!Array.isArray(config.assets) || config.assets.length === 0) {
    throw new TypeError("paymentRequests.assets must list at least one mint");
  }
  const limits = new Map();
  for (const { mint, maxAmount } of config.assets) {
    const limit = new Money(maxAmount, mint);
    if (limit.amount === 0n || limits.has(mint)) throw new TypeError("paymentRequests.assets must list distinct mints with positive limits");
    limits.set(mint, limit.amount);
  }
  if (!Array.isArray(config.destinations) || config.destinations.length === 0) {
    throw new TypeError("paymentRequests.destinations must list at least one address");
  }
  const destinations = config.destinations;
  if (!destinations.every(isSolanaAddress) || new Set(destinations).size !== destinations.length) {
    throw new TypeError("paymentRequests.destinations must be distinct Solana addresses");
  }
  const expiresInSeconds = config.expiresInSeconds ?? 900;
  if (!Number.isSafeInteger(expiresInSeconds) || expiresInSeconds < 60 || expiresInSeconds > 86_400) {
    throw new RangeError("paymentRequests.expiresInSeconds must be an integer from 60 to 86400");
  }
  return {
    token: checkToken(config.token, "paymentRequests.token"),
    network: config.network,
    limits,
    destinations: [...destinations],
    expiresInSeconds,
  };
}

function getPaymentStatusTool({ baseUrl, token, timeoutMs }) {
  const inputSchema = z.strictObject({ intent_id: intentId });
  return tool({
    description: "Read the current status of a TSIX payment intent by its intent_id.",
    inputSchema,
    execute: async (input, { abortSignal } = {}) => {
      const { intent_id } = parseInput(inputSchema, input);
      const { data, response } = await getPaymentIntent({
        ...requestOptions(baseUrl, token, timeoutMs, abortSignal),
        path: { intent_id },
      }).catch(() => ({}));
      const parsed = paymentResponse.safeParse(data);
      if (response?.status !== 200 || !parsed.success || parsed.data.intent.intent_id !== intent_id) {
        throw new TsixToolError(readErrors.get(response?.status) ?? "Payment status is unavailable.");
      }
      return { intent_id, status: parsed.data.status };
    },
  });
}

function createPaymentIntentTool({ baseUrl, timeoutMs }, policy) {
  const assets = /** @type {[string, ...string[]]} */ ([...policy.limits.keys()]);
  const destinations = /** @type {[string, ...string[]]} */ (policy.destinations);
  const inputSchema = z.strictObject({
    amount: amount.describe("Integer base units of the asset as a decimal string"),
    asset: z.enum(assets).describe("Token mint address"),
    destination: z.enum(destinations).describe("Address that receives the payment"),
    purpose: z.string().min(1).max(500).optional(),
    idempotency_key: idempotencyKey.describe("Unique key for this request. Reuse it unchanged when retrying the same request."),
  }).superRefine((value, context) => {
    const limit = policy.limits.get(value.asset);
    if (limit !== undefined && BigInt(value.amount) > limit) {
      context.addIssue({ code: "custom", path: ["amount"], message: "amount exceeds the configured limit for this asset" });
    }
  });
  const sent = new Map();
  return tool({
    description: `Create a TSIX payment intent on ${policy.network} for an allowed asset and destination. ` +
      "Amounts are integer base units. Retry an unknown outcome with the same idempotency_key and terms.",
    inputSchema,
    execute: async (input, { abortSignal } = {}) => {
      const terms = parseInput(inputSchema, input);
      const { idempotency_key, ...request } = terms;
      const fingerprint = JSON.stringify(request);
      let body = sent.get(idempotency_key)?.fingerprint === fingerprint ? sent.get(idempotency_key).body : undefined;
      if (!body) {
        if (sent.has(idempotency_key)) throw new TsixToolError(createErrors.get(422));
        body = {
          ...request,
          network: policy.network,
          expires_at: new Date(Date.now() + policy.expiresInSeconds * 1000).toISOString().replace(/\.\d{3}Z$/, "Z"),
        };
        if (sent.size >= MAX_REMEMBERED_KEYS) sent.delete(sent.keys().next().value);
        sent.set(idempotency_key, { fingerprint, body });
      }
      const { data, response } = await createPaymentIntent({
        ...requestOptions(baseUrl, policy.token, timeoutMs, abortSignal),
        headers: { "Idempotency-Key": idempotency_key },
        body,
      }).catch(() => ({}));
      const parsed = paymentResponse.safeParse(data);
      if (response?.status === 201 && parsed.success) {
        const { intent, status } = parsed.data;
        if (intent.amount === body.amount && intent.asset === body.asset && intent.network === body.network &&
            intent.destination === body.destination && intent.idempotency_key === idempotency_key) {
          return {
            intent_id: intent.intent_id,
            status,
            amount: intent.amount,
            asset: intent.asset,
            network: intent.network,
            destination: intent.destination,
            expires_at: intent.expires_at,
          };
        }
      }
      throw new TsixToolError(createErrors.get(response?.status) ?? UNKNOWN_OUTCOME);
    },
  });
}

function getBudgetTool(credential, timeoutMs) {
  const inputSchema = z.strictObject({});
  return tool({
    description: "Read this agent's TSIX spending limits per mint. Amounts are integer base units as decimal strings; " +
      "window_slots is the window length in slots, or null for a limit that never resets.",
    inputSchema,
    execute: async (input, { abortSignal } = {}) => {
      parseInput(inputSchema, input);
      const timeout = AbortSignal.timeout(timeoutMs);
      return readAgentBudget(credential, { signal: abortSignal ? AbortSignal.any([abortSignal, timeout]) : timeout })
        .catch((error) => {
          throw new TsixToolError(error instanceof AgentBudgetError ? error.message : "Agent budget is unavailable.");
        });
    },
  });
}

function inspectTransactionTool(credential, timeoutMs) {
  const inputSchema = z.strictObject({
    transaction: z.string().min(4).max(1644).regex(base64).describe("Wire transaction in standard base64"),
    payer: address.describe("Fee payer; for a Swig payment, the agent's Swig role authority"),
    source_token_account: address.describe("Token account the transfer debits"),
    destination_token_account: address.describe("Token account the transfer credits"),
    mint: address.describe("Token mint of the transfer"),
    amount: amount.describe("Integer base units of the mint as a decimal string"),
    decimals: z.number().int().min(0).max(255).describe("Decimals of the mint"),
  });
  return tool({
    description: "Check a Solana wire transaction against the payment it declares and this agent's TSIX policy " +
      "before anyone signs it. Returns verdict allow or deny with reason codes. Read-only: it never signs or sends. " +
      "allow is a pre-check; the on-chain program enforces the policy again.",
    inputSchema,
    execute: async (input, { abortSignal } = {}) => {
      const { transaction, ...intent } = parseInput(inputSchema, input);
      const timeout = AbortSignal.timeout(timeoutMs);
      const signal = abortSignal ? AbortSignal.any([abortSignal, timeout]) : timeout;
      return inspectAgentTransaction(credential, { transaction, intent }, { signal }).catch((error) => {
        throw new TsixToolError(error instanceof AgentInspectionError ? error.message : "Transaction inspection is unavailable.");
      });
    },
  });
}

/**
 * Build Vercel AI SDK tools backed by the TSIX Payments API.
 * `get_payment_status` is always present. `create_payment_intent` is present only when
 * `paymentRequests` is set; the model can choose only the listed assets and destinations,
 * amounts up to each asset's limit, and must supply its own idempotency key. `get_budget` and `inspect_transaction`
 * are present only when `agent` is set; they read that agent's own budget and check a wire transaction against its
 * declared payment and policy with signed Agent Control requests. Neither signs nor sends a transaction.
 * Tool errors carry fixed messages and never include upstream response bodies.
 * @param {{
 *   baseUrl: string,
 *   token: string,
 *   timeoutMs?: number,
 *   agent?: { baseUrl: string, organizationId: string, agentId: string, privateKey: CryptoKey },
 *   paymentRequests?: {
 *     token: string,
 *     network: "solana-devnet" | "solana-localnet",
 *     assets: { mint: string, maxAmount: string }[],
 *     destinations: string[],
 *     expiresInSeconds?: number,
 *   },
 * }} options
 */
export function createTsixTools(options) {
  const connection = {
    baseUrl: checkBaseUrl(options?.baseUrl),
    token: checkToken(options?.token, "token"),
    timeoutMs: checkTimeout(options?.timeoutMs),
  };
  const tools = { get_payment_status: getPaymentStatusTool(connection) };
  if (options.agent !== undefined) {
    const credential = agentCredential(options.agent);
    tools.get_budget = getBudgetTool(credential, connection.timeoutMs);
    tools.inspect_transaction = inspectTransactionTool(credential, connection.timeoutMs);
  }
  if (options.paymentRequests === undefined) return tools;
  return { ...tools, create_payment_intent: createPaymentIntentTool(connection, paymentRequestPolicy(options.paymentRequests)) };
}
