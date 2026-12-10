import assert from "node:assert/strict";
import { test } from "node:test";
import {
  assertPaymentChannelsRefusal,
  customErrorCodes,
  formatError,
  PC_ERRORS,
} from "../../../docs/research/rs-03-refusal.mjs";

const PC_PROGRAM = "CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX";

function simulationError(hex) {
  return Object.assign(new Error("Transaction simulation failed"), {
    context: { __code: -32002 },
    cause: {
      message: `Program ${PC_PROGRAM} failed: custom program error: 0x${hex}`,
      logs: [`Program ${PC_PROGRAM} invoke [1]`, `Program ${PC_PROGRAM} failed: custom program error: 0x${hex}`],
    },
  });
}

test("each expected Payment Channels refusal matches its literal error code", () => {
  const cases = [
    ["ea", PC_ERRORS.VoucherWatermarkNotMonotonic, 234],
    ["eb", PC_ERRORS.VoucherOverDeposit, 235],
    ["ed", PC_ERRORS.VoucherSignerMismatch, 237],
    ["e9", PC_ERRORS.VoucherExpired, 233],
    ["e8", PC_ERRORS.VoucherChannelMismatch, 232],
    ["2", PC_ERRORS.InvalidChannelStatus, 2],
    ["8fc", PC_ERRORS.PayerAlreadyWithdrawn, 2300],
    ["899", PC_ERRORS.SealGracePeriodNotElapsed, 2201],
  ];
  for (const [hex, code, decimal] of cases) {
    assert.equal(code, decimal);
    assert.equal(assertPaymentChannelsRefusal(simulationError(hex), code), `0x${hex} (${decimal})`);
  }
});

test("a refusal with a different custom code does not match", () => {
  assert.throws(
    () => assertPaymentChannelsRefusal(simulationError("eb"), PC_ERRORS.VoucherWatermarkNotMonotonic),
    /expected custom program error 0xea \(234\)/,
  );
  assert.throws(
    () => assertPaymentChannelsRefusal(simulationError("2f"), PC_ERRORS.InvalidChannelStatus),
    /expected custom program error 0x2 \(2\)/,
  );
});

test("decimal digits elsewhere in the error do not count as a match", () => {
  const err = new Error("fetch failed after 234 ms at slot 2300");
  assert.throws(() => assertPaymentChannelsRefusal(err, PC_ERRORS.VoucherWatermarkNotMonotonic), /expected custom/);
  assert.throws(() => assertPaymentChannelsRefusal(err, PC_ERRORS.PayerAlreadyWithdrawn), /expected custom/);
});

test("a transaction that did not throw is not a refusal", () => {
  assert.throws(() => assertPaymentChannelsRefusal(null, PC_ERRORS.VoucherExpired, "replay"), /replay: expected refusal/);
});

test("custom codes are read from InstructionError context as well as logs", () => {
  const err = Object.assign(new Error("Transaction failed"), {
    context: { err: { InstructionError: [1, { Custom: 2201 }] }, slot: 10n },
  });
  assert.match(formatError(err), /"slot":"10"/);
  assert.deepEqual([...customErrorCodes(formatError(err))], [2201]);
  assertPaymentChannelsRefusal(err, PC_ERRORS.SealGracePeriodNotElapsed);
});
