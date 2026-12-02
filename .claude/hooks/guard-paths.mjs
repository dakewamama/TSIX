import { execFileSync } from "node:child_process";
import { block, projectDir, readInput, repoPath } from "./lib.mjs";

const GENERATED = [
  /^clients\//,
  /(^|\/)generated\//,
  /(^|\/)_generated\//,
  /^services\/payments-core\/internal\/gen\//,
  /^target\//,
];

const input = readInput();
const rel = repoPath(input, input.tool_input?.file_path);
if (!rel || rel.startsWith("..")) process.exit(0);

if (GENERATED.some((re) => re.test(rel))) {
  block(`Blocked: ${rel} is generated code. Change the source (contracts/ or the program IDL) and run "mise run gen".`);
}

if (/(^|\/)migrations\//.test(rel)) {
  let tracked = false;
  try {
    execFileSync("git", ["ls-files", "--error-unmatch", rel], { cwd: projectDir(input), stdio: "ignore" });
    tracked = true;
  } catch {
    tracked = false;
  }
  if (tracked) {
    block(`Blocked: ${rel} is a committed migration. Never edit an applied migration; add a new one with the new-migration skill.`);
  }
}
