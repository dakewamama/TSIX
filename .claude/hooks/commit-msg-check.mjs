const TYPES = ["feat", "fix", "chore", "docs", "refactor", "test", "perf", "build", "ci", "style", "revert", "spike"];
const SUBJECT = new RegExp(`^(${TYPES.join("|")})(\\([a-z0-9._/-]+\\))?!?: \\S.{0,99}$`);
const EMOJI = /[\u{1F000}-\u{1FAFF}\u{2600}-\u{27BF}\u{2B00}-\u{2BFF}\u{FE0F}]/u;

export function checkCommitMessage(message) {
  const problems = [];
  const lines = message.replace(/\r/g, "").split("\n").filter((l) => !l.startsWith("#"));
  const subject = (lines.find((l) => l.trim()) ?? "").trim();
  if (subject.startsWith("Merge ") || subject.startsWith("Revert \"")) return problems;
  if (!SUBJECT.test(subject)) {
    problems.push(`Subject must follow Conventional Commits, e.g. "feat(payments): add idempotency middleware" (types: ${TYPES.join(", ")}), max 100 chars.`);
  }
  if (/co-authored-by:/i.test(message)) problems.push("Remove Co-Authored-By trailers.");
  if (/\b(generated|written|created) (with|by) \[?(claude|chatgpt|copilot|cursor|codex|an? ai)\b/i.test(message)) problems.push("Remove AI attribution.");
  if (message.includes("—")) problems.push("Replace em dashes with commas, colons or periods.");
  if (EMOJI.test(message)) problems.push("Remove emojis.");
  return problems;
}
