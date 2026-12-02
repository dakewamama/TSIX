import { block, editedText, readInput, repoPath } from "./lib.mjs";

const input = readInput();
const text = editedText(input.tool_input);
if (!text) process.exit(0);

const rel = repoPath(input, input.tool_input?.file_path);
const findings = [];

if (/-----BEGIN (?:RSA |EC |OPENSSH |ENCRYPTED )?PRIVATE KEY-----/.test(text)) findings.push("PEM private key");
if (/\bsk_live_[A-Za-z0-9]{8,}/.test(text)) findings.push("live API key (sk_live_)");
if (/\bsk-ant-[A-Za-z0-9_-]{20,}/.test(text)) findings.push("Anthropic API key");
if (/\b(?:ghp|gho|ghs|github_pat)_[A-Za-z0-9_]{20,}/.test(text)) findings.push("GitHub token");
if (/(?:TURNKEY_API_PRIVATE_KEY|apiPrivateKey)\s*[:=]\s*["']?[0-9a-fA-F]{64}/.test(text)) findings.push("Turnkey API private key");

for (const m of text.matchAll(/\[\s*(\d{1,3}\s*,\s*){63}\d{1,3}\s*\]/g)) {
  const nums = m[0].replace(/[\[\]\s]/g, "").split(",").map(Number);
  if (nums.length === 64 && nums.every((n) => n >= 0 && n <= 255)) {
    findings.push("Solana keypair byte array");
    break;
  }
}

for (const line of text.split("\n")) {
  if (/\b[1-9A-HJ-NP-Za-km-z]{86,90}\b/.test(line) && /secret|private|keypair|priv_?key|seed/i.test(line)) {
    findings.push("base58 64-byte secret key");
    break;
  }
}

if (findings.length) {
  block(`Blocked write to ${rel || "file"}: looks like it contains a secret (${findings.join(", ")}). Load secrets from the environment or a secret manager, never from source. If this is a deliberate test vector, generate it at runtime in the test instead.`);
}
