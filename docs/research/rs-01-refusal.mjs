import assert from "node:assert/strict";

export function assertProgramRefusal({ err, logs }, { program, instructionIndex, error }) {
  const [index, actual] = err?.InstructionError ?? [];
  assert.ok(index === instructionIndex || index === BigInt(instructionIndex), "Expected a failure at the Swig instruction");

  let reason;
  if (typeof error === "number") {
    assert.ok(actual?.Custom === error || actual?.Custom === BigInt(error), "Unexpected custom error code");
    reason = `custom program error: 0x${error.toString(16)}`;
  } else {
    assert.equal(actual, error);
    reason = "insufficient funds for instruction";
  }
  const firstFailure = logs?.find((line) => /^Program \S+ failed: /.test(line));
  assert.equal(firstFailure, `Program ${program} failed: ${reason}`);
}
