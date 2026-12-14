import assert from "node:assert/strict";
import { test } from "node:test";
import { assertKoraRefusal, refusalFromKoraError, resolveLocalRpcUrl } from "../../../docs/research/rs-05-refusal.mjs";

test("a generic network error does not match a Kora JSON-RPC refusal", () => {
  const err = new Error("fetch failed");
  assert.throws(
    () =>
      assertKoraRefusal(err, {
        code: -32000,
        errorType: "InvalidTransaction",
        messageIncludes: "not in the allowed list",
      }),
    /Expected Kora JSON-RPC error code -32000/,
  );
});

test("assertKoraRefusal requires exact JSON-RPC error code and error_type", () => {
  const koraErr = Object.assign(
    new Error("Kora Error -32000: Invalid transaction: Program MemoSq4 is not in the allowed list"),
    {
      code: -32000,
      data: { error_type: "InvalidTransaction" },
    },
  );
  assertKoraRefusal(koraErr, {
    code: -32000,
    errorType: "InvalidTransaction",
    messageIncludes: "not in the allowed list",
  });
  assert.throws(
    () =>
      assertKoraRefusal(koraErr, {
        code: -32001,
        errorType: "ValidationError",
      }),
    /Expected Kora JSON-RPC error code -32001/,
  );
  assert.throws(
    () =>
      assertKoraRefusal(koraErr, {
        code: -32000,
        errorType: "InsufficientFunds",
      }),
    /Expected Kora error_type InsufficientFunds/,
  );
  assert.throws(
    () =>
      assertKoraRefusal(koraErr, {
        code: -32000,
        errorType: "InvalidTransaction",
        messageIncludes: "Insufficient token payment",
      }),
    /Expected Kora error message to include/,
  );
});

test("refusalFromKoraError captures HTTP status rejections separately from JSON-RPC errors", () => {
  const httpErr = { httpStatus: 401, message: "Unauthorized" };
  assert.deepEqual(refusalFromKoraError(httpErr), {
    code: undefined,
    message: "Unauthorized",
    errorType: undefined,
    httpStatus: 401,
  });
  assertKoraRefusal(httpErr, { httpStatus: 401 });
  assert.throws(() => assertKoraRefusal(httpErr, { httpStatus: 403 }), /Expected HTTP status 403/);
});

test("resolveLocalRpcUrl accepts surfpool and loopback URLs only", () => {
  assert.equal(resolveLocalRpcUrl("surfpool"), "surfpool");
  assert.equal(resolveLocalRpcUrl("http://127.0.0.1:8899"), "http://127.0.0.1:8899");
  assert.equal(resolveLocalRpcUrl("http://localhost:8899"), "http://localhost:8899");
  for (const url of [
    "https://api.devnet.solana.com",
    "https://api.mainnet-beta.solana.com",
    "http://127.0.0.1.example.com:8899",
    "http://10.0.0.5:8899",
    "ws://127.0.0.1:8900",
    "not a url",
  ]) {
    assert.throws(() => resolveLocalRpcUrl(url), /Refusing --url/, url);
  }
});
