import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { extname, resolve } from "node:path";
import { projectDir, readInput, repoPath } from "./lib.mjs";

const input = readInput();
const filePath = input.tool_input?.file_path;
if (!filePath) process.exit(0);
const rel = repoPath(input, filePath);
if (rel.startsWith("..") || /^(clients|target)\/|(^|\/)_?generated\/|internal\/gen\//.test(rel)) process.exit(0);

const abs = resolve(projectDir(input), rel);
if (!existsSync(abs)) process.exit(0);

const isWin = process.platform === "win32";
function onPath(bin) {
  const r = spawnSync(isWin ? "where" : "which", [bin], { stdio: "ignore", shell: false });
  return r.status === 0;
}
function run(bin, args) {
  if (!onPath(bin)) return;
  spawnSync(bin, args, { cwd: projectDir(input), stdio: "ignore", shell: isWin, timeout: 20000 });
}

const ext = extname(abs).toLowerCase();
const q = (p) => (isWin ? `"${p}"` : p);
switch (ext) {
  case ".rs":
    run("rustfmt", ["--edition", "2021", q(abs)]);
    break;
  case ".go":
    run("gofmt", ["-w", q(abs)]);
    break;
  case ".py":
    run("ruff", ["format", q(abs)]);
    break;
  case ".ts":
  case ".tsx":
  case ".js":
  case ".mjs":
  case ".json":
  case ".astro":
    if (existsSync(resolve(projectDir(input), "biome.json"))) run("biome", ["format", "--write", q(abs)]);
    else if (existsSync(resolve(projectDir(input), "node_modules/.bin/prettier"))) run("pnpm", ["exec", "prettier", "--write", q(abs)]);
    break;
}
process.exit(0);
