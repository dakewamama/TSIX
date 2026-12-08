import { serveStdio } from "@modelcontextprotocol/server/stdio";
import { createServer } from "./index.js";

const baseUrl = URL.parse(process.env.TSIX_PAYMENTS_BASE_URL ?? "");
const token = process.env.TSIX_PAYMENTS_READ_TOKEN;
const loopback = new Set(["127.0.0.1", "[::1]"]);

if (!baseUrl || baseUrl.username || baseUrl.password || baseUrl.search || baseUrl.hash ||
    (baseUrl.protocol !== "https:" && !(baseUrl.protocol === "http:" && loopback.has(baseUrl.hostname)))) {
  console.error("Set TSIX_PAYMENTS_BASE_URL to an HTTPS or loopback HTTP Payments endpoint.");
  process.exitCode = 1;
} else if (!token || /\s/.test(token)) {
  console.error("Set TSIX_PAYMENTS_READ_TOKEN to a merchant key with intents:read scope.");
  process.exitCode = 1;
} else {
  serveStdio(() => createServer({ baseUrl: baseUrl.href.replace(/\/+$/, ""), token }));
}
