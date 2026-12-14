import { spawnSync } from "node:child_process";
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "../../..");

const env = {
  ...process.env,
  PATH: [
    process.env.HOME ? join(process.env.HOME, ".elan", "bin") : "",
    process.env.HOME ? join(process.env.HOME, ".cargo", "bin") : "",
    process.env.PATH ?? "",
  ]
    .filter(Boolean)
    .join(process.platform === "win32" ? ";" : ":"),
};

function fail(msg) {
  console.error(`[verify] FAIL: ${msg}`);
  process.exit(1);
}

function run(cmd, args, cwd, label, extraEnv = null) {
  console.log(`[verify] ${label}: ${cmd} ${args.join(" ")}`);
  const mergedEnv = { ...env };
  if (extraEnv) {
    for (const [key, val] of Object.entries(extraEnv)) {
      if (val === undefined) {
        delete mergedEnv[key];
      } else {
        mergedEnv[key] = val;
      }
    }
  }
  const res = spawnSync(cmd, args, {
    cwd,
    env: mergedEnv,
    encoding: "utf8",
    stdio: ["ignore", "pipe", "pipe"],
  });
  if (res.status !== 0) {
    if (res.stdout) process.stderr.write(res.stdout);
    if (res.stderr) process.stderr.write(res.stderr);
    fail(`${label} exited with code ${res.status}`);
  }
  return `${res.stdout ?? ""}${res.stderr ?? ""}`;
}

function walkFiles(dir, skipNames) {
  const out = [];
  for (const entry of readdirSync(dir, { withFileTypes: true })) {
    if (skipNames.has(entry.name)) continue;
    const full = join(dir, entry.name);
    if (entry.isDirectory()) {
      out.push(...walkFiles(full, skipNames));
    } else if (entry.isFile()) {
      out.push(full);
    }
  }
  return out;
}

// Stage 1: Lean 4 build (library + evaluator binary), zero sorry/admit/axiom scan, and #print axioms gate.
run("lake", ["build"], here, "Lean 4 build");
run("lake", ["build", "spending_authority_eval"], here, "Lean 4 evaluator build");

const evalBinName =
  process.platform === "win32" ? "spending_authority_eval.exe" : "spending_authority_eval";
const leanEvalBin = join(here, ".lake", "build", "bin", evalBinName);
if (!existsSync(leanEvalBin)) {
  fail(`expected Lean evaluator binary at ${leanEvalBin}, not found`);
}
console.log(`[verify] Lean evaluator binary READY (${leanEvalBin})`);

const leanFiles = walkFiles(join(here, "SpendingAuthority"), new Set([".lake"])).concat([
  join(here, "SpendingAuthority.lean"),
]);
for (const file of leanFiles) {
  const src = readFileSync(file, "utf8");
  if (/\bsorry\b|\badmit\b|^\s*axiom\b/m.test(src)) {
    fail(`forbidden sorry, admit, or axiom declaration found in ${file}`);
  }
}
console.log(`[verify] Lean source scan PASS (${leanFiles.length} files, 0 sorry/admit/axiom)`);

const verdictOut = run(
  "lake",
  ["env", "lean", "SpendingAuthority/Verdict.lean"],
  here,
  "Lean axiom verdict gate"
);
const allowedAxioms = new Set(["propext", "Classical.choice", "Quot.sound"]);
const axiomMatches = [...verdictOut.matchAll(/'([^']+)' (depends on axioms: \[([^\]]+)\]|does not depend on any axioms)/g)];
if (axiomMatches.length !== 32) {
  fail(`expected 32 theorems in Verdict.lean output, found ${axiomMatches.length}`);
}
for (const match of axiomMatches) {
  const thm = match[1];
  const rawList = match[3];
  if (rawList) {
    const axioms = rawList
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    for (const ax of axioms) {
      if (!allowedAxioms.has(ax)) {
        fail(`theorem '${thm}' depends on disallowed axiom '${ax}'`);
      }
    }
  }
}
console.log(`[verify] Verdict axiom gate PASS (32/32 theorems, standard kernel axioms only)`);

// Stage 2: Machine traceability ledger check (56/56 spending authority entries + 21 Agent Control invariants).
const ledgerOut = run("node", ["check_ledger.mjs"], here, "Traceability ledger check");
process.stdout.write(ledgerOut);

// Stage 3: Rust formatting, clippy, unit tests, adapter TCB tests, stateful fuzzing, and Lean differential gate.
run("cargo", ["fmt", "-p", "spending_engine", "--", "--check"], repoRoot, "Rust format check");
run(
  "cargo",
  ["clippy", "-p", "spending_engine", "--all-targets", "--", "-D", "warnings"],
  repoRoot,
  "Rust clippy check"
);
const testOut = run(
  "cargo",
  ["test", "-p", "spending_engine", "--", "--nocapture"],
  repoRoot,
  "Rust spending_engine unit, adapter, and fuzz tests (CI mode without Lean env)",
  { SPENDING_AUTHORITY_LEAN_BIN: undefined }
);
for (const line of testOut.split("\n")) {
  if (
    line.includes("test result:") ||
    line.includes("stateful_fuzz PASS:") ||
    line.includes("differential_lean SKIP:") ||
    line.includes("rs10_differential_lean SKIP:")
  ) {
    console.log(`  ${line.trim()}`);
  }
}

const diffOut = run(
  "cargo",
  ["test", "-p", "spending_engine", "--test", "differential_lean", "--", "--nocapture"],
  repoRoot,
  "Rust vs Lean differential equivalence gate",
  { SPENDING_AUTHORITY_LEAN_BIN: leanEvalBin }
);
if (diffOut.includes("differential_lean SKIP:") || !diffOut.includes("differential_lean PASS:")) {
  process.stderr.write(diffOut);
  fail("differential_lean did not execute and pass strictly against Lean evaluator");
}
for (const line of diffOut.split("\n")) {
  if (line.includes("differential_lean PASS:") || line.includes("test result:")) {
    console.log(`  ${line.trim()}`);
  }
}
console.log("[verify] Lean vs Rust differential equivalence PASS (executed strictly, not skipped)");

const rs10DiffOut = run(
  "cargo",
  ["test", "-p", "spending_engine", "--test", "rs10_shared_exposure", "--", "--nocapture"],
  repoRoot,
  "Rust vs Lean RS-10 shared exposure parity gate",
  { SPENDING_AUTHORITY_LEAN_BIN: leanEvalBin }
);
if (
  rs10DiffOut.includes("rs10_differential_lean SKIP:") ||
  !rs10DiffOut.includes("rs10_differential_lean PASS:")
) {
  process.stderr.write(rs10DiffOut);
  fail("rs10_shared_exposure differential test did not execute and pass strictly against Lean evaluator");
}
for (const line of rs10DiffOut.split("\n")) {
  if (line.includes("rs10_differential_lean PASS:") || line.includes("test result:")) {
    console.log(`  ${line.trim()}`);
  }
}
console.log("[verify] RS-10 shared exposure differential parity PASS (executed strictly, not skipped)");

run("cargo", ["test", "-p", "tsix_common"], repoRoot, "Rust baseline tsix_common check");

// Stage 4: Ownership boundary, AGENTS drift, style hygiene, and commit message check.
function resolveMergeBase() {
  for (const ref of ["origin/main", "main"]) {
    const res = spawnSync("git", ["merge-base", ref, "HEAD"], {
      cwd: repoRoot,
      env,
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
    });
    const sha = (res.stdout ?? "").trim();
    if (res.status === 0 && sha.length > 0) {
      return { ref, sha };
    }
  }
  fail("could not resolve git merge-base against origin/main or main");
}

const { ref: baseRef, sha: baseSha } = resolveMergeBase();
console.log(`[verify] Resolved base commit ${baseSha.slice(0, 7)} via merge-base(${baseRef}, HEAD)`);

const programDiff = run(
  "git",
  ["diff", baseSha, "--", "programs/"],
  repoRoot,
  `Check programs/ untouched vs ${baseRef} (${baseSha.slice(0, 7)})`
);
if (programDiff.trim().length > 0) {
  fail(`programs/ was modified relative to ${baseRef} (${baseSha.slice(0, 7)})`);
}
console.log(`[verify] Ownership boundary PASS (programs/ untouched vs ${baseRef})`);

run("node", ["tools/scripts/check-agents-drift.mjs"], repoRoot, "AGENTS drift check");

const badChars = /[\u2014\u2013]|[\u{1F000}-\u{1FAFF}\u{2600}-\u{27BF}\u{2B00}-\u{2BFF}\u{FE0F}]/u;
const badBanner = /^={3,}|={4,}/m;
const checkDirs = [here, join(repoRoot, "crates", "spending_engine")];
let checkedCount = 0;
for (const dir of checkDirs) {
  for (const file of walkFiles(dir, new Set([".lake", "target"]))) {
    const txt = readFileSync(file, "utf8");
    if (badChars.test(txt)) {
      fail(`forbidden em dash, en dash, or emoji in ${file}`);
    }
    if (badBanner.test(txt)) {
      fail(`forbidden decorative equals banner in ${file}`);
    }
    checkedCount += 1;
  }
}
console.log(`[verify] Style hygiene PASS (${checkedCount} files checked, 0 violations)`);

const { checkCommitMessage } = await import(
  join(repoRoot, ".claude", "hooks", "commit-msg-check.mjs")
);
const commitShas = run(
  "git",
  ["rev-list", `${baseSha}..HEAD`],
  repoRoot,
  `List branch commits since ${baseSha.slice(0, 7)}`
)
  .split("\n")
  .map((s) => s.trim())
  .filter(Boolean);
for (const sha of commitShas) {
  const msg = run("git", ["show", "-s", "--format=%B", sha], repoRoot, `Read commit ${sha.slice(0, 7)}`);
  const problems = checkCommitMessage(msg);
  if (problems.length > 0) {
    fail(`commit ${sha.slice(0, 7)} failed commit-msg-check: ${problems.join("; ")}`);
  }
}
console.log(`[verify] Commit message check PASS (${commitShas.length} branch commits verified)`);
console.log("[verify] ALL GATES PASSED");
