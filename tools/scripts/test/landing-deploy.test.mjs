import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const REPO_ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const LANDING_DEPLOY_DIR = join(REPO_ROOT, "deploy", "landing");

const EXPECTED_FILES = [
  "Dockerfile",
  "Caddyfile",
  "fly.landing.toml",
  "headers.cloudflare",
  "README.md",
];

const EXPECTED_PORT = 8080;
const EXPECTED_CSP =
  "default-src 'none'; style-src 'self'; img-src 'self' data:; font-src 'self'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'";

const SECRET_ENV_KEY_PATTERN =
  /(DATABASE_URL|SECRET|TOKEN|ENCRYPTION_KEY|WEBHOOK_AUTHORIZATION|PASSWORD|API_KEY|PRIVATE_KEY)$/i;

const SECRET_VALUE_PATTERNS = [
  /whsec_[A-Za-z0-9+/=]{8,}/,
  /postgres(?:ql)?:\/\/[^/\s]+:[^@\s]+@/i,
  /sk_(?:live|test)_[A-Za-z0-9]+/,
  /-----BEGIN [A-Z ]+ PRIVATE KEY-----/,
];

function walkFiles(dir) {
  const results = [];
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry);
    const stat = statSync(full);
    if (stat.isDirectory()) {
      results.push(...walkFiles(full));
    } else {
      results.push(full);
    }
  }
  return results;
}

function stripTomlComment(line) {
  let inSingle = false;
  let inDouble = false;
  let escaped = false;
  for (let i = 0; i < line.length; i++) {
    const ch = line[i];
    if (inDouble) {
      if (escaped) {
        escaped = false;
      } else if (ch === "\\") {
        escaped = true;
      } else if (ch === '"') {
        inDouble = false;
      }
      continue;
    }
    if (inSingle) {
      if (ch === "'") inSingle = false;
      continue;
    }
    if (ch === '"') inDouble = true;
    else if (ch === "'") inSingle = true;
    else if (ch === "#") return line.slice(0, i);
  }
  return line;
}

function parseTomlValue(raw) {
  const value = raw.trim();
  if (value.startsWith('"') && value.endsWith('"')) {
    return JSON.parse(value);
  }
  if (value.startsWith("'") && value.endsWith("'")) {
    return value.slice(1, -1);
  }
  if (value === "true") return true;
  if (value === "false") return false;
  if (/^-?\d+$/.test(value)) return Number.parseInt(value, 10);
  if (value.startsWith("[") && value.endsWith("]")) {
    const inner = value.slice(1, -1).trim();
    if (!inner) return [];
    return inner.split(",").map((item) => parseTomlValue(item));
  }
  throw new Error(`Unsupported TOML value: ${value}`);
}

function parseToml(text) {
  const root = {};
  let current = root;

  for (const rawLine of text.split(/\r?\n/)) {
    const line = stripTomlComment(rawLine).trim();
    if (!line) continue;

    if (line.startsWith("[[") && line.endsWith("]]")) {
      const parts = line.slice(2, -2).trim().split(".");
      let target = root;
      for (let i = 0; i < parts.length - 1; i++) {
        const key = parts[i];
        if (!target[key]) target[key] = {};
        target = Array.isArray(target[key]) ? target[key][target[key].length - 1] : target[key];
      }
      const last = parts[parts.length - 1];
      if (!Array.isArray(target[last])) target[last] = [];
      const item = {};
      target[last].push(item);
      current = item;
      continue;
    }

    if (line.startsWith("[") && line.endsWith("]")) {
      const parts = line.slice(1, -1).trim().split(".");
      let target = root;
      for (const key of parts) {
        if (!target[key]) target[key] = {};
        target = Array.isArray(target[key]) ? target[key][target[key].length - 1] : target[key];
      }
      current = target;
      continue;
    }

    const eq = line.indexOf("=");
    if (eq === -1) {
      throw new Error(`Invalid TOML line: ${line}`);
    }
    const key = line.slice(0, eq).trim();
    const val = parseTomlValue(line.slice(eq + 1));
    current[key] = val;
  }

  return root;
}

function parseDockerfile(text) {
  const stages = [];
  let currentStage = null;

  for (const rawLine of text.split(/\r?\n/)) {
    const line = rawLine.trim();
    if (!line || line.startsWith("#")) continue;

    const match = /^([A-Z]+)\s+(.*)$/i.exec(line);
    if (!match) continue;
    const instruction = match[1].toUpperCase();
    const rest = match[2].trim();

    if (instruction === "FROM") {
      currentStage = {
        from: rest,
        users: [],
        exposes: [],
        envs: {},
        entrypoints: [],
        runs: [],
        copies: [],
      };
      stages.push(currentStage);
      continue;
    }

    if (!currentStage) continue;

    if (instruction === "USER") {
      currentStage.users.push(rest);
    } else if (instruction === "EXPOSE") {
      for (const token of rest.split(/\s+/)) {
        const port = Number.parseInt(token.split("/")[0], 10);
        if (!Number.isNaN(port)) currentStage.exposes.push(port);
      }
    } else if (instruction === "ENV") {
      const eq = rest.indexOf("=");
      if (eq !== -1) {
        const k = rest.slice(0, eq).trim();
        let v = rest.slice(eq + 1).trim();
        if ((v.startsWith('"') && v.endsWith('"')) || (v.startsWith("'") && v.endsWith("'"))) {
          v = v.slice(1, -1);
        }
        currentStage.envs[k] = v;
      } else {
        const [k, ...vParts] = rest.split(/\s+/);
        currentStage.envs[k] = vParts.join(" ");
      }
    } else if (instruction === "ENTRYPOINT") {
      currentStage.entrypoints.push(rest);
    } else if (instruction === "RUN") {
      currentStage.runs.push(rest);
    } else if (instruction === "COPY") {
      currentStage.copies.push(rest);
    }
  }

  return stages;
}

function parseCloudflareHeaders(text) {
  const sections = {};
  let currentPath = null;

  for (const rawLine of text.split(/\r?\n/)) {
    if (!rawLine.trim() || rawLine.trim().startsWith("#")) continue;
    if (!/^\s/.test(rawLine)) {
      currentPath = rawLine.trim();
      sections[currentPath] = {};
      continue;
    }
    assert.ok(currentPath, `Header line outside path section: ${rawLine}`);
    const colon = rawLine.indexOf(":");
    assert.ok(colon !== -1, `Invalid Cloudflare header line: ${rawLine}`);
    const key = rawLine.slice(0, colon).trim();
    const val = rawLine.slice(colon + 1).trim();
    sections[currentPath][key] = val;
  }

  return sections;
}

function assertStrictCsp(cspValue, label) {
  assert.equal(cspValue, EXPECTED_CSP, `${label}: CSP must match strict zero-JS policy`);
  assert.doesNotMatch(cspValue, /\bscript-src\b/i, `${label}: CSP must not allow script-src`);
  assert.doesNotMatch(cspValue, /unsafe-inline/i, `${label}: CSP must not allow unsafe-inline`);
  assert.doesNotMatch(cspValue, /unsafe-eval/i, `${label}: CSP must not allow unsafe-eval`);
}

test("deploy/landing/ contains all required static deployment artifacts", () => {
  assert.ok(existsSync(LANDING_DEPLOY_DIR), "deploy/landing/ directory must exist");
  for (const file of EXPECTED_FILES) {
    assert.ok(
      existsSync(join(LANDING_DEPLOY_DIR, file)),
      `Missing required artifact: deploy/landing/${file}`,
    );
  }
});

test("deploy/landing/Dockerfile is a multi-stage Node 22 build serving static dist as non-root on port 8080", () => {
  const dockerfilePath = join(LANDING_DEPLOY_DIR, "Dockerfile");
  const raw = readFileSync(dockerfilePath, "utf8");
  const stages = parseDockerfile(raw);

  assert.ok(stages.length >= 2, "Dockerfile must be multi-stage");

  const builder = stages[0];
  assert.match(builder.from, /^node:22\b/i, `Builder stage must use node:22, got ${builder.from}`);
  assert.ok(
    builder.runs.some((cmd) => cmd.includes("pnpm --filter @tsix/landing build")),
    "Builder stage must run pnpm --filter @tsix/landing build",
  );

  const runtime = stages[stages.length - 1];
  assert.ok(
    runtime.copies.some((c) => c.includes("--from=builder") && c.includes("apps/landing/dist")),
    "Runtime stage must copy apps/landing/dist from builder stage",
  );
  assert.ok(runtime.users.length > 0, "Runtime stage must set a non-root USER");
  const finalUser = runtime.users[runtime.users.length - 1];
  assert.ok(
    !/^(root|0)(:(root|0))?$/i.test(finalUser),
    `Runtime USER must be non-root, got ${finalUser}`,
  );
  assert.ok(runtime.entrypoints.length > 0, "Runtime stage must define ENTRYPOINT");
  assert.ok(
    runtime.exposes.includes(EXPECTED_PORT),
    `Runtime stage must EXPOSE ${EXPECTED_PORT}, got ${runtime.exposes.join(", ")}`,
  );

  for (const stage of stages) {
    for (const key of Object.keys(stage.envs)) {
      assert.doesNotMatch(
        key,
        SECRET_ENV_KEY_PATTERN,
        `Secret env var ${key} must not be baked into Dockerfile ENV`,
      );
    }
  }
});

test("deploy/landing/Caddyfile enforces strict CSP, security headers, immutable /_astro/* cache, and /healthz", () => {
  const caddyPath = join(LANDING_DEPLOY_DIR, "Caddyfile");
  const raw = readFileSync(caddyPath, "utf8");

  assert.match(raw, new RegExp(`^:${EXPECTED_PORT}\\s*\\{`, "m"), `Caddyfile must listen on :${EXPECTED_PORT}`);
  assert.match(raw, /handle\s+\/healthz\s*\{[\s\S]*?respond\s+"[^"]*"\s+200/, "Caddyfile must serve /healthz with 200");

  const cspMatch = /Content-Security-Policy\s+"([^"]+)"/.exec(raw);
  assert.ok(cspMatch, "Caddyfile must set Content-Security-Policy header");
  assertStrictCsp(cspMatch[1], "Caddyfile");

  assert.match(raw, /X-Content-Type-Options\s+"nosniff"/, "Caddyfile must set X-Content-Type-Options: nosniff");
  assert.match(
    raw,
    /Referrer-Policy\s+"strict-origin-when-cross-origin"/,
    "Caddyfile must set Referrer-Policy: strict-origin-when-cross-origin",
  );
  assert.match(
    raw,
    /Strict-Transport-Security\s+"max-age=\d+[^"]*"/,
    "Caddyfile must set Strict-Transport-Security",
  );
  assert.match(
    raw,
    /@astro\s+path\s+\/_astro\/\*/,
    "Caddyfile must define matcher for /_astro/*",
  );
  assert.match(
    raw,
    /header\s+@astro\s+Cache-Control\s+"public,\s*max-age=31536000,\s*immutable"/,
    "Caddyfile must set immutable Cache-Control on /_astro/*",
  );
});

test("deploy/landing/fly.landing.toml aligns port, Dockerfile, HTTPS, /healthz check, and zero secrets", () => {
  const flyPath = join(LANDING_DEPLOY_DIR, "fly.landing.toml");
  const config = parseToml(readFileSync(flyPath, "utf8"));

  assert.equal(typeof config.app, "string", "fly.landing.toml must set app name");
  assert.ok(config.app.length > 0, "fly.landing.toml app name must be non-empty");
  assert.equal(
    config.build?.dockerfile,
    "deploy/landing/Dockerfile",
    "fly.landing.toml must point to deploy/landing/Dockerfile",
  );
  assert.ok(
    existsSync(join(REPO_ROOT, config.build.dockerfile)),
    "Dockerfile referenced by fly.landing.toml must exist",
  );

  assert.equal(
    config.http_service?.internal_port,
    EXPECTED_PORT,
    `fly.landing.toml internal_port must be ${EXPECTED_PORT}`,
  );
  assert.equal(
    config.http_service?.force_https,
    true,
    "fly.landing.toml must enforce HTTPS (force_https = true)",
  );

  const checks = config.http_service?.checks ?? [];
  assert.ok(checks.length > 0, "fly.landing.toml must define [[http_service.checks]]");
  const healthCheck = checks.find((c) => c.path === "/healthz");
  assert.ok(healthCheck, "fly.landing.toml must check /healthz");
  assert.equal(healthCheck.method, "GET", "fly.landing.toml /healthz check must use GET");

  assert.equal(
    Object.keys(config.env ?? {}).length,
    0,
    "fly.landing.toml must require zero runtime env vars or secrets",
  );
});

test("deploy/landing/headers.cloudflare matches strict CSP, security headers, and immutable /_astro/* cache", () => {
  const headersPath = join(LANDING_DEPLOY_DIR, "headers.cloudflare");
  const sections = parseCloudflareHeaders(readFileSync(headersPath, "utf8"));

  const rootHeaders = sections["/*"];
  assert.ok(rootHeaders, "headers.cloudflare must define /* section");
  assertStrictCsp(rootHeaders["Content-Security-Policy"], "headers.cloudflare");
  assert.equal(rootHeaders["X-Content-Type-Options"], "nosniff");
  assert.equal(rootHeaders["Referrer-Policy"], "strict-origin-when-cross-origin");
  assert.match(rootHeaders["Strict-Transport-Security"] ?? "", /^max-age=\d+/);

  const astroHeaders = sections["/_astro/*"];
  assert.ok(astroHeaders, "headers.cloudflare must define /_astro/* section");
  assert.equal(astroHeaders["Cache-Control"], "public, max-age=31536000, immutable");
});

test("deploy/landing/README.md documents human-only deploy, custom domain HTTPS, and contains no em-dashes or emojis", () => {
  const readmePath = join(LANDING_DEPLOY_DIR, "README.md");
  const raw = readFileSync(readmePath, "utf8");

  assert.match(raw, /AGENTS\.md/, "README.md must reference AGENTS.md human-only deploy rule");
  assert.match(raw, /human-only/i, "README.md must state deploys are human-only");
  assert.match(raw, /custom domain/i, "README.md must document custom domain over HTTPS");
  assert.doesNotMatch(raw, /\u2014/, "README.md must not contain em-dashes");
  assert.doesNotMatch(raw, /\p{Extended_Pictographic}/u, "README.md must not contain emojis");
});

test("no hardcoded secrets or mainnet references appear anywhere under deploy/landing/", () => {
  const files = walkFiles(LANDING_DEPLOY_DIR);
  assert.ok(files.length >= EXPECTED_FILES.length);

  for (const filePath of files) {
    const rel = relative(REPO_ROOT, filePath);
    const content = readFileSync(filePath, "utf8");

    for (const pattern of SECRET_VALUE_PATTERNS) {
      assert.doesNotMatch(content, pattern, `${rel}: hardcoded secret value detected`);
    }
    assert.doesNotMatch(content, /mainnet/i, `${rel}: mainnet reference is forbidden`);
  }
});
