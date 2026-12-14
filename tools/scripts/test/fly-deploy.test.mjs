import assert from "node:assert/strict";
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { basename, dirname, join, relative } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const REPO_ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const DEPLOY_DIR = join(REPO_ROOT, "deploy");

const EXPECTED_SERVICES = {
  "payments-core": {
    mainFile: join(REPO_ROOT, "services", "payments-core", "cmd", "payments-core", "main.go"),
    routeFiles: [
      join(REPO_ROOT, "services", "payments-core", "cmd", "payments-core", "public_probes_test.go"),
      join(REPO_ROOT, "services", "payments-core", "internal", "health", "health.go"),
    ],
    portPattern: /addr\s*=\s*":(\d+)"/,
    addrEnv: "PAYMENTS_CORE_ADDR",
    requiredSecrets: [
      "PAYMENTS_CORE_DATABASE_URL",
      "PAYMENTS_CORE_CHAIN_EVENT_SECRET",
      "PAYMENTS_CORE_WEBHOOK_ENCRYPTION_KEY",
    ],
  },
  "agent-control": {
    mainFile: join(REPO_ROOT, "services", "agent-control", "src", "main.rs"),
    routeFiles: [join(REPO_ROOT, "services", "agent-control", "src", "main.rs")],
    portPattern: /AGENT_CONTROL_ADDR.*0\.0\.0\.0:(\d+)/,
    addrEnv: "AGENT_CONTROL_ADDR",
    requiredSecrets: [
      "AGENT_CONTROL_DATABASE_URL",
      "AGENT_CONTROL_REGISTRY_TOKEN",
      "AGENT_CONTROL_CHAIN_EVENT_SECRET",
    ],
  },
  "chain-indexer": {
    mainFile: join(REPO_ROOT, "services", "chain-indexer", "src", "main.rs"),
    routeFiles: [join(REPO_ROOT, "services", "chain-indexer", "src", "main.rs")],
    portPattern: /CHAIN_INDEXER_ADDR.*0\.0\.0\.0:(\d+)/,
    addrEnv: "CHAIN_INDEXER_ADDR",
    requiredSecrets: [
      "CHAIN_INDEXER_DATABASE_URL",
      "CHAIN_INDEXER_WEBHOOK_AUTHORIZATION",
      "CHAIN_INDEXER_PAYMENTS_CORE_SECRET",
      "CHAIN_INDEXER_AGENT_CONTROL_SECRET",
    ],
  },
};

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
    }
  }

  return stages;
}

function serviceNameFromFlyFile(filePath) {
  const name = basename(filePath);
  const match = /^fly\.([a-z0-9-]+)\.toml$/.exec(name);
  assert.ok(match, `Unexpected Fly config filename: ${name}`);
  return match[1];
}

function getServiceDefaultPort(serviceName) {
  const spec = EXPECTED_SERVICES[serviceName];
  assert.ok(spec, `Unknown service: ${serviceName}`);
  const source = readFileSync(spec.mainFile, "utf8");
  const match = spec.portPattern.exec(source);
  assert.ok(match, `Could not extract default port from ${spec.mainFile}`);
  return Number.parseInt(match[1], 10);
}

function getServiceHealthPaths(serviceName) {
  const spec = EXPECTED_SERVICES[serviceName];
  const combined = spec.routeFiles.map((f) => readFileSync(f, "utf8")).join("\n");
  const paths = new Set();
  for (const candidate of ["/healthz", "/readyz"]) {
    if (combined.includes(`"${candidate}"`)) {
      paths.add(candidate);
    }
  }
  return paths;
}

function collectFlyFiles() {
  return walkFiles(join(DEPLOY_DIR, "fly")).filter((f) => /^fly(\.[a-z0-9-]+)?\.toml$/.test(basename(f)));
}

function collectDockerfiles() {
  return walkFiles(join(DEPLOY_DIR, "docker")).filter((f) => /Dockerfile$/i.test(basename(f)));
}

const SECRET_ENV_KEY_PATTERN =
  /(DATABASE_URL|SECRET|TOKEN|ENCRYPTION_KEY|WEBHOOK_AUTHORIZATION|PASSWORD|API_KEY|PRIVATE_KEY)$/i;

const SECRET_VALUE_PATTERNS = [
  /whsec_[A-Za-z0-9+/=]{8,}/,
  /postgres(?:ql)?:\/\/[^/\s]+:[^@\s]+@/i,
  /sk_(?:live|test)_[A-Za-z0-9]+/,
  /-----BEGIN [A-Z ]+ PRIVATE KEY-----/,
];

const MAINNET_PATTERNS = [
  /mainnet/i,
  /api\.mainnet-beta\.solana\.com/i,
  /solana-mainnet/i,
];

test("deploy/ contains Fly configs and Dockerfiles for all three services", () => {
  const flyFiles = collectFlyFiles();
  const dockerfiles = collectDockerfiles();

  const flyServices = new Set(flyFiles.map(serviceNameFromFlyFile));
  for (const service of Object.keys(EXPECTED_SERVICES)) {
    assert.ok(flyServices.has(service), `Missing fly.${service}.toml under deploy/`);
  }
  assert.ok(
    dockerfiles.length >= Object.keys(EXPECTED_SERVICES).length,
    `Expected at least ${Object.keys(EXPECTED_SERVICES).length} Dockerfiles under deploy/`,
  );
});

test("every fly.toml has valid ports, matching healthcheck paths, and devnet-only defaults", () => {
  const flyFiles = collectFlyFiles();
  assert.ok(flyFiles.length > 0, "No fly.toml files found under deploy/");

  for (const filePath of flyFiles) {
    const rel = relative(REPO_ROOT, filePath);
    const service = serviceNameFromFlyFile(filePath);
    const raw = readFileSync(filePath, "utf8");
    const config = parseToml(raw);

    assert.equal(typeof config.app, "string", `${rel}: missing app name`);
    assert.ok(config.app.length > 0, `${rel}: empty app name`);

    assert.ok(config.build?.dockerfile, `${rel}: missing [build].dockerfile`);
    const dockerfilePath = join(REPO_ROOT, config.build.dockerfile);
    assert.ok(
      existsSync(dockerfilePath),
      `${rel}: [build].dockerfile does not exist: ${config.build.dockerfile}`,
    );

    const expectedPort = getServiceDefaultPort(service);
    const internalPort = config.http_service?.internal_port;
    assert.equal(typeof internalPort, "number", `${rel}: missing http_service.internal_port`);
    assert.ok(
      Number.isInteger(internalPort) && internalPort >= 1 && internalPort <= 65535,
      `${rel}: invalid port ${internalPort}`,
    );
    assert.equal(
      internalPort,
      expectedPort,
      `${rel}: internal_port ${internalPort} does not match ${service} default port ${expectedPort}`,
    );
    assert.equal(config.http_service?.force_https, true, `${rel}: force_https must be true`);

    const addrKey = EXPECTED_SERVICES[service].addrEnv;
    const configuredAddr = config.env?.[addrKey];
    assert.ok(
      typeof configuredAddr === "string" && configuredAddr.endsWith(`:${expectedPort}`),
      `${rel}: [env].${addrKey} (${configuredAddr}) must bind port ${expectedPort}`,
    );

    const validHealthPaths = getServiceHealthPaths(service);
    const httpChecks = config.http_service?.checks ?? [];
    assert.ok(httpChecks.length > 0, `${rel}: must define at least one [[http_service.checks]]`);
    for (const check of httpChecks) {
      assert.ok(
        validHealthPaths.has(check.path),
        `${rel}: http_service check path ${check.path} not found in ${service} routes (${[...validHealthPaths].join(", ")})`,
      );
      assert.equal(check.method, "GET", `${rel}: health check method must be GET`);
    }

    if (config.checks) {
      for (const [name, check] of Object.entries(config.checks)) {
        assert.ok(
          validHealthPaths.has(check.path),
          `${rel}: checks.${name} path ${check.path} not found in ${service} routes`,
        );
        assert.equal(check.port, expectedPort, `${rel}: checks.${name} port must be ${expectedPort}`);
      }
    }

    if (service === "payments-core") {
      assert.equal(
        config.deploy?.release_command,
        "/payments-core migrate up",
        `${rel}: payments-core must run migrations via release_command`,
      );
      assert.equal(
        config.env?.PAYMENTS_CORE_KEY_MODE,
        "test",
        `${rel}: payments-core must default to test mode (not live)`,
      );
      assert.equal(
        config.env?.PAYMENTS_CORE_MIGRATION_MODE,
        "external",
        `${rel}: payments-core must use external migration mode with release_command`,
      );
    }

    if (service === "chain-indexer") {
      assert.equal(
        config.env?.CHAIN_INDEXER_NETWORK,
        "solana-devnet",
        `${rel}: chain-indexer must default to solana-devnet`,
      );
    }

    if (service === "agent-control") {
      assert.equal(
        config.env?.AGENT_CONTROL_SOLANA_RPC_URL,
        "https://api.devnet.solana.com",
        `${rel}: agent-control must default to Solana devnet RPC`,
      );
      assert.equal(
        config.env?.AGENT_CONTROL_SOLANA_LOCALNET,
        "false",
        `${rel}: agent-control must disable localnet on Fly`,
      );
    }
  }
});

test("every Dockerfile under deploy/ is multi-stage, uses a non-root USER, and exposes the right port", () => {
  const dockerfiles = collectDockerfiles();
  assert.ok(dockerfiles.length > 0, "No Dockerfiles found under deploy/");

  const flyByDockerfile = new Map();
  for (const flyPath of collectFlyFiles()) {
    const config = parseToml(readFileSync(flyPath, "utf8"));
    flyByDockerfile.set(join(REPO_ROOT, config.build.dockerfile), {
      service: serviceNameFromFlyFile(flyPath),
      port: config.http_service.internal_port,
    });
  }

  for (const filePath of dockerfiles) {
    const rel = relative(REPO_ROOT, filePath);
    const stages = parseDockerfile(readFileSync(filePath, "utf8"));
    assert.ok(stages.length >= 2, `${rel}: must be a multi-stage Dockerfile`);

    const finalStage = stages[stages.length - 1];
    assert.ok(finalStage.users.length > 0, `${rel}: final stage must set a non-root USER`);
    const finalUser = finalStage.users[finalStage.users.length - 1];
    assert.ok(
      !/^(root|0)(:(root|0))?$/i.test(finalUser),
      `${rel}: final USER must be non-root, got ${finalUser}`,
    );

    assert.ok(finalStage.entrypoints.length > 0, `${rel}: final stage must define ENTRYPOINT`);

    const linked = flyByDockerfile.get(filePath);
    if (linked) {
      assert.ok(
        finalStage.exposes.includes(linked.port),
        `${rel}: EXPOSE (${finalStage.exposes.join(",")}) must include port ${linked.port}`,
      );
    }
  }
});

test("no mainnet URLs or hardcoded secrets appear in deploy/ Fly configs or Dockerfiles", () => {
  const files = [...collectFlyFiles(), ...collectDockerfiles()];
  assert.ok(files.length > 0);

  for (const filePath of files) {
    const rel = relative(REPO_ROOT, filePath);
    const content = readFileSync(filePath, "utf8");

    for (const pattern of MAINNET_PATTERNS) {
      assert.doesNotMatch(content, pattern, `${rel}: mainnet reference is forbidden`);
    }

    for (const pattern of SECRET_VALUE_PATTERNS) {
      assert.doesNotMatch(content, pattern, `${rel}: hardcoded secret value detected`);
    }

    if (filePath.endsWith(".toml")) {
      const config = parseToml(content);
      for (const key of Object.keys(config.env ?? {})) {
        assert.doesNotMatch(
          key,
          SECRET_ENV_KEY_PATTERN,
          `${rel}: secret env var ${key} must be set via fly secrets, not [env]`,
        );
      }
    } else {
      for (const stage of parseDockerfile(content)) {
        for (const key of Object.keys(stage.envs)) {
          assert.doesNotMatch(
            key,
            SECRET_ENV_KEY_PATTERN,
            `${rel}: secret env var ${key} must not be baked into Dockerfile ENV`,
          );
        }
      }
    }
  }
});

test("deploy/README.md documents all required Fly secrets for every service", () => {
  const readmePath = join(DEPLOY_DIR, "README.md");
  assert.ok(existsSync(readmePath), "deploy/README.md must exist");
  const readme = readFileSync(readmePath, "utf8");

  for (const [service, spec] of Object.entries(EXPECTED_SERVICES)) {
    for (const secret of spec.requiredSecrets) {
      assert.ok(
        readme.includes(secret),
        `deploy/README.md must document required secret ${secret} for ${service}`,
      );
    }
  }
});
