import { getAgentBudget } from "@tsix/sdk/agent-control";
import { signAgentRequest } from "./agent-auth.js";
import { isSolanaAddress } from "./base58.js";

const ID = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const UNITS = /^(0|[1-9][0-9]{0,19})$/;
const SLOTS = /^[1-9][0-9]{0,19}$/;
const U64_MAX = (1n << 64n) - 1n;

const errors = new Map([
  [401, "Agent Control rejected the agent credential."],
  [404, "No budget is configured for this agent."],
  [503, "Agent Control budget data is unavailable."],
]);

/** Error whose message is safe to show to a model or user. `status` is the Agent Control HTTP status, if any. */
export class AgentBudgetError extends Error {
  name = "AgentBudgetError";

  /**
   * @param {string} message
   * @param {number | undefined} status
   */
  constructor(message, status) {
    super(message);
    this.status = status;
  }
}

const isU64 = (value, pattern) => typeof value === "string" && pattern.test(value) && BigInt(value) <= U64_MAX;

function parseBudget(data, organizationId, agentId) {
  if (!data || typeof data !== "object" || data.organization_id !== organizationId || data.agent_id !== agentId ||
      !isU64(data.as_of_slot, UNITS) || !Array.isArray(data.limits)) return undefined;
  const limits = [];
  for (const entry of data.limits) {
    if (!entry || typeof entry !== "object" || !isSolanaAddress(entry.mint) || !isU64(entry.limit, UNITS) ||
        !isU64(entry.remaining, UNITS) || !isU64(entry.settled, UNITS) || !isU64(entry.unresolved, UNITS) ||
        BigInt(entry.remaining) > BigInt(entry.limit) ||
        !(entry.window_slots === null || isU64(entry.window_slots, SLOTS))) return undefined;
    limits.push({
      mint: entry.mint,
      limit: entry.limit,
      remaining: entry.remaining,
      settled: entry.settled,
      unresolved: entry.unresolved,
      window_slots: entry.window_slots,
    });
  }
  return { organization_id: organizationId, agent_id: agentId, as_of_slot: data.as_of_slot, limits };
}

/**
 * Checks the agent credential used to read budgets. The private key is the agent's Ed25519 request key,
 * which Agent Control registered for this agent. It cannot sign transactions.
 * @param {{ baseUrl: string, organizationId: string, agentId: string, privateKey: CryptoKey }} credential
 */
export function agentCredential(credential) {
  const url = URL.parse(typeof credential?.baseUrl === "string" ? credential.baseUrl : "");
  if (!url || url.username || url.password || url.search || url.hash ||
      (url.protocol !== "https:" && !(url.protocol === "http:" && ["127.0.0.1", "[::1]"].includes(url.hostname)))) {
    throw new TypeError("agent baseUrl must be an HTTPS or loopback HTTP Agent Control endpoint");
  }
  if (!ID.test(credential.organizationId ?? "") || !ID.test(credential.agentId ?? "")) {
    throw new TypeError("organizationId and agentId must be Agent Control IDs");
  }
  const key = credential.privateKey;
  if (!(key instanceof CryptoKey) || key.type !== "private" || key.algorithm.name !== "Ed25519" || !key.usages.includes("sign")) {
    throw new TypeError("privateKey must be an Ed25519 private CryptoKey that can sign");
  }
  return Object.freeze({
    baseUrl: url.href.replace(/\/+$/, ""),
    organizationId: credential.organizationId,
    agentId: credential.agentId,
    privateKey: key,
  });
}

/**
 * Reads the agent's budget per mint with a signed Agent Control request.
 * Amounts and slots are decimal strings. On-chain state stays authoritative.
 * @param {ReturnType<typeof agentCredential>} credential
 * @param {{ signal?: AbortSignal }} [options]
 * @returns {Promise<{ organization_id: string, agent_id: string, as_of_slot: string,
 *   limits: { mint: string, limit: string, remaining: string, settled: string, unresolved: string,
 *     window_slots: string | null }[] }>}
 */
export async function readAgentBudget(credential, { signal } = {}) {
  const { baseUrl, organizationId, agentId, privateKey } = credential;
  const { data, response } = await getAgentBudget({
    baseUrl,
    path: { organization_id: organizationId, agent_id: agentId },
    signal,
    fetch: async (request) => fetch(await signAgentRequest(request, privateKey), { redirect: "error" }),
  }).catch(() => ({}));
  const budget = response?.status === 200 ? parseBudget(data, organizationId, agentId) : undefined;
  if (!budget) throw new AgentBudgetError(errors.get(response?.status) ?? "Agent budget is unavailable.", response?.status);
  return budget;
}
