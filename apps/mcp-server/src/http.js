import { serve } from "@hono/node-server";
import { agentFromEnv, endpointUrl, payEnabledFromEnv } from "./config.js";
import { createHttpApp } from "./http-app.js";

const env = process.env;
const resourceUrl = endpointUrl(env.TSIX_MCP_RESOURCE_URL);
const issuer = env.TSIX_MCP_OAUTH_ISSUER;
const jwksUrl = endpointUrl(env.TSIX_MCP_OAUTH_JWKS_URL);
const baseUrl = endpointUrl(env.TSIX_PAYMENTS_BASE_URL);
const token = env.TSIX_PAYMENTS_READ_TOKEN;
const merchantKeyReads = env.TSIX_MCP_HTTP_MERCHANT_KEY_READS === "enabled";
const enablePay = payEnabledFromEnv(env);
const host = env.TSIX_MCP_HOST ?? "127.0.0.1";
const port = Number(env.TSIX_MCP_PORT ?? 8787);
const agent = await agentFromEnv(env);

const problem =
  !resourceUrl ? "Set TSIX_MCP_RESOURCE_URL to the public HTTPS or loopback HTTP URL of the MCP endpoint." :
  !endpointUrl(issuer) ? "Set TSIX_MCP_OAUTH_ISSUER to the HTTPS issuer of the authorization server." :
  !jwksUrl ? "Set TSIX_MCP_OAUTH_JWKS_URL to the HTTPS JWKS URL of the authorization server." :
  merchantKeyReads && !baseUrl ? "Set TSIX_PAYMENTS_BASE_URL to an HTTPS or loopback HTTP Payments endpoint." :
  merchantKeyReads && (!token || /\s/.test(token)) ? "Set TSIX_PAYMENTS_READ_TOKEN to a merchant key with intents:read scope." :
  typeof agent === "string" ? agent :
  enablePay && !agent ? "Set the TSIX_AGENT_* variables when TSIX_MCP_ENABLE_PAY=1." :
  !Number.isInteger(port) || port < 0 || port > 65_535 ? "Set TSIX_MCP_PORT to a TCP port." :
  undefined;

if (problem) {
  console.error(problem);
  process.exitCode = 1;
} else {
  const { app } = createHttpApp({
    resourceUrl, issuer, jwksUrl, token, host, merchantKeyReads, enablePay, agent,
    baseUrl: baseUrl?.href.replace(/\/+$/, ""),
  });
  serve({ fetch: app.fetch, hostname: host, port }, ({ address, port }) => {
    console.error(`TSIX MCP listening on ${address}:${port}, resource ${resourceUrl.href}`);
  });
}
