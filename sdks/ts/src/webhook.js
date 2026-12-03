const TOLERANCE_SECONDS = 300;

function decodeBase64(value) {
  if (!/^[A-Za-z0-9+/]+={0,2}$/.test(value) || value.length % 4 !== 0) return null;
  const decoded = atob(value);
  return btoa(decoded) === value ? Uint8Array.from(decoded, (char) => char.charCodeAt(0)) : null;
}

/**
 * Verify the timestamp and Standard Webhooks v1 HMAC on a raw TSIX delivery.
 * Persist the authenticated webhook ID if the consumer requires deduplication.
 * @param {Uint8Array} body
 * @param {Headers} headers
 * @param {string} secret
 * @returns {Promise<boolean>}
 */
export async function verifyWebhook(body, headers, secret) {
  const material = typeof secret === "string" && secret.startsWith("whsec_")
    ? decodeBase64(secret.slice(6))
    : null;
  if (!material || material.length < 24) throw new TypeError("invalid TSIX webhook signing secret");

  const id = headers.get("webhook-id") ?? "";
  const timestamp = headers.get("webhook-timestamp") ?? "";
  const signatures = headers.get("webhook-signature") ?? "";
  if (!/^[!-~]+$/.test(id) || /[.,]/.test(id) || !/^[1-9]\d*$/.test(timestamp)) return false;
  const seconds = Number(timestamp);
  if (!Number.isSafeInteger(seconds) || Math.abs(Math.floor(Date.now() / 1000) - seconds) > TOLERANCE_SECONDS) {
    return false;
  }

  const prefix = new TextEncoder().encode(`${id}.${timestamp}.`);
  const payload = new Uint8Array(prefix.length + body.byteLength);
  payload.set(prefix);
  payload.set(body, prefix.length);
  const key = await crypto.subtle.importKey("raw", material, { name: "HMAC", hash: "SHA-256" }, false, ["verify"]);
  for (const entry of signatures.split(" ")) {
    if (!entry.startsWith("v1,")) continue;
    const signature = decodeBase64(entry.slice(3));
    if (signature?.length === 32 && await crypto.subtle.verify("HMAC", key, signature, payload)) return true;
  }
  return false;
}
