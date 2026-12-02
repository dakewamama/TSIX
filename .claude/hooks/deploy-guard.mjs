// Deploys spend the human's wallet and use their keys (AGENTS.md, Secrets and networks).
// Permission wildcards miss flag and alias forms, so match the command text instead.
import { block, readInput } from "./lib.mjs";

// Message and body text (commit messages, PR bodies) may name the script; it is not executed.
const command = (readInput().tool_input?.command ?? "")
  .replace(/@'\r?\n[\s\S]*?\r?\n'@/g, "")
  .replace(/<<-?\s*'?(\w+)'?\n[\s\S]*?\n\s*\1/g, "")
  .replace(/(?:-m|--message|--body|--title)(?:\s+|=)(?:"(?:[^"\\]|\\.)*"|'[^']*')/g, "");

const patterns = [
  /deploy:(devnet|localnet)/i,
  /devnet\.mjs/i,
  /\b(solana|anchor)(\.exe)?\b[^\n|;&]*\b(program\s+deploy|deploy|upgrade)\b/i,
  /\bspl-token(\.exe)?\b[^\n|;&]*\b(create-token|mint)\b/i,
  /\.keys[\\/]/,
];

if (patterns.some((p) => p.test(command))) {
  block(
    "Deploys and devnet provisioning are human only (AGENTS.md). Ask the user to run it; see docs/runbooks/capstone-devnet.md.",
  );
}
