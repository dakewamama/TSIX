import { readFileSync } from "node:fs";
import { relative, resolve, sep } from "node:path";

export function readInput() {
  try {
    const raw = readFileSync(0, "utf8");
    return raw.trim() ? JSON.parse(raw) : {};
  } catch {
    return {};
  }
}

export function projectDir(input) {
  return resolve(process.env.CLAUDE_PROJECT_DIR || input.cwd || process.cwd());
}

export function repoPath(input, filePath) {
  if (!filePath) return "";
  const abs = resolve(input.cwd || projectDir(input), filePath);
  return relative(projectDir(input), abs).split(sep).join("/");
}

export function block(reason) {
  process.stderr.write(`${reason}\n`);
  process.exit(2);
}

export function editedText(toolInput = {}) {
  const parts = [toolInput.content, toolInput.new_string];
  for (const e of toolInput.edits ?? []) parts.push(e.new_string);
  return parts.filter((p) => typeof p === "string").join("\n");
}
