import assert from "node:assert/strict";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { test } from "node:test";
import {
  agentActions,
  bindingValue,
  checkGenesis,
  checkId,
  checkKeysDir,
  checkRecordPath,
  checkRequestKeyPath,
  envLines,
  expectedBudget,
  fundingShortfall,
  limitRecord,
  parseLimit,
  parseUnits,
  planProvision,
  recordDifferences,
  registrationRequests,
  renderRecord,
  resolveSwigCluster,
  swigAccountProblems,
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
    mint: MINT, limit: "25000000", remaining: "25000000", settled: "0", unresolved: "0", window_slots: null,
  });
  assert.deepEqual(expectedBudget(MINT, parseLimit({ recurringLimit: "7000000", windowSlots: "216000" })), {
    mint: MINT, limit: "7000000", remaining: "7000000", settled: "0", unresolved: "0", window_slots: "216000",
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
  const repo = resolve(tmpdir(), "tsix-repo");
  assert.equal(checkRequestKeyPath(join(repo, ".keys", "devnet", "k.b64"), repo), join(repo, ".keys", "devnet", "k.b64"));
  assert.equal(checkRequestKeyPath(join(tmpdir(), "tsix-secrets", "k.b64"), repo), join(tmpdir(), "tsix-secrets", "k.b64"));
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
  assert.deepEqual(Object.keys(record).slice(0, 4), ["status", "cluster", "updatedAt", "organizationId"]);
  assert.equal(record.status, "ready");
  assert.equal(JSON.parse(renderRecord({ status: "pending", cluster: "devnet" })).status, "pending");
  assert.equal(record.swigProgram, "swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB");
  assert.equal(record.fundedUnits, "1000000");
  assert.equal("extra" in record, false);
  assert.ok(text.endsWith("}\n"));
});

test("keys dir stays under .keys/ or outside the repository; the record stays in deploy/<cluster>/", () => {
  const repo = resolve(tmpdir(), "tsix-repo");
  assert.equal(checkKeysDir(join(repo, ".keys", "devnet"), repo), join(repo, ".keys", "devnet"));
  assert.equal(checkKeysDir(join(tmpdir(), "tsix-secrets"), repo), join(tmpdir(), "tsix-secrets"));
  assert.equal(checkKeysDir(join(tmpdir(), "tsix-repo-other", "keys"), repo), join(tmpdir(), "tsix-repo-other", "keys"));
  assert.throws(() => checkKeysDir(repo, repo), /--keys-dir .* is inside the repository/);
  assert.throws(() => checkKeysDir(join(repo, "deploy", "devnet"), repo), /--keys-dir .* is inside the repository/);
  assert.throws(() => checkKeysDir(join(repo, ".keys-public"), repo), /inside the repository/);

  const devnetRecord = join(repo, "deploy", "devnet", "swig-agent.json");
  assert.equal(checkRecordPath(devnetRecord, repo, "devnet"), devnetRecord);
  assert.equal(checkRecordPath(join(repo, "deploy", "devnet", "second.json"), repo, "devnet"), join(repo, "deploy", "devnet", "second.json"));
  assert.throws(() => checkRecordPath(join(repo, "deploy", "devnet"), repo, "devnet"), /must be a \.json file inside deploy\/devnet\//);
  assert.throws(() => checkRecordPath(join(repo, "deploy", "devnet", "notes.txt"), repo, "devnet"), /inside deploy\/devnet\//);
  assert.throws(() => checkRecordPath(join(repo, "deploy", "localnet", "swig-agent.json"), repo, "devnet"), /inside deploy\/devnet\//);
  assert.throws(() => checkRecordPath(join(repo, ".keys", "devnet", "swig-agent.json"), repo, "devnet"), /inside deploy\/devnet\//);
  assert.throws(() => checkRecordPath(join(tmpdir(), "tsix-tmp", "swig-agent.json"), repo, "devnet"), /inside deploy\/devnet\//);
  assert.equal(checkRecordPath(join(tmpdir(), "tsix-tmp", "worker.json"), repo, "surfpool"), join(tmpdir(), "tsix-tmp", "worker.json"));
  assert.throws(() => checkRecordPath(join(repo, "worker.json"), repo, "surfpool"), /inside deploy\/surfpool\//);
});

test("step planning resumes a pending record on the same Swig and funds only the shortfall", () => {
  const fund = 1_000_000n;
  const pending = { status: "pending", cluster: "devnet", swigId: "ab".repeat(32), swig: SWIG, wallet: WALLET };
  const ready = { ...pending, status: "ready" };
  const legacy = { cluster: "devnet", swigId: "ab".repeat(32), swig: SWIG, wallet: WALLET };

  assert.deepEqual(planProvision({ record: null, swigExists: false, balance: null, fund }), {
    writePending: true, create: true, verify: false, fund: 1_000_000n,
  });
  assert.deepEqual(planProvision({ record: pending, swigExists: false, balance: null, fund }), {
    writePending: false, create: true, verify: false, fund: 1_000_000n,
  });
  assert.deepEqual(planProvision({ record: pending, swigExists: true, balance: 0n, fund }), {
    writePending: false, create: false, verify: true, fund: 1_000_000n,
  });
  assert.deepEqual(planProvision({ record: pending, swigExists: true, balance: 400_000n, fund }), {
    writePending: false, create: false, verify: true, fund: 600_000n,
  });
  assert.deepEqual(planProvision({ record: ready, swigExists: true, balance: 1_000_000n, fund }), {
    writePending: false, create: false, verify: true, fund: 0n,
  });
  assert.deepEqual(planProvision({ record: legacy, swigExists: true, balance: 2_000_000n, fund }), {
    writePending: false, create: false, verify: true, fund: 0n,
  });
  assert.throws(
    () => planProvision({ record: ready, swigExists: false, balance: null, fund }),
    new Error(`recorded Swig ${SWIG} does not exist on devnet; delete the record to create a new one`),
  );
  assert.throws(() => planProvision({ record: legacy, swigExists: false, balance: null, fund }), /does not exist on devnet/);
  assert.throws(() => planProvision({ record: null, swigExists: false, balance: null, fund: 0n }), /positive bigint/);
});

// Swig account bytes in the layout of services/agent-control/src/policy_mirror/swig_account/tests.rs.
const OWNER_KEY = Buffer.alloc(32, 0x22);
const AGENT_KEY = Buffer.alloc(32, 0x11);
const MINT_KEY = Buffer.from("3b442cb3912157f13a933d0134282d032b5ffecd01a2dbf1b7790608df002ea7", "hex");
const OTHER_MINT = Buffer.from("069b8857feab8184fb687f634618c035dac439dc1aeb3b5598a0f00000000001", "hex");
const PROGRAM_KEY = Buffer.from("06ddf6e1d765a193d9cbe146ceeb79ac1cb485ed5f5b37913a8cf5857eff00a9", "hex");
const SWIG_PROGRAM_ID = "swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB";

const u16 = (v) => { const b = Buffer.alloc(2); b.writeUInt16LE(v); return b; };
const u32 = (v) => { const b = Buffer.alloc(4); b.writeUInt32LE(v); return b; };
const u64 = (v) => { const b = Buffer.alloc(8); b.writeBigUInt64LE(v); return b; };
const all = () => [7, Buffer.alloc(0)];
const tokenLimit = (mint, amount) => [5, Buffer.concat([mint, u64(amount)])];
const recurring = (mint, window, limit, current) => [6, Buffer.concat([mint, u64(window), u64(limit), u64(current), u64(0n)])];
const program = (id) => [3, id];

function swigAccount(roles) {
  const parts = [Buffer.from([1, 254]), Buffer.alloc(32, 9), u16(roles.length), u32(roles.length), Buffer.from([255, 0, 0, 0, 0, 0, 0, 0])];
  let offset = 0;
  for (const [authority, id, actions] of roles) {
    const encoded = [];
    let at = 0;
    for (const [permission, payload] of actions) {
      at += 8 + payload.length;
      encoded.push(u16(permission), u16(payload.length), u32(at), payload);
    }
    const body = Buffer.concat(encoded);
    offset += 16 + authority.length + body.length;
    parts.push(u16(1), u16(authority.length), u16(actions.length), u16(0), u32(id), u32(offset), authority, body);
  }
  return Buffer.concat(parts);
}

test("the swig account builder matches the Agent Control fixture byte for byte", () => {
  const data = swigAccount([
    [OWNER_KEY, 0, [all()]],
    [AGENT_KEY, 1, [tokenLimit(MINT_KEY, 5_000_000n), recurring(OTHER_MINT, 216_000n, 1_000_000_000n, 1_000_000_000n), program(PROGRAM_KEY)]],
  ]);
  assert.equal(data.toString("hex"), [
    "01fe", "09".repeat(32), "0200", "02000000", "ff000000", "00000000",
    "0100", "2000", "0100", "0000", "00000000", "38000000", "22".repeat(32), "0700000008000000",
    "0100", "2000", "0300", "0000", "01000000", "08010000", "11".repeat(32),
    "0500280030000000", MINT_KEY.toString("hex"), "404b4c0000000000",
    "0600400078000000", OTHER_MINT.toString("hex"), "c04b030000000000", "00ca9a3b00000000", "00ca9a3b00000000", "0000000000000000",
    "03002000a0000000", PROGRAM_KEY.toString("hex"),
  ].join(""));
  assert.deepEqual(swigAccountProblems({ owner: SWIG_PROGRAM_ID, data, authority: AGENT_KEY, mint: MINT_KEY, limit: parseLimit({ limit: "5000000" }) }), [
    "role 1 holds 2 limits, expected exactly one",
  ]);
});

test("a reused Swig must be the Swig program's account with the recorded role and limit", () => {
  const fixed = parseLimit({ limit: "25000000" });
  const window = parseLimit({ recurringLimit: "7000000", windowSlots: "216000" });
  const agentRole = (actions) => swigAccount([[OWNER_KEY, 0, [all()]], [AGENT_KEY, 1, actions]]);
  const check = (data, limit, overrides = {}) =>
    swigAccountProblems({ owner: SWIG_PROGRAM_ID, data, authority: AGENT_KEY, mint: MINT_KEY, limit, ...overrides });

  const fresh = agentRole([tokenLimit(MINT_KEY, 25_000_000n), program(PROGRAM_KEY)]);
  assert.deepEqual(check(fresh, fixed), []);
  assert.deepEqual(check(agentRole([tokenLimit(MINT_KEY, 1_250_000n), program(PROGRAM_KEY)]), fixed), []);
  assert.deepEqual(check(agentRole([recurring(MINT_KEY, 216_000n, 7_000_000n, 3_000_000n), program(PROGRAM_KEY)]), window), []);

  assert.deepEqual(check(fresh, fixed, { owner: "11111111111111111111111111111111" }), [
    `owner 11111111111111111111111111111111 is not the Swig program ${SWIG_PROGRAM_ID}`,
  ]);
  assert.deepEqual(check(fresh.subarray(0, 40), fixed), ["account data is 40 bytes, shorter than the Swig header"]);
  assert.deepEqual(check(Buffer.concat([Buffer.from([255]), fresh.subarray(1)]), fixed), ["discriminator 255 is not a Swig config account"]);
  assert.deepEqual(check(swigAccount([[OWNER_KEY, 0, [all()]]]), fixed), ["role 1 is not in the Swig account"]);
  assert.deepEqual(check(fresh, fixed, { authority: OWNER_KEY }), ["role 1 is held by another authority"]);
  assert.deepEqual(check(fresh, fixed, { mint: OTHER_MINT }), ["role 1 limits another mint"]);
  assert.deepEqual(check(agentRole([tokenLimit(MINT_KEY, 30_000_000n)]), fixed), [
    "token_limit remaining 30000000 exceeds the recorded 25000000",
  ]);
  assert.deepEqual(check(fresh, window), ["role 1 holds a token_limit, the record says token_recurring_limit"]);
  assert.deepEqual(check(agentRole([recurring(MINT_KEY, 100n, 8_000_000n, 0n)]), window), [
    "recurring limit 8000000 != recorded 7000000",
    "window 100 slots != recorded 216000",
  ]);
  assert.deepEqual(check(agentRole([program(PROGRAM_KEY)]), fixed), ["role 1 holds 0 limits, expected exactly one"]);
  assert.deepEqual(check(agentRole([all(), tokenLimit(MINT_KEY, 25_000_000n)]), fixed), ["role 1 holds unbounded permission 7"]);
});
