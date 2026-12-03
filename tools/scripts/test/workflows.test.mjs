// Every GitHub Action is pinned to a full commit SHA with its version as a comment,
// so a moved or compromised tag cannot change what runs with repository tokens.
// Dependabot updates the SHA and the comment together.
import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const dir = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..", ".github", "workflows");

test("workflow actions are pinned to commit SHAs", () => {
  const unpinned = [];
  for (const file of readdirSync(dir).filter((f) => /\.ya?ml$/.test(f))) {
    readFileSync(join(dir, file), "utf8").split(/\r?\n/).forEach((line, i) => {
      const m = /^\s*-?\s*uses:\s*(\S+)(.*)$/.exec(line);
      if (!m || m[1].startsWith("./") || m[1].startsWith("docker://")) return;
      if (!/@[0-9a-f]{40}$/.test(m[1]) || !/#\s*v\d/.test(m[2])) unpinned.push(`${file}:${i + 1} ${m[1]}`);
    });
  }
  assert.deepEqual(unpinned, []);
});
