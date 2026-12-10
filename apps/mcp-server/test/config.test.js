import { test } from "node:test";
import assert from "node:assert/strict";
import { mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { agentFromEnv } from "../src/config.js";

const base = {
  TSIX_AGENT_CONTROL_BASE_URL: "http://127.0.0.1:8081",
  TSIX_AGENT_ORGANIZATION_ID: "acme",
  TSIX_AGENT_ID: "worker",
};

async function agentKey() {
  const { privateKey } = await crypto.subtle.generateKey("Ed25519", true, ["sign", "verify"]);
  return Buffer.from(await crypto.subtle.exportKey("pkcs8", privateKey)).toString("base64");
}

function tempDir(t) {
  const dir = mkdtempSync(join(tmpdir(), "tsix-mcp-config-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  return dir;
}

test("no agent variable means no agent", async () => {
  assert.equal(await agentFromEnv({}), undefined);
});

test("the request key is read from TSIX_AGENT_REQUEST_KEY_FILE", async (t) => {
  const path = join(tempDir(t), "request-key.b64");
  writeFileSync(path, `${await agentKey()}\r\n`);
  const agent = await agentFromEnv({ ...base, TSIX_AGENT_REQUEST_KEY_FILE: path });
  assert.equal(agent.baseUrl, "http://127.0.0.1:8081");
  assert.equal(agent.organizationId, "acme");
  assert.equal(agent.agentId, "worker");
  assert.equal(agent.privateKey.type, "private");
  assert.equal(agent.privateKey.algorithm.name, "Ed25519");
  assert.equal(agent.privateKey.extractable, false);
});

test("the inline TSIX_AGENT_REQUEST_KEY still works", async () => {
  const agent = await agentFromEnv({ ...base, TSIX_AGENT_REQUEST_KEY: await agentKey() });
  assert.equal(agent.privateKey.algorithm.name, "Ed25519");
});

test("both or neither request key variable is refused", async (t) => {
  const path = join(tempDir(t), "request-key.b64");
  const key = await agentKey();
  writeFileSync(path, key);
  assert.equal(
    await agentFromEnv({ ...base, TSIX_AGENT_REQUEST_KEY: key, TSIX_AGENT_REQUEST_KEY_FILE: path }),
    "Set TSIX_AGENT_REQUEST_KEY_FILE or TSIX_AGENT_REQUEST_KEY, not both.",
  );
  assert.equal(
    await agentFromEnv(base),
    "Set TSIX_AGENT_REQUEST_KEY_FILE to the path of the agent's request key file (or TSIX_AGENT_REQUEST_KEY to its contents).",
  );
});

test("a missing or unusable key file is refused without echoing its contents", async (t) => {
  const dir = tempDir(t);
  assert.equal(
    await agentFromEnv({ ...base, TSIX_AGENT_REQUEST_KEY_FILE: join(dir, "absent.b64") }),
    "TSIX_AGENT_REQUEST_KEY_FILE does not name a readable file.",
  );
  assert.equal(
    await agentFromEnv({ ...base, TSIX_AGENT_REQUEST_KEY_FILE: "" }),
    "TSIX_AGENT_REQUEST_KEY_FILE does not name a readable file.",
  );
  assert.equal(
    await agentFromEnv({ ...base, TSIX_AGENT_REQUEST_KEY_FILE: dir }),
    "TSIX_AGENT_REQUEST_KEY_FILE does not name a readable file.",
  );
  const secret = "bm90LWEta2V5";
  const bad = join(dir, "bad.b64");
  writeFileSync(bad, secret);
  const problem = await agentFromEnv({ ...base, TSIX_AGENT_REQUEST_KEY_FILE: bad });
  assert.equal(problem, "TSIX_AGENT_REQUEST_KEY_FILE must hold the agent's Ed25519 request key as base64 PKCS#8 on one line.");
  assert.ok(!problem.includes(secret));
  assert.ok(!problem.includes(bad));
});
