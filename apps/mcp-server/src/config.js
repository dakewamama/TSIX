const loopback = new Set(["127.0.0.1", "[::1]"]);

export function isLoopbackHost(hostname) {
  return loopback.has(hostname);
}

export function endpointUrl(value) {
  const url = URL.parse(value ?? "");
  if (!url || url.username || url.password || url.search || url.hash) return undefined;
  return url.protocol === "https:" || (url.protocol === "http:" && loopback.has(url.hostname)) ? url : undefined;
}

const AGENT_VARIABLES = ["TSIX_AGENT_CONTROL_BASE_URL", "TSIX_AGENT_ORGANIZATION_ID", "TSIX_AGENT_ID", "TSIX_AGENT_REQUEST_KEY"];
const AGENT_ID = /^[a-z0-9][a-z0-9_-]{0,63}$/;

// Returns undefined when no agent variable is set, a problem string when the set is incomplete or invalid.
export async function agentFromEnv(env) {
  if (AGENT_VARIABLES.every((name) => env[name] === undefined)) return undefined;
  const baseUrl = endpointUrl(env.TSIX_AGENT_CONTROL_BASE_URL);
  if (!baseUrl) return "Set TSIX_AGENT_CONTROL_BASE_URL to an HTTPS or loopback HTTP Agent Control endpoint.";
  if (!AGENT_ID.test(env.TSIX_AGENT_ORGANIZATION_ID ?? "") || !AGENT_ID.test(env.TSIX_AGENT_ID ?? "")) {
    return "Set TSIX_AGENT_ORGANIZATION_ID and TSIX_AGENT_ID to the agent's Agent Control IDs.";
  }
  const encoded = env.TSIX_AGENT_REQUEST_KEY ?? "";
  const privateKey = /^[A-Za-z0-9+/]+={0,2}$/.test(encoded)
    ? await crypto.subtle.importKey("pkcs8", Buffer.from(encoded, "base64"), "Ed25519", false, ["sign"]).catch(() => undefined)
    : undefined;
  if (!privateKey) return "Set TSIX_AGENT_REQUEST_KEY to the agent's Ed25519 request key as base64 PKCS#8.";
  return {
    baseUrl: baseUrl.href.replace(/\/+$/, ""),
    organizationId: env.TSIX_AGENT_ORGANIZATION_ID,
    agentId: env.TSIX_AGENT_ID,
    privateKey,
  };
}