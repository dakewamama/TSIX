import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const REPO_ROOT = join(dirname(fileURLToPath(import.meta.url)), "..", "..", "..");
const WORKFLOW_PATH = join(REPO_ROOT, ".github", "workflows", "release-sdks-mcp.yml");
const RP_CONFIG_PATH = join(REPO_ROOT, "release-please-config.json");
const RP_MANIFEST_PATH = join(REPO_ROOT, ".release-please-manifest.json");

const PUBLISHED_PACKAGES = [
  {
    path: "sdks/ts",
    job: "publish-sdk-ts",
    component: "sdk-ts",
    packageName: "@tsix/sdk",
    releaseType: "node",
    manifestFile: "package.json",
  },
  {
    path: "apps/mcp-server",
    job: "publish-mcp-server",
    component: "mcp-server",
    packageName: "@tsix/mcp-server",
    releaseType: "node",
    manifestFile: "package.json",
  },
  {
    path: "sdks/python",
    job: "publish-sdk-python",
    component: "sdk-python",
    packageName: "tsix",
    releaseType: "python",
    manifestFile: "pyproject.toml",
  },
];

function extractTopLevelBlock(yaml, key) {
  const lines = yaml.split(/\r?\n/);
  const start = lines.findIndex((line) => line === `${key}:`);
  assert.notEqual(start, -1, `Missing top-level YAML key: ${key}`);
  const block = [];
  for (let i = start + 1; i < lines.length; i++) {
    const line = lines[i];
    if (/^[A-Za-z0-9_-]+:/.test(line)) break;
    block.push(line);
  }
  return block.join("\n");
}

function extractJobBlock(yaml, jobName) {
  const jobsBlock = extractTopLevelBlock(yaml, "jobs");
  const lines = jobsBlock.split(/\r?\n/);
  const start = lines.findIndex((line) => line === `  ${jobName}:`);
  assert.notEqual(start, -1, `Missing job in workflow: ${jobName}`);
  const block = [];
  for (let i = start + 1; i < lines.length; i++) {
    const line = lines[i];
    if (/^  [A-Za-z0-9_-]+:$/.test(line)) break;
    block.push(line);
  }
  return block.join("\n");
}

function parsePermissionMap(block, indent) {
  const lines = block.split(/\r?\n/);
  const header = `${" ".repeat(indent)}permissions:`;
  const start = lines.findIndex((line) => line === header);
  assert.notEqual(start, -1, `Missing permissions block at indent ${indent}`);
  const perms = {};
  const entryRe = new RegExp(`^ {${indent + 2}}([a-z-]+):\\s*(\\S+)\\s*$`);
  for (let i = start + 1; i < lines.length; i++) {
    const line = lines[i];
    if (!line.trim() || line.trim().startsWith("#")) continue;
    const match = entryRe.exec(line);
    if (!match) break;
    perms[match[1]] = match[2];
  }
  return perms;
}

function readPackageName(pkgPath, manifestFile) {
  const fullPath = join(REPO_ROOT, pkgPath, manifestFile);
  assert.ok(existsSync(fullPath), `Expected package manifest on disk: ${pkgPath}/${manifestFile}`);
  const raw = readFileSync(fullPath, "utf8");
  if (manifestFile === "package.json") {
    return JSON.parse(raw).name;
  }
  const match = /^\s*name\s*=\s*"([^"]+)"/m.exec(raw);
  assert.ok(match, `Could not read project name from ${pkgPath}/${manifestFile}`);
  return match[1];
}

test("release-please-config.json tracks all packages on disk and configures prerelease for SDKs and MCP", () => {
  const config = JSON.parse(readFileSync(RP_CONFIG_PATH, "utf8"));
  const manifest = JSON.parse(readFileSync(RP_MANIFEST_PATH, "utf8"));

  assert.equal(config["include-component-in-tag"], true);
  assert.ok(config.packages && typeof config.packages === "object");

  for (const pkgPath of Object.keys(config.packages)) {
    assert.ok(
      existsSync(join(REPO_ROOT, pkgPath)),
      `release-please-config.json package path does not exist: ${pkgPath}`,
    );
    assert.ok(
      Object.hasOwn(manifest, pkgPath),
      `.release-please-manifest.json is missing entry for ${pkgPath}`,
    );
  }

  for (const spec of PUBLISHED_PACKAGES) {
    const entry = config.packages[spec.path];
    assert.ok(entry, `release-please-config.json missing ${spec.path}`);
    assert.equal(entry["release-type"], spec.releaseType);
    assert.equal(entry.component, spec.component);
    assert.equal(entry["package-name"], spec.packageName);
    assert.equal(entry.prerelease, true, `${spec.path} must enable prerelease`);
    assert.equal(entry.versioning, "prerelease", `${spec.path} must use prerelease versioning`);
    assert.ok(
      typeof entry["prerelease-type"] === "string" && entry["prerelease-type"].length > 0,
      `${spec.path} must specify prerelease-type`,
    );

    const diskName = readPackageName(spec.path, spec.manifestFile);
    assert.equal(
      diskName,
      spec.packageName,
      `${spec.path} package-name (${spec.packageName}) must match ${spec.manifestFile} (${diskName})`,
    );
  }
});

test("release-sdks-mcp workflow triggers on GitHub releases and workflow_dispatch with dry_run", () => {
  assert.ok(existsSync(WORKFLOW_PATH), "Missing .github/workflows/release-sdks-mcp.yml");
  const yaml = readFileSync(WORKFLOW_PATH, "utf8");
  const onBlock = extractTopLevelBlock(yaml, "on");

  assert.match(onBlock, /^\s+release:\s*$/m);
  assert.match(onBlock, /types:\s*\[published,\s*prereleased\]/);
  assert.match(onBlock, /^\s+workflow_dispatch:\s*$/m);
  assert.match(onBlock, /^\s+dry_run:\s*$/m);
  assert.match(onBlock, /default:\s*true/);
  assert.match(onBlock, /type:\s*boolean/);
});

test("release-sdks-mcp workflow enforces pinned action SHAs and least-privilege permissions", () => {
  const yaml = readFileSync(WORKFLOW_PATH, "utf8");

  const unpinned = [];
  yaml.split(/\r?\n/).forEach((line, idx) => {
    const match = /^\s*-?\s*uses:\s*(\S+)(.*)$/.exec(line);
    if (!match || match[1].startsWith("./") || match[1].startsWith("docker://")) return;
    if (!/@[0-9a-f]{40}$/.test(match[1]) || !/#\s*v\d/.test(match[2])) {
      unpinned.push(`line ${idx + 1}: ${match[1]}`);
    }
  });
  assert.deepEqual(unpinned, [], `Unpinned GitHub Actions found: ${unpinned.join(", ")}`);

  const topPerms = parsePermissionMap(yaml, 0);
  assert.deepEqual(topPerms, { contents: "read" });

  for (const spec of PUBLISHED_PACKAGES) {
    const jobBlock = extractJobBlock(yaml, spec.job);
    const jobPerms = parsePermissionMap(jobBlock, 4);
    assert.deepEqual(
      jobPerms,
      { contents: "read", "id-token": "write" },
      `${spec.job} must request only contents: read and id-token: write`,
    );
  }

  for (const forbidden of [
    /contents:\s*write/,
    /packages:\s*write/,
    /pull-requests:\s*write/,
    /permissions:\s*write-all/,
  ]) {
    assert.doesNotMatch(yaml, forbidden);
  }
});

test("release-sdks-mcp workflow builds, tests, handles prerelease tags, and supports dry_run for all packages", () => {
  const yaml = readFileSync(WORKFLOW_PATH, "utf8");
  const config = JSON.parse(readFileSync(RP_CONFIG_PATH, "utf8"));

  for (const spec of PUBLISHED_PACKAGES) {
    const jobBlock = extractJobBlock(yaml, spec.job);
    const component = config.packages[spec.path].component;
    assert.ok(
      jobBlock.includes(`startsWith(github.event.release.tag_name, '${component}-v')`),
      `${spec.job} must gate release events on tag prefix ${component}-v`,
    );
    assert.match(jobBlock, /inputs\.dry_run/, `${spec.job} must support dry_run mode`);
  }

  const tsJob = extractJobBlock(yaml, "publish-sdk-ts");
  assert.match(tsJob, /pnpm --filter @tsix\/sdk run lint/);
  assert.match(tsJob, /pnpm --filter @tsix\/sdk run build/);
  assert.match(tsJob, /pnpm --filter @tsix\/sdk run test/);
  assert.match(tsJob, /if \[\[ "\$VERSION" == \*-\* \]\]; then[\s\S]*DIST_TAG="next"/);
  assert.match(tsJob, /pnpm --filter @tsix\/sdk pack/);
  assert.match(tsJob, /pnpm --filter @tsix\/sdk publish[\s\S]*--provenance[\s\S]*--tag "\$\{\{ steps\.meta\.outputs\.dist_tag \}\}"/);

  const mcpJob = extractJobBlock(yaml, "publish-mcp-server");
  assert.match(mcpJob, /pnpm --filter @tsix\/sdk run build/);
  assert.match(mcpJob, /pnpm --filter @tsix\/mcp-server run lint/);
  assert.match(mcpJob, /pnpm --filter @tsix\/mcp-server run test/);
  assert.match(mcpJob, /if \[\[ "\$VERSION" == \*-\* \]\]; then[\s\S]*DIST_TAG="next"/);
  assert.match(mcpJob, /pnpm --filter @tsix\/mcp-server pack/);
  assert.match(mcpJob, /pnpm --filter @tsix\/mcp-server publish[\s\S]*--provenance[\s\S]*--tag "\$\{\{ steps\.meta\.outputs\.dist_tag \}\}"/);

  const pyJob = extractJobBlock(yaml, "publish-sdk-python");
  assert.match(pyJob, /uv sync --all-packages --locked/);
  assert.match(pyJob, /uv run --all-packages pytest sdks\/python/);
  assert.match(pyJob, /uv build --package tsix/);
  assert.match(pyJob, /uses:\s*pypa\/gh-action-pypi-publish@[0-9a-f]{40}\s+#\s*v\d/);
});

test("release pipeline files contain zero hardcoded tokens or long-lived registry secrets", () => {
  const files = [WORKFLOW_PATH, RP_CONFIG_PATH];
  const forbiddenPatterns = [
    /NPM_TOKEN/i,
    /NODE_AUTH_TOKEN/i,
    /PYPI_API_TOKEN/i,
    /TWINE_PASSWORD/i,
    /secrets\.(?:NPM|PYPI)/i,
    /\bnpm_[A-Za-z0-9]{16,}\b/,
    /\bpypi-[A-Za-z0-9_-]{16,}\b/,
    /\bghp_[A-Za-z0-9]{20,}\b/,
    /\bgithub_pat_[A-Za-z0-9_]{20,}\b/,
  ];

  for (const filePath of files) {
    const content = readFileSync(filePath, "utf8");
    for (const pattern of forbiddenPatterns) {
      assert.doesNotMatch(content, pattern, `${filePath} must not reference or hardcode ${pattern}`);
    }
  }
});
