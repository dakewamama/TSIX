import assert from "node:assert/strict";
import fs from "node:fs";
import path from "node:path";
import { describe, test } from "node:test";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "..", "..", "..");
const SYSTEM_DESIGN_PATH = path.join(REPO_ROOT, "docs", "architecture", "system-design.md");
const ADR_DIR = path.join(REPO_ROOT, "docs", "adr");
const ADR_README_PATH = path.join(ADR_DIR, "README.md");
const ADR_0053_PATH = path.join(ADR_DIR, "0053-consolidated-platform-architecture.md");

function extractSection(markdown, headingPrefix) {
  const start = markdown.indexOf(headingPrefix);
  assert.notEqual(start, -1, `Missing section heading: ${headingPrefix}`);
  const rest = markdown.slice(start + headingPrefix.length);
  const nextHeading = rest.search(/\r?\n##(#)? /);
  return nextHeading === -1 ? markdown.slice(start) : markdown.slice(start, start + headingPrefix.length + nextHeading);
}

describe("RS-12 consolidated platform architecture", () => {
  test("system-design.md has no unresolved candidate gated components", () => {
    const content = fs.readFileSync(SYSTEM_DESIGN_PATH, "utf8");

    assert.doesNotMatch(content, /^Status:\s*Draft/m, "system-design.md status must no longer be Draft");
    assert.match(content, /^Status:\s*Decided/m, "system-design.md status must be Decided");

    assert.doesNotMatch(content, /Phase 2 candidates/i, "system-design.md must not label Phase 2 components as candidates");
    assert.doesNotMatch(content, /Existing candidate/i, "section 0.3 table must not retain 'Existing candidate' column");
    assert.doesNotMatch(
      content,
      /Every Phase 2 custom component below is therefore a \*\*candidate\*\*/i,
      "section 0.3 must not mark Phase 2 custom components as candidates",
    );

    const gateSection = extractSection(content, "### 0.3 Build-versus-buy gate (decided)");
    assert.doesNotMatch(gateSection, /\bcandidate\b/i, "section 0.3 must not contain unresolved candidate wording");

    const onChainSection = extractSection(content, "## 4. On-chain design (decided)");
    assert.doesNotMatch(onChainSection, /\bcandidate\b/i, "section 4 must not contain unresolved candidate wording");

    const requiredDecisions = [
      { name: "Swig agent enforcement", pattern: /Swig[\s\S]*?0015-agent-enforcement-swig-vs-vault\.md/ },
      { name: "Solana Subscriptions recurring", pattern: /Solana Subscriptions[\s\S]*?0016-recurring-subscriptions-vs-custom\.md/ },
      { name: "Payment Channels v1 metered sessions", pattern: /Payment Channels v1[\s\S]*?0047-payment-channels-metered-sessions\.md/ },
      { name: "Pay Kit and x402", pattern: /Pay Kit[\s\S]*?0018-agent-payment-protocols\.md/ },
      { name: "Kora fee payer relayer", pattern: /Kora[\s\S]*?0046-kora-fee-payer-relayer\.md/ },
      { name: "Go routing engine", pattern: /Go routing engine[\s\S]*?0052-payment-routing-engine\.md/ },
      { name: "PostgreSQL double-entry ledger", pattern: /PostgreSQL double-entry ledger[\s\S]*?0014-ledger-postgres-vs-formance\.md/ },
      { name: "tsix_payments settlement", pattern: /tsix_payments[\s\S]*?0040-direct-payment-intent-rail\.md/ },
      { name: "PP-02 escrow deferred", pattern: /PP-02[\s\S]*?Deferred for MVP[\s\S]*?pp-02-escrow-gap\.md/ },
    ];

    for (const item of requiredDecisions) {
      assert.match(gateSection, item.pattern, `section 0.3 missing decided entry for ${item.name}`);
    }
  });

  test("ADR 0053 exists, is Accepted, and is indexed in docs/adr/README.md", () => {
    assert.equal(fs.existsSync(ADR_0053_PATH), true, "docs/adr/0053-consolidated-platform-architecture.md must exist");

    const adr0053 = fs.readFileSync(ADR_0053_PATH, "utf8");
    assert.match(adr0053, /^- Status:\s*Accepted$/m, "ADR 0053 must have Status: Accepted");
    assert.match(adr0053, /RS-12/, "ADR 0053 must reference RS-12");
    assert.match(adr0053, /PP-02/, "ADR 0053 must record the PP-02 backlog pruning decision");
    assert.equal(adr0053.includes("\u2014"), false, "ADR 0053 must not contain em-dashes");

    const readme = fs.readFileSync(ADR_README_PATH, "utf8");
    assert.match(
      readme,
      /\|\s*\[0053\]\(0053-consolidated-platform-architecture\.md\)\s*\|\s*Consolidated platform architecture decision\s*\|\s*Accepted\s*\|[^|]+\|\s*RS-12\s*\|/,
      "docs/adr/README.md must index ADR 0053 as Accepted for RS-12",
    );
  });

  test("every ADR and relative document referenced by ADR 0053 exists on disk", () => {
    const adr0053 = fs.readFileSync(ADR_0053_PATH, "utf8");
    const linkPattern = /\[[^\]]+\]\(([^)#]+)(?:#[^)]*)?\)/g;

    const referencedAdrs = new Set();
    const referencedPaths = new Set();

    for (const match of adr0053.matchAll(linkPattern)) {
      const target = match[1].trim();
      if (/^https?:\/\//.test(target)) {
        continue;
      }
      const resolved = path.resolve(ADR_DIR, target);
      referencedPaths.add(resolved);
      if (/^\d{4}-.+\.md$/.test(path.basename(resolved))) {
        referencedAdrs.add(path.basename(resolved));
      }
      assert.equal(
        fs.existsSync(resolved),
        true,
        `Referenced file in ADR 0053 does not exist on disk: ${target} (${resolved})`,
      );
    }

    assert.ok(referencedPaths.size >= 12, `Expected at least 12 local links in ADR 0053, found ${referencedPaths.size}`);

    const requiredAdrFiles = [
      "0014-ledger-postgres-vs-formance.md",
      "0015-agent-enforcement-swig-vs-vault.md",
      "0016-recurring-subscriptions-vs-custom.md",
      "0018-agent-payment-protocols.md",
      "0025-build-vs-buy-gate.md",
      "0040-direct-payment-intent-rail.md",
      "0046-kora-fee-payer-relayer.md",
      "0047-payment-channels-metered-sessions.md",
      "0052-payment-routing-engine.md",
    ];

    for (const file of requiredAdrFiles) {
      assert.equal(referencedAdrs.has(file), true, `ADR 0053 must reference ${file}`);
    }
  });
});
