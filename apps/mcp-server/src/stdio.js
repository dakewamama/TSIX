import { serveStdio } from "@modelcontextprotocol/server/stdio";
import { endpointUrl } from "./config.js";
import { createServer } from "./index.js";

const baseUrl = endpointUrl(process.env.TSIX_PAYMENTS_BASE_URL);
const token = process.env.TSIX_PAYMENTS_READ_TOKEN;

if (!baseUrl) {
  console.error("Set TSIX_PAYMENTS_BASE_URL to an HTTPS or loopback HTTP Payments endpoint.");
  process.exitCode = 1;
} else if (!token || /\s/.test(token)) {
  console.error("Set TSIX_PAYMENTS_READ_TOKEN to a merchant key with intents:read scope.");
  process.exitCode = 1;
} else {
  serveStdio(() => createServer({ baseUrl: baseUrl.href.replace(/\/+$/, ""), token }));
}
