import assert from "node:assert/strict";
import { test } from "node:test";
import { checkAgaveForSbpfV3, parseAgaveVersion } from "../lib/agave.mjs";

test("agave: reads the version from each binary's --version line", () => {
  assert.deepEqual(parseAgaveVersion("solana-cli 4.5.0-rc.1 (src:a114a93b; feat:5ee01731, client:Agave)"),
    { major: 4, minor: 5, patch: 0, text: "solana-cli 4.5.0-rc.1" });
  assert.deepEqual(parseAgaveVersion("solana-test-validator 3.1.14 (src:3134055b; feat:534737035, client:Agave)\n"),
    { major: 3, minor: 1, patch: 14, text: "solana-test-validator 3.1.14" });
  assert.equal(parseAgaveVersion("bash: solana: command not found"), undefined);
  assert.equal(parseAgaveVersion(""), undefined);
});

test("agave: 4.x passes, 3.x and unreadable output are refused with the PATH fix", () => {
  assert.equal(checkAgaveForSbpfV3("solana", "solana-cli 4.5.0-rc.1 (src:a114a93b)").major, 4);
  assert.throws(() => checkAgaveForSbpfV3("solana-test-validator", "solana-test-validator 3.1.14 (src:3134055b)"),
    (error) => /solana-test-validator 3\.1\.14 cannot deploy or run the SBPF V3 programs/.test(error.message) &&
      /ADR 0051/.test(error.message) && /releases\/4\.5\.0-rc\.1/.test(error.message));
  assert.throws(() => checkAgaveForSbpfV3("solana", "bash: solana: command not found"), /could not read the solana version/);
});
