import { execFileSync } from "node:child_process";
import { readFileSync, writeFileSync, existsSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";

const here = dirname(fileURLToPath(import.meta.url));
const rm = JSON.parse(readFileSync(join(here, "roadmap.json"), "utf8"));
const R = rm.repo;
const mapPath = join(here, "map.json");
const map = existsSync(mapPath) ? JSON.parse(readFileSync(mapPath, "utf8")) : {};
const save = () => writeFileSync(mapPath, JSON.stringify(map, null, 2));
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function gh(args, input) {
  return execFileSync("gh", args, { input, encoding: "utf8", stdio: ["pipe", "pipe", "pipe"] });
}
function api(method, path, body) {
  const args = ["api", "-X", method, path];
  if (body) args.push("--input", "-");
  const out = gh(args, body ? JSON.stringify(body) : undefined);
  return out ? JSON.parse(out) : null;
}

const step = process.argv[2] ?? "all";

if (step === "all" || step === "labels") {
  for (const [name, color, description] of rm.labels) {
    gh(["label", "create", name, "--repo", R, "--color", color, "--description", description, "--force"]);
  }
  console.log("labels ok");
}

const ms = {};
for (const m of api("GET", `repos/${R}/milestones?state=all&per_page=100`)) ms[m.title] = m.number;
if (step === "all" || step === "milestones") {
  for (const m of rm.milestones) {
    if (!ms[m.title]) ms[m.title] = api("POST", `repos/${R}/milestones`, { title: m.title, description: m.description }).number;
  }
  console.log("milestones ok");
}
const msTitle = Object.fromEntries(rm.milestones.map((m) => [m.key, m.title]));

const existing = {};
for (const it of JSON.parse(gh(["issue", "list", "--repo", R, "--state", "all", "--limit", "500", "--json", "number,title"]))) {
  existing[it.title] = it.number;
}

async function ensure(key, title, labels, milestone) {
  if (map[key]) return map[key];
  if (existing[title]) { map[key] = { number: existing[title] }; save(); return map[key]; }
  const res = api("POST", `repos/${R}/issues`, { title, body: "Draft. Body is filled in by the roadmap script.", labels, milestone: ms[milestone] });
  map[key] = { number: res.number, id: res.id };
  save();
  await sleep(1500);
  return map[key];
}

if (step === "all" || step === "issues") {
  for (const m of rm.milestones) {
    await ensure(`EPIC-${m.key}`, m.epic.title, [...m.epic.labels, "type:epic"], m.title);
  }
  for (const i of rm.issues) {
    await ensure(i.id, `${i.id}: ${i.t}`, i.l, msTitle[i.m]);
  }
  console.log("issues ok");
}

const num = (id) => map[id].number;
const byId = Object.fromEntries(rm.issues.map((i) => [i.id, i]));

if (step === "all" || step === "bodies") {
  for (const i of rm.issues) {
    const lines = [
      `**Roadmap ID:** ${i.id}  |  **Milestone:** ${msTitle[i.m]}  |  **Epic:** #${num(`EPIC-${i.m}`)}`,
      "",
      "## Context",
      i.s,
      "",
      "## Acceptance criteria",
      ...i.a.map((a) => `- [ ] ${a}`),
      "- [ ] Tests added and CI green",
      "",
      "## Dependencies",
      ...(i.d.length ? i.d.map((d) => `- ${d} #${num(d)} ${byId[d] ? byId[d].t : ""}`) : ["- None"]),
      "",
      "## References",
      ...(i.r ? [`- ${i.r}`] : []),
      "- Design: `docs/architecture/system-design.md`",
      "- Roadmap: `docs/roadmap.md`",
      "- Rules: `AGENTS.md`",
    ];
    api("PATCH", `repos/${R}/issues/${num(i.id)}`, { body: lines.join("\n") });
    await sleep(400);
  }
  for (const m of rm.milestones) {
    const subs = rm.issues.filter((i) => i.m === m.key);
    const body = [
      m.description,
      "",
      "## Sub-issues",
      ...subs.map((i) => `- [ ] #${num(i.id)} ${i.id}: ${i.t}`),
      "",
      "Design: `docs/architecture/system-design.md`. Roadmap: `docs/roadmap.md`.",
    ].join("\n");
    api("PATCH", `repos/${R}/issues/${num(`EPIC-${m.key}`)}`, { body });
    await sleep(400);
  }
  console.log("bodies ok");
}

if (step === "all" || step === "subissues") {
  for (const i of rm.issues) {
    if (map[i.id].linked) continue;
    let id = map[i.id].id;
    if (!id) { id = api("GET", `repos/${R}/issues/${num(i.id)}`).id; map[i.id].id = id; }
    try {
      api("POST", `repos/${R}/issues/${num(`EPIC-${i.m}`)}/sub_issues`, { sub_issue_id: id });
    } catch (e) {
      if (!String(e.stderr).includes("already")) throw e;
    }
    map[i.id].linked = true;
    save();
    await sleep(400);
  }
  console.log("subissues ok");
}
