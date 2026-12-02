import { readFileSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rm = JSON.parse(readFileSync(join(here, "roadmap.json"), "utf8"));
const map = JSON.parse(readFileSync(join(here, "map.json"), "utf8"));
const url = (n) => `https://github.com/${rm.repo}/issues/${n}`;
const link = (id) => `[#${map[id].number}](${url(map[id].number)})`;
const owner = (l) => (l.find((x) => x.startsWith("owner:")) ?? "owner:team").slice(6);
const prio = (l) => (l.find((x) => x.startsWith("priority:")) ?? "").slice(9);

const out = [
  "# TSIX Roadmap",
  "",
  `Generated from the roadmap source on 2026-12-02. GitHub is the live tracker: [issues](https://github.com/${rm.repo}/issues), [milestones](https://github.com/${rm.repo}/milestones). Each issue carries its context, acceptance criteria, dependencies and references.`,
  "",
  "## How to use this roadmap",
  "",
  "- Pick an unblocked issue in the current milestone; its dependencies must be closed first.",
  "- Branch as `<type>/<ID>-<slug>` (for example `feat/CP-03-register-agent`) and close the issue from the PR with `Closes #<number>`.",
  "- M1 is the capstone and follows the team specification (REQ-01 to REQ-18). M2 decides which Phase 2 components are built and which are adopted. M3 and M4 issues marked \"per RS-xx decision\" wait for that spike.",
  "",
  "## Labels",
  "",
  "| Group | Labels |",
  "|---|---|",
];
const groups = {};
for (const [n] of rm.labels) (groups[n.split(":")[0]] ??= []).push(`\`${n}\``);
for (const [g, ls] of Object.entries(groups)) out.push(`| ${g} | ${ls.join(", ")} |`);
out.push(
  "",
  "## Milestone order",
  "",
  "```mermaid",
  "flowchart LR",
  "  M0[M0 Foundation] --> M1[M1 Capstone program]",
  "  M1 --> M2[M2 Research and selection gate]",
  "  M0 --> M3[M3 Payments platform]",
  "  M2 --> M3",
  "  M2 --> M4[M4 Agent controls platform]",
  "  M3 --> M5[M5 Agent payments, MCP, SDKs]",
  "  M4 --> M5",
  "  M5 --> M6[M6 Launch]",
  "  M6 --> M7[M7 Post-MVP]",
  "```",
  "",
  "Service skeletons in M3 and M4 (PC-01 to PC-05, AC-01, IX-01) only depend on M0 and can start in parallel with the capstone.",
  "",
);
for (const m of rm.milestones) {
  out.push(`## ${m.title}`, "", `${m.description} Epic: ${link(`EPIC-${m.key}`)}`, "", "| Issue | ID | Title | Owner | Priority | Depends on |", "|---|---|---|---|---|---|");
  for (const i of rm.issues.filter((x) => x.m === m.key)) {
    out.push(`| ${link(i.id)} | ${i.id} | ${i.t} | ${owner(i.l)} | ${prio(i.l)} | ${i.d.map((d) => `${d}`).join(", ") || "-"} |`);
  }
  out.push("");
}
writeFileSync(process.argv[2], out.join("\n"));
console.log("written");
