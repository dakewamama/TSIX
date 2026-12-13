import { inspectTransaction } from "@tsix/sdk/agent-control";
import { signAgentRequest } from "./agent-auth.js";
import { isSolanaAddress } from "./base58.js";
import { Money } from "./index.js";

const UNITS = /^(0|[1-9][0-9]{0,19})$/;
const CODE = /^[a-z][a-z0-9_]{0,63}$/;
const BASE64 = /^(?:[A-Za-z0-9+/]{4})*(?:[A-Za-z0-9+/]{2}==|[A-Za-z0-9+/]{3}=)?$/;
const MAX_TRANSACTION_LENGTH = 1644;
const INT32_MAX = 2 ** 31 - 1;
const U64_MAX = (1n << 64n) - 1n;
const ADDRESSES = ["payer", "source_token_account", "destination_token_account", "mint"];

const errors = new Map([
  [400, "Agent Control rejected the transaction or the declared payment as malformed."],
  [401, "Agent Control rejected the agent credential."],
  [404, "No policy is configured for this agent."],
  [503, "Agent Control policy data is unavailable."],
]);

/** Error whose message is safe to show to a model or user. `status` is the Agent Control HTTP status, if any. */
export class AgentInspectionError extends Error {
  name = "AgentInspectionError";

  /**
   * @param {string} message
   * @param {number | undefined} status
   */
  constructor(message, status) {
    super(message);
    this.status = status;
  }
}

const isU64 = (value) => typeof value === "string" && UNITS.test(value) && BigInt(value) <= U64_MAX;

function checkRequest({ transaction, intent } = {}) {
  if (typeof transaction !== "string" || transaction.length === 0 || transaction.length > MAX_TRANSACTION_LENGTH ||
      !BASE64.test(transaction)) {
    throw new TypeError(`transaction must be standard base64 of at most ${MAX_TRANSACTION_LENGTH} characters`);
  }
  if (!intent || typeof intent !== "object") throw new TypeError("intent must be the declared payment");
  for (const name of ADDRESSES) {
    if (!isSolanaAddress(intent[name])) throw new TypeError(`intent.${name} must be a Solana address`);
  }
  const amount = new Money(intent.amount, intent.mint).amount.toString();
  if (!Number.isInteger(intent.decimals) || intent.decimals < 0 || intent.decimals > 255) {
    throw new RangeError("intent.decimals must be an integer from 0 to 255");
  }
  return {
    transaction,
    intent: {
      payer: intent.payer,
      source_token_account: intent.source_token_account,
      destination_token_account: intent.destination_token_account,
      mint: intent.mint,
      amount,
      decimals: intent.decimals,
    },
  };
}

function parseReason(entry) {
  if (!entry || typeof entry !== "object" || typeof entry.code !== "string" || !CODE.test(entry.code)) return undefined;
  const { code, instruction, program } = entry;
  if (instruction !== undefined && !(Number.isSafeInteger(instruction) && instruction >= 0 && instruction <= INT32_MAX)) {
    return undefined;
  }
  if (program !== undefined && !isSolanaAddress(program)) return undefined;
  return {
    code,
    ...(instruction === undefined ? {} : { instruction }),
    ...(program === undefined ? {} : { program }),
  };
}

function parseInspection(data, organizationId, agentId) {
  if (!data || typeof data !== "object" || data.organization_id !== organizationId || data.agent_id !== agentId ||
      !isU64(data.as_of_slot) || !["allow", "deny"].includes(data.verdict) || !Array.isArray(data.reasons)) return undefined;
  if ((data.verdict === "allow") !== (data.reasons.length === 0)) return undefined;
  const reasons = [];
  for (const entry of data.reasons) {
    const reason = parseReason(entry);
    if (!reason) return undefined;
    reasons.push(reason);
  }
  return { organization_id: organizationId, agent_id: agentId, verdict: data.verdict, reasons, as_of_slot: data.as_of_slot };
}

/**
 * Asks Agent Control whether a wire transaction matches the declared payment and the agent's policy,
 * with a signed request. Read-only: nothing is signed on chain or sent. `allow` is a pre-check, not proof of
 * on-chain enforcement; the program enforces the policy again. The amount is integer base units of `mint`,
 * as a decimal string or bigint.
 * @param {ReturnType<typeof import("./agent-budget.js").agentCredential>} credential
 * @param {{ transaction: string, intent: { payer: string, source_token_account: string,
 *   destination_token_account: string, mint: string, amount: string | bigint, decimals: number } }} input
 * @param {{ signal?: AbortSignal }} [options]
 * @returns {Promise<{ organization_id: string, agent_id: string, verdict: "allow" | "deny",
 *   reasons: { code: string, instruction?: number, program?: string }[], as_of_slot: string }>}
 */
export async function inspectAgentTransaction(credential, input, { signal } = {}) {
  const body = checkRequest(input);
  const { baseUrl, organizationId, agentId, privateKey } = credential;
  const { data, response } = await inspectTransaction({
    baseUrl,
    path: { organization_id: organizationId, agent_id: agentId },
    body,
    signal,
    fetch: async (request) => fetch(await signAgentRequest(request, privateKey), { redirect: "error" }),
  }).catch(() => ({}));
  const inspection = response?.status === 200 ? parseInspection(data, organizationId, agentId) : undefined;
  if (!inspection) {
    throw new AgentInspectionError(errors.get(response?.status) ?? "Transaction inspection is unavailable.", response?.status);
  }
  return inspection;
}
