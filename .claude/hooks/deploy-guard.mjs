// Deploys spend the human's wallet and use their keys (AGENTS.md, Secrets and networks).
// Accident prevention only. Text matching can be evaded; the security boundary is a signer
// the agent cannot use (Ledger or prompt://, docs/runbooks/capstone-devnet.md).
// Fails closed on the raw text with quotes and escapes removed. A commit message or PR body
// that names the script is also blocked; pass such text through a file (-F, --body-file).
import { block, readInput } from "./lib.mjs";

const command = (readInput().tool_input?.command ?? "").replace(/["'`\\^]/g, "");

const patterns = [
  /deploy:/i,
  /\bmise\b[^\n]*\bdeploy/i,
  /devnet[\s\S]{0,3}mjs/i,
  /tools[\\/]scripts[\\/]dev[*?]/i,
  /\b(solana|anchor)(\.exe)?\b[^\n|;&]*\b(program\s+deploy|deploy|upgrade)\b/i,
  /\bspl-token(\.exe)?\b[^\n|;&]*\b(create-token|mint)\b/i,
  /\.keys[\\/]/,
];

if (patterns.some((p) => p.test(command))) {
  block(
    "Deploys and devnet provisioning are human only (AGENTS.md). Ask the user to run it; see docs/runbooks/capstone-devnet.md.",
  );
}
