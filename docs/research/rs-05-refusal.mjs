import assert from "node:assert/strict";

// Extracts structured JSON-RPC error metadata from a @solana/kora KoraError or
// a raw JSON-RPC error object. HTTP-level rejections (e.g. 401 with empty body
// that causes response.json() to throw SyntaxError) are tagged via `httpStatus`.
export function refusalFromKoraError(thrown) {
  if (!thrown || typeof thrown !== "object") {
    return { code: undefined, message: String(thrown ?? ""), errorType: undefined };
  }
  const code = typeof thrown.code === "number" ? thrown.code : undefined;
  const errorType =
    typeof thrown.data?.error_type === "string" ? thrown.data.error_type : undefined;
  const message = typeof thrown.message === "string" ? thrown.message : "";
  const httpStatus = typeof thrown.httpStatus === "number" ? thrown.httpStatus : undefined;
  return { code, message, errorType, httpStatus };
}

export function assertKoraRefusal(thrown, expected) {
  const actual = refusalFromKoraError(thrown);
  if (expected.httpStatus !== undefined) {
    assert.equal(
      actual.httpStatus,
      expected.httpStatus,
      `Expected HTTP status ${expected.httpStatus}, got ${JSON.stringify(actual)}`,
    );
    return;
  }
  assert.equal(
    typeof expected.code,
    "number",
    "expected Kora refusal must specify a numeric JSON-RPC error code",
  );
  assert.equal(
    actual.code,
    expected.code,
    `Expected Kora JSON-RPC error code ${expected.code}, got ${JSON.stringify(actual)}`,
  );
  if (expected.errorType !== undefined) {
    assert.equal(
      actual.errorType,
      expected.errorType,
      `Expected Kora error_type ${expected.errorType}, got ${JSON.stringify(actual)}`,
    );
  }
  if (expected.messageIncludes !== undefined) {
    assert.ok(
      actual.message.includes(expected.messageIncludes),
      `Expected Kora error message to include "${expected.messageIncludes}", got "${actual.message}"`,
    );
  }
}

const LOOPBACK_HOSTS = new Set(["127.0.0.1", "localhost", "[::1]"]);

// The harness airdrops to whatever RPC it is pointed at, so it only accepts
// the managed Surfpool fork or a loopback validator.
export function resolveLocalRpcUrl(url) {
  if (url === "surfpool") return url;
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    throw new Error(`Refusing --url ${JSON.stringify(url)}: expected "surfpool" or a loopback http(s) URL`);
  }
  if (!["http:", "https:"].includes(parsed.protocol) || !LOOPBACK_HOSTS.has(parsed.hostname)) {
    throw new Error(
      `Refusing --url ${JSON.stringify(url)}: only "surfpool" or a loopback URL (127.0.0.1, localhost) is allowed`,
    );
  }
  return url;
}