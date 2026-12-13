import { readdirSync, readFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const repoRoot = resolve(here, "../../..");
const rustTestsDir = join(repoRoot, "crates", "spending_engine", "tests");

const VALID_LAYERS = new Set([
  "lean_proven",
  "rust_engine_unit",
  "rust_stateful_fuzz",
  "solana_wrapper_tcb",
]);

function fail(msg) {
  console.error(`check_ledger FAIL: ${msg}`);
  process.exit(1);
}

function readUtf8(relPath) {
  return readFileSync(join(here, relPath), "utf8");
}

function extractDeclaredTheorems(leanSource) {
  const names = new Set();
  const re = /^\s*theorem\s+([A-Za-z_][A-Za-z0-9_']*)\b/gm;
  for (const m of leanSource.matchAll(re)) {
    names.add(m[1]);
  }
  return names;
}

function extractVerdictTheorems(verdictSource) {
  const names = new Set();
  const re = /^\s*#print\s+axioms\s+(?:SpendingAuthority\.)?([A-Za-z_][A-Za-z0-9_']*)\b/gm;
  for (const m of verdictSource.matchAll(re)) {
    names.add(m[1]);
  }
  return names;
}

function extractRustTests(testsDir) {
  const names = new Set();
  for (const entry of readdirSync(testsDir, { withFileTypes: true })) {
    if (!entry.isFile() || !entry.name.endsWith(".rs")) continue;
    const src = readFileSync(join(testsDir, entry.name), "utf8");
    const re = /#\[test\]\s*(?:#\[[^\]]+\]\s*)*fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(/g;
    for (const m of src.matchAll(re)) {
      names.add(m[1]);
    }
  }
  return names;
}


const AC_STATUSES = new Set(["rust_tested_tla_modeled", "rust_tested"]);

function extractAnnotatedTests(src) {
  const names = new Set();
  let armed = false;
  for (const line of src.split(/\r?\n/)) {
    if (/^\s*#\[(?:tokio::)?test\b/.test(line)) {
      armed = true;
      continue;
    }
    const fn = line.match(/^\s*(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)\s*\(/);
    if (fn) {
      if (armed) names.add(fn[1]);
      armed = false;
    } else if (!/^\s*(#\[|\/\/|$)/.test(line)) {
      armed = false;
    }
  }
  return names;
}

function extractTlaDefinitions(src) {
  const names = new Set();
  for (const m of src.matchAll(/^([A-Za-z_][A-Za-z0-9_]*)\s*(?:\([^)]*\))?\s*==/gm)) {
    names.add(m[1]);
  }
  return names;
}

let ledger;
try {
  ledger = JSON.parse(readUtf8("properties.json"));
} catch (err) {
  fail(`could not parse properties.json: ${err.message}`);
}

if (!Array.isArray(ledger.properties)) {
  fail("properties.json must contain a top-level 'properties' array");
}

const expectedIds = new Set(["RT-07"]);
for (let i = 1; i <= 49; i++) {
  expectedIds.add(`REQ-${String(i).padStart(2, "0")}`);
}
for (let i = 1; i <= 5; i++) {
  expectedIds.add(`RS-10-${String(i).padStart(2, "0")}`);
}

const declaredTheorems = new Set([
  ...extractDeclaredTheorems(readUtf8("SpendingAuthority/Proofs.lean")),
  ...extractDeclaredTheorems(readUtf8("SpendingAuthority/Witness.lean")),
  ...extractDeclaredTheorems(readUtf8("SpendingAuthority/RS10SharedExposure.lean")),
]);
const verdictTheorems = extractVerdictTheorems(readUtf8("SpendingAuthority/Verdict.lean"));
const rustTests = extractRustTests(rustTestsDir);

const seenIds = new Set();
const layerCounts = {
  lean_proven: 0,
  rust_engine_unit: 0,
  rust_stateful_fuzz: 0,
  solana_wrapper_tcb: 0,
  tcb_only: 0,
  lean_and_tcb: 0,
};
const referencedTheorems = new Set();
const referencedRustTests = new Set();

for (const entry of ledger.properties) {
  if (!entry || typeof entry !== "object") {
    fail("ledger contains non-object entry");
  }
  const { id, instruction, verification_layers, lean_theorems, rust_target, notes } = entry;
  if (typeof id !== "string" || !expectedIds.has(id)) {
    fail(`unexpected or invalid entry id: ${JSON.stringify(id)}`);
  }
  if (seenIds.has(id)) {
    fail(`duplicate entry id: ${id}`);
  }
  seenIds.add(id);

  if (typeof instruction !== "string" || instruction.trim().length === 0) {
    fail(`${id}: instruction must be a non-empty string`);
  }
  if (!Array.isArray(verification_layers) || verification_layers.length === 0) {
    fail(`${id}: verification_layers must be a non-empty array`);
  }
  const layerSet = new Set();
  for (const layer of verification_layers) {
    if (!VALID_LAYERS.has(layer)) {
      fail(`${id}: unknown verification layer '${layer}'`);
    }
    if (layerSet.has(layer)) {
      fail(`${id}: duplicate verification layer '${layer}'`);
    }
    layerSet.add(layer);
    layerCounts[layer] += 1;
  }

  if (!Array.isArray(lean_theorems)) {
    fail(`${id}: lean_theorems must be an array`);
  }
  if (layerSet.has("lean_proven") && lean_theorems.length === 0) {
    fail(`${id}: marked lean_proven but lean_theorems is empty`);
  }
  if (!layerSet.has("lean_proven") && lean_theorems.length > 0) {
    fail(`${id}: lists lean_theorems but is not marked lean_proven`);
  }
  if (!layerSet.has("lean_proven") && layerSet.has("solana_wrapper_tcb")) {
    layerCounts.tcb_only += 1;
  }
  if (layerSet.has("lean_proven") && layerSet.has("solana_wrapper_tcb")) {
    layerCounts.lean_and_tcb += 1;
  }

  for (const thm of lean_theorems) {
    if (typeof thm !== "string" || thm.trim().length === 0) {
      fail(`${id}: invalid theorem name ${JSON.stringify(thm)}`);
    }
    if (!declaredTheorems.has(thm)) {
      fail(`${id}: theorem '${thm}' not found in Proofs.lean, Witness.lean, or RS10SharedExposure.lean`);
    }
    if (!verdictTheorems.has(thm)) {
      fail(`${id}: theorem '${thm}' is not audited in Verdict.lean`);
    }
    referencedTheorems.add(thm);
  }

  if (typeof rust_target !== "string" || rust_target.trim().length === 0) {
    fail(`${id}: rust_target must be a non-empty string`);
  }
  if (!rustTests.has(rust_target)) {
    fail(`${id}: rust_target '${rust_target}' not found as a #[test] fn in crates/spending_engine/tests/`);
  }
  referencedRustTests.add(rust_target);

  if (typeof notes !== "string" || notes.trim().length === 0) {
    fail(`${id}: notes must be a non-empty string`);
  }
}

for (const id of expectedIds) {
  if (!seenIds.has(id)) {
    fail(`missing required entry id: ${id}`);
  }
}

for (const thm of verdictTheorems) {
  if (!referencedTheorems.has(thm)) {
    fail(`theorem '${thm}' is audited in Verdict.lean but not referenced in properties.json`);
  }
}

const acIds = new Set();
const acStatusCounts = {};
const acTests = new Set();
const acTla = new Set();
const acList = ledger.agent_control_invariants;
if (!Array.isArray(acList) || acList.length === 0) {
  fail("properties.json must contain a non-empty 'agent_control_invariants' array");
}
const testSourceCache = new Map();
const tlaCache = new Map();
for (const entry of acList) {
  if (!entry || typeof entry !== "object") {
    fail("agent_control_invariants contains non-object entry");
  }
  const { id, area, status, statement, rust_tests, tla, lean_theorems, notes } = entry;
  if (typeof id !== "string" || !/^AC-INV-\d{2}$/.test(id)) {
    fail(`invalid agent control invariant id: ${JSON.stringify(id)}`);
  }
  if (acIds.has(id)) {
    fail(`duplicate agent control invariant id: ${id}`);
  }
  acIds.add(id);
  for (const [key, value] of [["area", area], ["statement", statement], ["notes", notes]]) {
    if (typeof value !== "string" || value.trim().length === 0) {
      fail(`${id}: ${key} must be a non-empty string`);
    }
  }
  if (!AC_STATUSES.has(status)) {
    fail(`${id}: unknown status '${status}'`);
  }
  acStatusCounts[status] = (acStatusCounts[status] ?? 0) + 1;
  if (!Array.isArray(lean_theorems) || lean_theorems.length > 0) {
    fail(`${id}: lean_theorems must be an empty array, no Lean proof exists for this invariant`);
  }
  if (!Array.isArray(rust_tests) || rust_tests.length === 0) {
    fail(`${id}: rust_tests must be a non-empty array`);
  }
  for (const ref of rust_tests) {
    const file = ref?.file;
    const name = ref?.name;
    if (typeof file !== "string" || !file.startsWith("services/agent-control/") || file.includes("..")) {
      fail(`${id}: rust test file must be under services/agent-control/: ${JSON.stringify(file)}`);
    }
    if (typeof name !== "string" || name.length === 0) {
      fail(`${id}: invalid rust test name ${JSON.stringify(name)}`);
    }
    if (!testSourceCache.has(file)) {
      let src;
      try {
        src = readFileSync(join(repoRoot, file), "utf8");
      } catch {
        fail(`${id}: rust test file '${file}' not found`);
      }
      testSourceCache.set(file, extractAnnotatedTests(src));
    }
    if (!testSourceCache.get(file).has(name)) {
      fail(`${id}: '${name}' is not a #[test] or #[tokio::test] fn in ${file}`);
    }
    acTests.add(`${file}::${name}`);
  }
  if (!Array.isArray(tla)) {
    fail(`${id}: tla must be an array`);
  }
  if ((status === "rust_tested_tla_modeled") !== (tla.length > 0)) {
    fail(`${id}: status '${status}' does not match tla mapping (${tla.length} entries)`);
  }
  for (const ref of tla) {
    const mod = ref?.module;
    const name = ref?.name;
    if (typeof mod !== "string" || !/^[A-Za-z0-9_]+$/.test(mod) || typeof name !== "string") {
      fail(`${id}: invalid tla reference ${JSON.stringify(ref)}`);
    }
    if (!tlaCache.has(mod)) {
      let src;
      try {
        src = readFileSync(join(repoRoot, "docs", "formal", `${mod}.tla`), "utf8");
      } catch {
        fail(`${id}: docs/formal/${mod}.tla not found`);
      }
      tlaCache.set(mod, extractTlaDefinitions(src));
    }
    if (!tlaCache.get(mod).has(name)) {
      fail(`${id}: '${name}' is not defined in docs/formal/${mod}.tla`);
    }
    acTla.add(`${mod}::${name}`);
  }
}

console.log(`check_ledger PASS: ${seenIds.size}/${expectedIds.size} entries verified`);
console.log(`  lean_proven: ${layerCounts.lean_proven}`);
console.log(`  solana_wrapper_tcb (total): ${layerCounts.solana_wrapper_tcb}`);
console.log(`  solana_wrapper_tcb (only, not lean_proven): ${layerCounts.tcb_only}`);
console.log(`  lean_proven + solana_wrapper_tcb (joint): ${layerCounts.lean_and_tcb}`);
console.log(`  rust_engine_unit: ${layerCounts.rust_engine_unit}`);
console.log(`  rust_stateful_fuzz: ${layerCounts.rust_stateful_fuzz}`);
console.log(`  unique Lean theorems referenced: ${referencedTheorems.size}/${verdictTheorems.size} audited in Verdict.lean`);
console.log(`  unique Rust tests matched: ${referencedRustTests.size}/${expectedIds.size} in crates/spending_engine/tests/`);
console.log(`agent control invariants: ${acIds.size} entries verified`);
for (const [status, count] of Object.entries(acStatusCounts)) {
  console.log(`  ${status}: ${count}`);
}
console.log(`  unique Rust tests matched: ${acTests.size}`);
console.log(`  unique TLA+ definitions matched: ${acTla.size}`);
