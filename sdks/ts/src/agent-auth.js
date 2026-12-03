import { encodeBase58 } from "./base58.js";

/**
 * Sign the method, path, query and exact body of an HTTP request for Agent Control.
 * Send the returned request as-is. Call this function again to sign a retry.
 * @param {Request} request
 * @param {CryptoKey} privateKey
 * @returns {Promise<Request>}
 */
export async function signAgentRequest(request, privateKey) {
  const url = new URL(request.url);
  if (!["https:", "http:"].includes(url.protocol)) throw new TypeError("request must use HTTP(S)");
  const method = request.method;
  if (method !== method.toUpperCase()) throw new TypeError("request method must be uppercase");
  const snapshot = request.clone();
  const body = await snapshot.clone().arrayBuffer();
  const hash = await crypto.subtle.digest("SHA-256", body);
  const bodyHash = Array.from(new Uint8Array(hash), (byte) => byte.toString(16).padStart(2, "0")).join("");
  const timestamp = Math.floor(Date.now() / 1000).toString();
  const nonce = crypto.randomUUID();
  const message = new TextEncoder().encode(
    ["tsix-agent-request-v1", method, url.pathname + url.search, bodyHash, timestamp, nonce].join("\n"),
  );
  const signature = await crypto.subtle.sign("Ed25519", privateKey, message);
  const headers = new Headers(snapshot.headers);
  headers.set("X-TSIX-Timestamp", timestamp);
  headers.set("X-TSIX-Nonce", nonce);
  headers.set("X-TSIX-Signature", encodeBase58(new Uint8Array(signature)));
  return new Request(snapshot, { headers, redirect: "error" });
}
