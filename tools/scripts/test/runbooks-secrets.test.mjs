import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const REPO_ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const RUNBOOKS_DIR = join(REPO_ROOT, "docs", "runbooks");
const DEPLOY_README_PATH = join(REPO_ROOT, "deploy", "README.md");

const RUNBOOK_FILES = {
  secretsManagement: join(RUNBOOKS_DIR, "secrets-management.md"),
  pauseDrill: join(RUNBOOKS_DIR, "pause-drill.md"),
  incidentResponse: join(RUNBOOKS_DIR, "incident-response.md"),
};

const SECRET_VALUE_PATTERNS = [
  /whsec_[A-Za-z0-9+/=]{8,}/,
  /postgres(?:ql)?:\/\/[^/\s]+:[^@\s]+@/i,
  /sk_(?:live|test)_[A-Za-z0-9]+/,
  /-----BEGIN [A-Z ]+ PRIVATE KEY-----/,
];

const MAINNET_URL_PATTERNS = [
  /https?:\/\/[^\s]*mainnet[^\s]*/i,
  /api\.mainnet-beta\.solana\.com/i,
  /solana-mainnet/i,
  /mainnet-beta/i,
];

const EM_DASH_PATTERN = /\u2014/;
const EMOJI_PATTERN = /\p{Extended_Pictographic}/u;

function extractRequiredFlySecrets(readmeText) {
  const start = readmeText.indexOf("## Required Fly Secrets");
  assert.notEqual(start, -1, "deploy/README.md must have a '## Required Fly Secrets' section");
  const nextSection = readmeText.indexOf("\n## ", start + 1);
  const section = nextSection === -1 ? readmeText.slice(start) : readmeText.slice(start, nextSection);

  const secrets = new Set();
  let inOptional = false;
  for (const rawLine of section.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (line.startsWith("### ")) {
      inOptional = false;
      continue;
    }
    if (/^Optional non-secret/i.test(line)) {
      inOptional = true;
      continue;
    }
    if (inOptional) continue;
    const match = /^- `((?:PAYMENTS_CORE|AGENT_CONTROL|CHAIN_INDEXER)_[A-Z0-9_]+)`:/.exec(line);
    if (match) {
      secrets.add(match[1]);
    }
  }
  return [...secrets];
}

test("all three operational runbooks exist and are non-empty", () => {
  for (const [name, filePath] of Object.entries(RUNBOOK_FILES)) {
    assert.ok(existsSync(filePath), `Missing runbook (${name}): ${relative(REPO_ROOT, filePath)}`);
    const content = readFileSync(filePath, "utf8").trim();
    assert.ok(content.length > 0, `Runbook must not be empty: ${relative(REPO_ROOT, filePath)}`);
  }
});

test("secrets-management.md references every required secret from deploy/README.md and mcp-server", () => {
  assert.ok(existsSync(DEPLOY_README_PATH), "deploy/README.md must exist");
  const deployReadme = readFileSync(DEPLOY_README_PATH, "utf8");
  const requiredFlySecrets = extractRequiredFlySecrets(deployReadme);
  assert.ok(requiredFlySecrets.length >= 10, `Expected at least 10 required Fly secrets, found ${requiredFlySecrets.length}`);

  const content = readFileSync(RUNBOOK_FILES.secretsManagement, "utf8");

  for (const secret of requiredFlySecrets) {
    assert.ok(
      content.includes(secret),
      `docs/runbooks/secrets-management.md must document required Fly secret ${secret}`,
    );
  }

  for (const service of ["payments-core", "agent-control", "chain-indexer", "mcp-server"]) {
    assert.ok(
      content.includes(service),
      `docs/runbooks/secrets-management.md must cover service ${service}`,
    );
  }

  for (const mcpSecret of ["TSIX_AGENT_REQUEST_KEY_FILE", "TSIX_PAYMENTS_READ_TOKEN"]) {
    assert.ok(
      content.includes(mcpSecret),
      `docs/runbooks/secrets-management.md must document mcp-server secret ${mcpSecret}`,
    );
  }
});

test("secrets-management.md covers Fly provisioning, zero-downtime key rotations, and hygiene rules", () => {
  const content = readFileSync(RUNBOOK_FILES.secretsManagement, "utf8");

  assert.match(content, /fly secrets set/, "must include fly secrets set provisioning");
  assert.match(content, /Turnkey P-256/i, "must cover Turnkey P-256 API key rotation");
  assert.match(content, /Ed25519/i, "must cover Ed25519 agent request key rotation");
  assert.match(content, /Standard Webhooks/i, "must cover Standard Webhooks signing secret rotation");
  assert.match(content, /Merchant API Keys/i, "must cover merchant API key rotation");
  assert.match(content, /PostgreSQL|Postgres/i, "must cover Postgres URL rotation");
  assert.match(content, /Secret-Hygiene Rules/i, "must include secret-hygiene rules");
});

test("pause-drill.md covers devnet halt, Swig role revocation, inspection refusal, and audit verification", () => {
  const content = readFileSync(RUNBOOK_FILES.pauseDrill, "utf8");

  assert.match(content, /EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG/, "must verify devnet genesis hash");
  assert.match(content, /payments-core/, "must cover halting payments-core");
  assert.match(content, /agent-control/, "must cover halting agent-control");
  assert.match(content, /RemoveAuthorityV1/, "must cover revoking agent Swig role on devnet");
  assert.match(content, /\/inspections/, "must verify inspection endpoint refusal");
  assert.match(content, /policy_revoked/, "must check policy_revoked denial code");
  assert.match(content, /mise run audit:verify/, "must verify audit chain before resuming");
});

test("incident-response.md covers severity levels, ambiguous transfer triage, fork reversal, compromise containment, and audit trail", () => {
  const content = readFileSync(RUNBOOK_FILES.incidentResponse, "utf8");

  for (const sev of ["SEV-1", "SEV-2", "SEV-3"]) {
    assert.ok(content.includes(sev), `incident-response.md must define ${sev}`);
  }
  assert.match(content, /never retry/i, "must enforce never retrying ambiguous transfers before reconciliation");
  assert.match(content, /reconcil/i, "must cover reconciliation");
  assert.match(content, /Fork Reversal/i, "must cover fork reversal handling");
  assert.match(content, /Key Compromise Containment/i, "must cover key compromise containment");
  assert.match(content, /mise run audit:verify/, "must include post-incident audit:verify step");
});

test("runbooks contain zero real secrets, zero mainnet URLs, no em-dashes, and no emojis", () => {
  for (const filePath of Object.values(RUNBOOK_FILES)) {
    const rel = relative(REPO_ROOT, filePath);
    const content = readFileSync(filePath, "utf8");

    for (const pattern of SECRET_VALUE_PATTERNS) {
      assert.doesNotMatch(content, pattern, `${rel}: hardcoded secret value detected`);
    }

    for (const pattern of MAINNET_URL_PATTERNS) {
      assert.doesNotMatch(content, pattern, `${rel}: mainnet URL or cluster reference is forbidden`);
    }

    assert.doesNotMatch(content, EM_DASH_PATTERN, `${rel}: em-dash is forbidden`);
    assert.doesNotMatch(content, EMOJI_PATTERN, `${rel}: emoji is forbidden`);
  }
});
