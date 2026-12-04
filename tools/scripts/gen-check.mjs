// Fails when generated code differs from what `mise run gen` produces.
import { spawnSync } from "node:child_process";

const generated = [
  "services/payments-core/internal/gen",
  "sdks/ts/src/generated",
  "sdks/python/src/tsix/_generated",
];

const args = process.argv.slice(2).filter((argument) => argument !== "--");
const paths = args.includes("--program-only") ? ["clients"] : generated;
if (!args.length) paths.unshift("clients");
const gen = spawnSync(process.execPath, ["tools/scripts/gen.mjs", ...args], { stdio: "inherit" });
if (gen.status !== 0) process.exit(gen.status ?? 1);

const diff = spawnSync("git", ["status", "--porcelain", "--", ...paths], { encoding: "utf8" });
if (diff.status !== 0) {
  console.error(diff.stderr);
  process.exit(1);
}
if (diff.stdout.trim()) {
  console.error("[gen:check] generated code is out of date. Run `mise run gen` and commit:\n" + diff.stdout);
  process.exit(1);
}
console.log("[gen:check] generated code is up to date");
