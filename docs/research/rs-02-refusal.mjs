import assert from "node:assert/strict";

const asBig = (v) => (typeof v === "bigint" || typeof v === "number" ? BigInt(v) : undefined);

// Pulls the transaction error and program logs out of a thrown Solana Kit error.
// The preflight failure carries the RPC `err` and `logs` in its context, and the
// decoded instruction error (`index`, `code`) in its cause chain.
export function refusalFromError(thrown) {
  let err;
  let logs;
  for (let cur = thrown; cur; cur = cur.cause) {
    const ctx = cur.context ?? {};
    if (!logs && Array.isArray(ctx.logs)) logs = ctx.logs;
    if (!logs && Array.isArray(cur.logs)) logs = cur.logs;
    if (!err && ctx.err !== undefined && ctx.err !== null) err = ctx.err;
    if (!err && ctx.data?.err) err = ctx.data.err;
    if (!err && asBig(ctx.index) !== undefined && asBig(ctx.code) !== undefined) {
      err = { InstructionError: [ctx.index, { Custom: ctx.code }] };
    }
  }
  return { err, logs };
}

export function assertProgramRefusal({ err, logs }, { program, instructionIndex, error }) {
  assert.equal(typeof error, "number", "expected error must be a numeric custom program error code");
  const [index, actual] = err?.InstructionError ?? [];
  assert.ok(
    index === instructionIndex || index === BigInt(instructionIndex),
    `Expected a failure at instruction ${instructionIndex}, got ${JSON.stringify(err, (_, v) => (typeof v === "bigint" ? v.toString() : v))}`,
  );
  assert.ok(actual?.Custom === error || actual?.Custom === BigInt(error), "Unexpected custom error code");

  const firstFailure = logs?.find((line) => /^Program \S+ failed: /.test(line));
  assert.equal(firstFailure, `Program ${program} failed: custom program error: 0x${error.toString(16)}`);
}
