import assert from "node:assert/strict";
import { test } from "node:test";
import { assertProgramRefusal, refusalFromError } from "../../../docs/research/rs-02-refusal.mjs";

const program = "De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44";
const token = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

// The matcher RS-02 used before: any listed substring anywhere in the error text.
const legacyLooseMatch = (detail, needles) => needles.some((needle) => detail.includes(needle));

const failure = (p, code) => `Program ${p} failed: custom program error: 0x${code.toString(16)}`;

test("a successful simulation or unrelated transaction error is not a refusal", () => {
  const expected = { program, instructionIndex: 0, error: 130 };
  for (const err of [null, "BlockhashNotFound", { InstructionError: [1, { Custom: 130 }] }]) {
    assert.throws(() => assertProgramRefusal({ err, logs: [] }, expected), /Expected a failure at instruction 0/);
  }
});

test("a code that only contains the expected digits does not match", () => {
  const expected = { program, instructionIndex: 0, error: 130 };
  const err = { InstructionError: [0, { Custom: 1300 }] };
  const logs = [failure(program, 1300)];
  assert.equal(legacyLooseMatch(`custom program error: 0x514 ${JSON.stringify(err)}`, ["0x82", "130"]), true);
  assert.throws(() => assertProgramRefusal({ err, logs }, expected), /Unexpected custom error code/);
});

test("a matching code must originate in the expected program", () => {
  const expected = { program, instructionIndex: 0, error: 300 };
  const err = { InstructionError: [0n, { Custom: 300n }] };
  const detail = `${failure(token, 300)} | ${failure(program, 300)}`;
  assert.equal(legacyLooseMatch(detail, ["0x12c", "300"]), true);
  assert.throws(() => assertProgramRefusal({ err, logs: [failure(token, 300), failure(program, 300)] }, expected), {
    code: "ERR_ASSERTION",
  });
  assertProgramRefusal({ err, logs: [failure(program, 300)] }, expected);
});

test("a token program failure is accepted only when the token program is expected", () => {
  const err = { InstructionError: [0, { Custom: 4 }] };
  const logs = [failure(token, 4), failure(program, 4)];
  assertProgramRefusal({ err, logs }, { program: token, instructionIndex: 0, error: 4 });
  assert.throws(() => assertProgramRefusal({ err, logs }, { program, instructionIndex: 0, error: 4 }), {
    code: "ERR_ASSERTION",
  });
});

test("a failing instruction index must match", () => {
  const err = { InstructionError: [2, { Custom: 508 }] };
  assert.throws(
    () => assertProgramRefusal({ err, logs: [failure(program, 508)] }, { program, instructionIndex: 0, error: 508 }),
    /Expected a failure at instruction 0/,
  );
});

test("a non-numeric expected error is rejected", () => {
  const err = { InstructionError: [0, "InsufficientFunds"] };
  assert.throws(
    () => assertProgramRefusal({ err, logs: [] }, { program, instructionIndex: 0, error: "InsufficientFunds" }),
    /numeric custom program error code/,
  );
});

test("refusalFromError reads err and logs from a Solana Kit style error chain", () => {
  const logs = [failure(program, 510)];
  const preflight = { message: "preflight", context: { err: { InstructionError: [0, { Custom: 510 }] }, logs } };
  assertProgramRefusal(refusalFromError(preflight), { program, instructionIndex: 0, error: 510 });

  const decoded = { message: "preflight", context: { logs }, cause: { message: "custom", context: { index: 0, code: 510 } } };
  assertProgramRefusal(refusalFromError(decoded), { program, instructionIndex: 0, error: 510 });

  assert.throws(() => assertProgramRefusal(refusalFromError(new Error("fetch failed")), {
    program, instructionIndex: 0, error: 510,
  }), /Expected a failure at instruction 0/);
});
