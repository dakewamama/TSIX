// Checks externally managed toolchains, installs workspace dependencies and git hooks.
import { execFileSync, spawnSync } from "node:child_process";
import { existsSync } from "node:fs";

const isWindows = process.platform === "win32";

const required = [
  { name: "anchor", args: ["--version"], expect: "anchor-cli 1.2.2", hint: "avm install 1.2.2 && avm use 1.2.2" },
  { name: "solana", args: ["--version"], expect: "solana-cli 4.5.0-rc.1", hint: "Install Agave 4.5.0-rc.1 first on PATH (ADR 0051, toolchain notes in mise.toml)" },
  { name: "cargo-build-sbf", args: ["--version"], expect: "solana-cargo-build-sbf 3.1.14", hint: "Keep Agave 3.1.14 on PATH after 4.5.0-rc.1; the 4.5 release ships no cargo-build-sbf" },
];

let failed = false;
for (const tool of required) {
  const res = spawnSync(tool.name, tool.args, { encoding: "utf8", shell: isWindows });
  const out = `${res.stdout ?? ""}${res.stderr ?? ""}`.trim();
  if (res.status !== 0 || !out.includes(tool.expect)) {
    console.error(`[setup] ${tool.name}: expected "${tool.expect}", got "${out || "not found"}". Fix: ${tool.hint}`);
    failed = true;
  } else {
    console.log(`[setup] ${tool.name}: ${out.split("\n")[0]}`);
  }
}

const run = (cmd, args, cwd) => execFileSync(cmd, args, { stdio: "inherit", shell: isWindows, cwd });

run("pnpm", ["install"]);
run("uv", ["sync", "--all-packages"]);
run("go", ["mod", "download"], "services/payments-core");

if (existsSync(".claude/hooks/git")) {
  run("git", ["config", "core.hooksPath", ".claude/hooks/git"]);
  console.log("[setup] git hooks installed from .claude/hooks/git");
} else {
  console.log("[setup] .claude/hooks/git not found; git hooks not installed");
}

if (failed) process.exit(1);
