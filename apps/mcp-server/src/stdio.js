import { serveStdio } from "@modelcontextprotocol/server/stdio";
import { agentFromEnv, endpointUrl, payEnabledFromEnv } from "./config.js";
import { createServer } from "./index.js";

const env = process.env;
const payments = env.TSIX_PAYMENTS_BASE_URL !== undefined || env.TSIX_PAYMENTS_READ_TOKEN !== undefined;
const baseUrl = endpointUrl(env.TSIX_PAYMENTS_BASE_URL);
const token = env.TSIX_PAYMENTS_READ_TOKEN;
const agent = await agentFromEnv(env);
const enablePay = payEnabledFromEnv(env);

const problem =
  typeof agent === "string" ? agent :
  enablePay && !agent ? "Set the TSIX_AGENT_* variables when TSIX_MCP_ENABLE_PAY=1." :
  !agent && !payments ? "Set the TSIX_PAYMENTS_* variables, the TSIX_AGENT_* variables, or both." :
  payments && !baseUrl ? "Set TSIX_PAYMENTS_BASE_URL to an HTTPS or loopback HTTP Payments endpoint." :
  payments && (!token || /\s/.test(token)) ? "Set TSIX_PAYMENTS_READ_TOKEN to a merchant key with intents:read scope." :
  undefined;

if (problem) {
  console.error(problem);
  process.exitCode = 1;
} else {
  serveStdio(() => createServer({ baseUrl: baseUrl?.href.replace(/\/+$/, ""), token, agent, enablePay }));
}
