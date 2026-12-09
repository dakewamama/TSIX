import assert from "node:assert/strict";
import { test } from "node:test";
import { assertProgramRefusal } from "../../../docs/research/rs-01-refusal.mjs";

const program = "swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB";
const token = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

test("a successful simulation or unrelated transaction error is not a Swig refusal", () => {
  const expected = { program, instructionIndex: 0, error: 3011 };
  for (const err of [null, "BlockhashNotFound", { InstructionError: [1, { Custom: 3011 }] }]) {
    assert.throws(() => assertProgramRefusal({ err, logs: [] }, expected), /failure at the Swig instruction/);
  }
});

test("a matching code must originate in Swig", () => {
  const expected = { program, instructionIndex: 0, error: 12 };
  const err = { InstructionError: [0n, { Custom: 12n }] };
  const swigFailure = `Program ${program} failed: custom program error: 0xc`;
  assert.throws(() => assertProgramRefusal({ err, logs: [
    `Program ${token} failed: custom program error: 0xc`,
    swigFailure,
  ] }, expected), { code: "ERR_ASSERTION" });
  assert.throws(() => assertProgramRefusal({ err, logs: [swigFailure] }, {
    ...expected, error: 3011,
  }), /Unexpected custom error code/);
  assertProgramRefusal({ err, logs: [swigFailure] }, expected);
});

test("a recurring-window refusal must be an insufficient-funds error from Swig", () => {
  assertProgramRefusal({
    err: { InstructionError: [0, "InsufficientFunds"] },
    logs: [`Program ${program} failed: insufficient funds for instruction`],
  }, { program, instructionIndex: 0, error: "InsufficientFunds" });
});
