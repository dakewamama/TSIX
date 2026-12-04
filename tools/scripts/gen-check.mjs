// Fails when generated code differs from what `mise run gen` produces.
import { spawnSync } from "node:child_process";

const generated = {
  "--program-only": ["clients"],
  "--openapi-only": [
    "services/payments-core/internal/gen/payments.gen.go",
    "sdks/ts/src/generated",
    "sdks/python/src/tsix/_generated",
  ],
  "--sql-only": ["services/payments-core/internal/gen/sqlc"],
};

const args = process.argv.slice(2).filter((argument) => argument !== "--");
const gen = spawnSync(process.execPath, ["tools/scripts/gen.mjs", ...args], { stdio: "inherit" });
if (gen.status !== 0) process.exit(gen.status ?? 1);
const paths = args.length ? generated[args[0]] : Object.values(generated).flat();

const changes = [
  ["diff", "HEAD", "--name-status", "--"],
  ["ls-files", "--others", "--exclude-standard", "--"],
].flatMap((command) => {
  const result = spawnSync("git", [...command, ...paths], { encoding: "utf8" });
  if (result.status !== 0) {
    console.error(result.error ?? result.stderr);
    process.exit(1);
  }
  return result.stdout.trim() ? [result.stdout.trimEnd()] : [];
});
if (changes.length > 0) {
  console.error("[gen:check] generated code is out of date. Run `mise run gen` and commit:\n" + changes.join("\n"));
  process.exit(1);
}
console.log("[gen:check] generated code is up to date");
