import assert from "node:assert/strict";

// Payment Channels v1 custom error codes asserted by rs-03-payment-channels.mjs.
export const PC_ERRORS = Object.freeze({
  InvalidChannelStatus: 0x2,
  VoucherChannelMismatch: 0xe8,
  VoucherExpired: 0xe9,
  VoucherWatermarkNotMonotonic: 0xea,
  VoucherOverDeposit: 0xeb,
  VoucherSignerMismatch: 0xed,
  SealGracePeriodNotElapsed: 0x899,
  PayerAlreadyWithdrawn: 0x8fc,
});

// Flattens a @solana/kit error chain (message, context, logs, cause) into one string.
export function formatError(err) {
  const parts = [];
  let cur = err;
  while (cur) {
    if (cur.message) parts.push(cur.message);
    if (cur.context) {
      parts.push(JSON.stringify(cur.context, (_, v) => (typeof v === "bigint" ? v.toString() : v)));
    }
    if (Array.isArray(cur.logs)) parts.push(cur.logs.join(" | "));
    cur = cur.cause;
  }
  return parts.join(" :: ");
}

// Custom program error codes found in program logs ("custom program error: 0x..")
// or in a transaction error ({"Custom":N}).
export function customErrorCodes(detail) {
  const codes = new Set();
  for (const m of detail.matchAll(/custom program error: 0x([0-9a-fA-F]+)/g)) {
    codes.add(Number.parseInt(m[1], 16));
  }
  for (const m of detail.matchAll(/"Custom":(\d+)/g)) {
    codes.add(Number(m[1]));
  }
  return codes;
}

export function assertPaymentChannelsRefusal(thrown, expectedCode, label = "refusal") {
  assert.ok(thrown, `${label}: expected refusal but transaction succeeded`);
  assert.equal(typeof expectedCode, "number", `${label}: expected code must be a number`);
  const detail = formatError(thrown);
  const codes = customErrorCodes(detail);
  assert.ok(
    codes.has(expectedCode),
    `${label}: expected custom program error 0x${expectedCode.toString(16)} (${expectedCode}), got: ${detail}`,
  );
  return `0x${expectedCode.toString(16)} (${expectedCode})`;
}
