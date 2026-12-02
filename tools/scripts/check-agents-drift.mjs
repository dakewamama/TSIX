import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..", "..");
const SKIP = new Set([".git", "node_modules", "target", ".venv", "dist", ".astro", "clients"]);
const errors = [];

function walk(dir) {
  for (const name of readdirSync(dir)) {
    if (SKIP.has(name)) continue;
    const p = join(dir, name);
    const st = statSync(p);
    if (st.isDirectory()) walk(p);
    else if (name === "CLAUDE.md") check(p);
  }
}

function check(file) {
  const rel = relative(root, file).split(sep).join("/");
  const lines = readFileSync(file, "utf8").replace(/\r/g, "").split("\n");
  if (lines[0].trim() !== "@AGENTS.md") errors.push(`${rel}: first line must be "@AGENTS.md"`);
  const rest = lines.slice(1).filter((l) => l.trim());
  if (rest.length) {
    if (rel !== "CLAUDE.md") errors.push(`${rel}: package CLAUDE.md must contain only "@AGENTS.md"`);
    else if (rest[0].trim() !== "## Claude Code only") errors.push(`${rel}: extra content must sit under "## Claude Code only"`);
    else if (rest.slice(1).some((l) => /^#{1,2} /.test(l))) errors.push(`${rel}: only one "## Claude Code only" section is allowed`);
  }
  if (!existsSync(join(dirname(file), "AGENTS.md"))) errors.push(`${rel}: no sibling AGENTS.md`);
}

walk(root);
if (!existsSync(join(root, "AGENTS.md"))) errors.push("AGENTS.md missing at repo root");

if (errors.length) {
  console.error(`Agent instruction drift:\n- ${errors.join("\n- ")}`);
  process.exit(1);
}
console.log("agents:check ok");
