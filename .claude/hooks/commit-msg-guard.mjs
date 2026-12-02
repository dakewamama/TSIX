import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { checkCommitMessage } from "./commit-msg-check.mjs";
import { block, readInput } from "./lib.mjs";

const input = readInput();
const command = input.tool_input?.command ?? "";
if (!/\bgit\b[^\n|;&]*\bcommit\b/.test(command)) process.exit(0);

const messages = [];
const flag = /(?:-m|--message)(?:\s+|=)(?:"((?:[^"\\]|\\.)*)"|'([^']*)')/g;
for (const m of command.matchAll(flag)) messages.push((m[1] ?? m[2]).replace(/\\n/g, "\n"));

const heredoc = command.match(/<<-?\s*'?(\w+)'?\n([\s\S]*?)\n\s*\1/);
if (heredoc) messages.push(heredoc[2]);

const herestring = command.match(/@'\r?\n([\s\S]*?)\r?\n'@/);
if (herestring) messages.push(herestring[1]);

const fileFlag = command.match(/(?:-F|--file)(?:\s+|=)("?)([^"\s]+)\1/);
if (fileFlag) {
  try {
    messages.push(readFileSync(resolve(input.cwd ?? process.cwd(), fileFlag[2]), "utf8"));
  } catch {}
}

if (!messages.length) process.exit(0);
const problems = checkCommitMessage(messages.join("\n\n"));
if (problems.length) block(`Commit message rejected:\n- ${problems.join("\n- ")}`);
