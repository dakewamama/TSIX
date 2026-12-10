import assert from "node:assert/strict";
import { join } from "node:path";
import { test } from "node:test";
import {
  agentActions,
  bindingValue,
  checkGenesis,
  checkId,
  checkRequestKeyPath,
  envLines,
  expectedBudget,
  fundingShortfall,
  limitRecord,
  parseLimit,
  parseUnits,
  recordDifferences,
  registrationRequests,
  renderRecord,
  resolveSwigCluster,
  swigIdHex,
} from "../lib/swig-agent.mjs";

const MINT = "7vCfh4uS6pr8G5GmoMJ7XXFAhk2KdebGtuJ17pEPSpJ3";
const SWIG = "BFJPMdXGdfZVGfTqP2fgReTXEFZFsjLkH3tk5b3PqjiK";
const WALLET = "BMPdnk8cGwDtb8UVazJYCNbeMSKBXXzCjyAWaZouXw9f";
const AUTHORITY = "Cv4f6PkTqzi3BRdRLaCWzwna3fjBsmUmoxzxUkd79ZLw";
const REQUEST_KEY = "FtJoB8LgFU4fEAnWVBk3GTB4sZtoRqFgbUWdgVkfDDFD";
const TOKEN = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";

test("clusters: devnet, surfpool and loopback resolve; mainnet is refused by URL and by genesis", () => {
  assert.deepEqual(resolveSwigCluster(), { name: "devnet", url: "https://api.devnet.solana.com" });
  assert.deepEqual(resolveSwigCluster("surfpool"), { name: "surfpool", url: "http://127.0.0.1:8899" });
  assert.equal(resolveSwigCluster("http://127.0.0.1:18989").name, "localnet");
  assert.throws(() => resolveSwigCluster("https://api.mainnet-beta.solana.com"), /mainnet/);
  assert.doesNotThrow(() => checkGenesis({ name: "devnet", url: "x" }, "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG"));
  assert.doesNotThrow(() => checkGenesis({ name: "surfpool", url: "x" }, "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG"));
  assert.throws(() => checkGenesis({ name: "devnet", url: "x" }, "4uhcVJyU9pJkvQyS88uRDiswHXSCkY3zQawwpjk2NsNY"), /not devnet/);
  assert.throws(() => checkGenesis({ name: "surfpool", url: "x" }, "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d"), /mainnet/);
});

test("amounts are positive integer base units up to u64", () => {
  assert.equal(parseUnits("25000000", "--limit"), 25_000_000n);
  assert.equal(parseUnits("18446744073709551615", "--limit"), 18_446_744_073_709_551_615n);
  for (const bad of ["0", "1.5", "-1", "1e6", "01", "18446744073709551616", "", undefined]) {
    assert.throws(() => parseUnits(bad, "--limit"), /positive integer/, String(bad));
  }
});

test("exactly one limit kind per mint", () => {
  assert.deepEqual(parseLimit({ limit: "25000000" }), { kind: "token_limit", amount: 25_000_000n, windowSlots: null });
  assert.deepEqual(parseLimit({ recurringLimit: "7000000", windowSlots: "216000" }), {
    kind: "token_recurring_limit",
    amount: 7_000_000n,
    windowSlots: 216_000n,
  });
  assert.throws(() => parseLimit({ limit: "1", recurringLimit: "1", windowSlots: "1" }), /not both/);
  assert.throws(() => parseLimit({ recurringLimit: "1" }), /needs --window-slots/);
  assert.throws(() => parseLimit({ limit: "1", windowSlots: "10" }), /applies only/);
  assert.throws(() => parseLimit({}), /pass --limit/);
  assert.throws(() => parseLimit({ recurringLimit: "1", windowSlots: "0" }), /window-slots/);
});

test("agent actions carry the limit and the token program, as swig-encode expects", () => {
  assert.deepEqual(agentActions(MINT, TOKEN, parseLimit({ limit: "25000000" })), [
    { kind: "token_limit", mint: MINT, amount: "25000000" },
    { kind: "program", program_id: TOKEN },
  ]);
  assert.deepEqual(agentActions(MINT, TOKEN, parseLimit({ recurringLimit: "7000000", windowSlots: "216000" })), [
    { kind: "token_recurring_limit", mint: MINT, window: "216000", recurring_amount: "7000000" },
    { kind: "program", program_id: TOKEN },
  ]);
});

test("a fresh role reports its whole limit as remaining", () => {
  assert.deepEqual(expectedBudget(MINT, parseLimit({ limit: "25000000" })), {
    mint: MINT, limit: "25000000", remaining: "25000000", window_slots: null,
  });
  assert.deepEqual(expectedBudget(MINT, parseLimit({ recurringLimit: "7000000", windowSlots: "216000" })), {
    mint: MINT, limit: "7000000", remaining: "7000000", window_slots: "216000",
  });
});

test("binding has the ADR 0049 shape and validates its parts", () => {
  const binding = { organizationId: "acme", agentId: "worker", swig: SWIG, roleId: 1, agentAuthority: AUTHORITY };
  assert.equal(bindingValue(binding), `acme/worker=${SWIG}#1@${AUTHORITY}`);
  assert.throws(() => bindingValue({ ...binding, organizationId: "Acme" }), /organization/);
  assert.throws(() => bindingValue({ ...binding, swig: "0OIl" }), /swig/);
  assert.throws(() => bindingValue({ ...binding, roleId: -1 }), /role id/);
  assert.throws(() => checkId("a/b", "--agent"), /--agent/);
});

test("swig id is 64 hex characters", () => {
  assert.equal(swigIdHex(new Uint8Array(32).fill(171)), "ab".repeat(32));
  assert.throws(() => swigIdHex(new Uint8Array(31)), /32 bytes/);
});

test("funding tops up only the shortfall", () => {
  assert.equal(fundingShortfall(0n, 1_000_000n), 1_000_000n);
  assert.equal(fundingShortfall(400_000n, 1_000_000n), 600_000n);
  assert.equal(fundingShortfall(1_000_000n, 1_000_000n), 0n);
  assert.equal(fundingShortfall(5_000_000n, 1_000_000n), 0n);
});

test("a record is reused only for the same cluster, agent, mint, limit and keys", () => {
  const limit = parseLimit({ limit: "25000000" });
  const request = { cluster: "devnet", organizationId: "acme", agentId: "worker", mint: MINT, limit, agentAuthority: AUTHORITY, requestKey: REQUEST_KEY };
  const record = { ...request, limit: limitRecord(limit) };
  assert.deepEqual(recordDifferences(record, request), []);
  assert.deepEqual(recordDifferences(record, { ...request, limit: parseLimit({ limit: "30000000" }) }), [
    'limit: record {"kind":"token_limit","amount":"25000000","windowSlots":null} != requested {"kind":"token_limit","amount":"30000000","windowSlots":null}',
  ]);
  assert.deepEqual(recordDifferences(record, { ...request, agentId: "other", requestKey: AUTHORITY }), [
    'agentId: record "worker" != requested "other"',
    `requestKey: record ${REQUEST_KEY} != requested ${AUTHORITY}`,
  ]);
});

test("request keys stay outside the repository or under .keys/", () => {
  const repo = join("D:", "repo");
  assert.equal(checkRequestKeyPath(join(repo, ".keys", "devnet", "k.b64"), repo), join(repo, ".keys", "devnet", "k.b64"));
  assert.equal(checkRequestKeyPath(join("D:", "secrets", "k.b64"), repo), join("D:", "secrets", "k.b64"));
  assert.throws(() => checkRequestKeyPath(join(repo, "deploy", "k.b64"), repo), /inside the repository/);
  assert.throws(() => checkRequestKeyPath(join(repo, "k.b64"), repo), /inside the repository/);
});

test("registration and environment lines carry public values only", () => {
  assert.deepEqual(registrationRequests({ organizationId: "acme", agentId: "worker", wallet: WALLET, requestKey: REQUEST_KEY }), [
    { method: "PUT", path: "/v1/organizations/acme", body: null },
    { method: "PUT", path: "/v1/organizations/acme/agents/worker", body: { wallet: WALLET, request_key: REQUEST_KEY } },
  ]);
  const binding = `acme/worker=${SWIG}#1@${AUTHORITY}`;
  assert.deepEqual(envLines({ cluster: "devnet", rpcUrl: "https://api.devnet.solana.com", binding, organizationId: "acme", agentId: "worker" }), {
    agentControl: ["AGENT_CONTROL_SOLANA_RPC_URL=https://api.devnet.solana.com", `AGENT_CONTROL_SWIG_BINDINGS=${binding}`],
    mcp: ["TSIX_AGENT_CONTROL_BASE_URL=http://127.0.0.1:8081", "TSIX_AGENT_ORGANIZATION_ID=acme", "TSIX_AGENT_ID=worker"],
  });
  assert.deepEqual(envLines({ cluster: "surfpool", rpcUrl: "http://127.0.0.1:8899", binding, organizationId: "acme", agentId: "worker" }).agentControl, [
    "AGENT_CONTROL_SOLANA_RPC_URL=http://127.0.0.1:8899",
    `AGENT_CONTROL_SWIG_BINDINGS=${binding}`,
    "AGENT_CONTROL_SOLANA_LOCALNET=true",
  ]);
});

test("the record lists fields in a fixed order", () => {
  const text = renderRecord({ cluster: "devnet", updatedAt: "2026-12-10T00:00:00.000Z", organizationId: "acme", agentId: "worker", roleId: 1, fundedUnits: "1000000", extra: "dropped" });
  const record = JSON.parse(text);
  assert.deepEqual(Object.keys(record).slice(0, 3), ["cluster", "updatedAt", "organizationId"]);
  assert.equal(record.swigProgram, "swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB");
  assert.equal(record.fundedUnits, "1000000");
  assert.equal("extra" in record, false);
  assert.ok(text.endsWith("}\n"));
});
