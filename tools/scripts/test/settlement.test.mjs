import assert from "node:assert/strict";
import { test } from "node:test";
import {
  base58,
  decodePayConfig,
  diffConfig,
  diffRecord,
  initializeConfigData,
  nextRecord,
  parseFeeBps,
  parseProgramAccount,
  parseProgramData,
  planSteps,
  programMatches,
  syncAnchorToml,
  syncDeclareId,
  validateOptions,
} from "../lib/settlement.mjs";

const ONES = "4vJ9JU1bJJE96FWSJKvHsmmFADCg4gpZQff4P3bkLKi";
const TWOS = "8qbHbw2BbbTHBW1sbeqakYXVKRQM8Ne7pLK7m6CVfeR";
const THREES = "CktRuQ2mttgRGkXJtyksdKHjUdc2C4TgDzyB98oEzy8";
const FOURS = "GgBaCs3NCBuZN12kCJgAW63ydqohFkHEdfdEXBPzLHq";
const TOKEN = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
const MINT = "7vCfh4uS6pr8G5GmoMJ7XXFAhk2KdebGtuJ17pEPSpJ3";

test("base58 encodes leading zeros and known keys", () => {
  assert.equal(base58(new Uint8Array(32)), "11111111111111111111111111111111");
  assert.equal(base58(Uint8Array.from([0, 0, 1])), "112");
  assert.equal(base58(new Uint8Array(32).fill(1)), ONES);
});

test("fee bps: integers 0 to 9999 only", () => {
  assert.equal(parseFeeBps("0"), 0);
  assert.equal(parseFeeBps("25"), 25);
  assert.equal(parseFeeBps("9999"), 9999);
  for (const bad of ["10000", "-1", "+5", "05", "1.5", "1e3", "", " 25", "abc", undefined]) {
    assert.throws(() => parseFeeBps(bad), RangeError, String(bad));
  }
});

test("options: mainnet refused, mint defaults to the capstone test mint", () => {
  assert.deepEqual(validateOptions({ url: "devnet", "fee-bps": "25" }, MINT), {
    cluster: { name: "devnet", url: "https://api.devnet.solana.com" },
    mint: MINT,
    feeBps: 25,
    treasuryOwner: null,
  });
  assert.deepEqual(validateOptions({ url: "localnet", "fee-bps": "0", mint: ONES, "treasury-owner": TWOS }, MINT), {
    cluster: { name: "localnet", url: "http://127.0.0.1:8899" },
    mint: ONES,
    feeBps: 0,
    treasuryOwner: TWOS,
  });
  assert.throws(() => validateOptions({ url: "https://api.mainnet-beta.solana.com", "fee-bps": "25" }, MINT), /mainnet/);
  assert.throws(() => validateOptions({ url: "mainnet-beta", "fee-bps": "25" }, MINT), /unknown cluster/);
  assert.throws(() => validateOptions({ url: "devnet" }, MINT), /--fee-bps must be an integer from 0 to 9999, got null/);
  assert.throws(() => validateOptions({ url: "devnet", "fee-bps": "10000" }, MINT), RangeError);
  assert.throws(() => validateOptions({ url: "devnet", "fee-bps": "1" }, undefined), /no --mint/);
  assert.throws(() => validateOptions({ url: "devnet", "fee-bps": "1", mint: "0xabc" }, MINT), /not a base58 address/);
  assert.throws(() => validateOptions({ url: "devnet", "fee-bps": "1", "treasury-owner": "l0l" }, MINT), /treasury-owner/);
});

test("program id sync rewrites declare_id! and both Anchor.toml sections", () => {
  assert.equal(
    syncDeclareId('use x;\n\ndeclare_id!("6gAuXVUMBZEojWvoeN38kfj4fpGXURkpktxkmXS8hobe");\n', ONES),
    `use x;\n\ndeclare_id!("${ONES}");\n`,
  );
  assert.throws(() => syncDeclareId("no id here", ONES), /found 0/);
  const toml = [
    "[features]",
    "resolution = true",
    "",
    "[programs.devnet]",
    'tsix_agent_payments = "8eAuGqSPBicEmxYieV8PNNnXLtqeygbdYSVMhX67TLCN"',
    "",
    "[programs.localnet]",
    'tsix_agent_payments = "8eAuGqSPBicEmxYieV8PNNnXLtqeygbdYSVMhX67TLCN"',
    'tsix_payments = "6gAuXVUMBZEojWvoeN38kfj4fpGXURkpktxkmXS8hobe"',
    "",
    "[provider]",
    'cluster = "localnet"',
    "",
  ].join("\r\n");
  const synced = [
    "[features]",
    "resolution = true",
    "",
    "[programs.devnet]",
    'tsix_agent_payments = "8eAuGqSPBicEmxYieV8PNNnXLtqeygbdYSVMhX67TLCN"',
    `tsix_payments = "${ONES}"`,
    "",
    "[programs.localnet]",
    'tsix_agent_payments = "8eAuGqSPBicEmxYieV8PNNnXLtqeygbdYSVMhX67TLCN"',
    `tsix_payments = "${ONES}"`,
    "",
    "[provider]",
    'cluster = "localnet"',
    "",
  ].join("\n");
  assert.equal(syncAnchorToml(toml, ONES), synced);
  assert.equal(syncAnchorToml(synced, ONES), synced);
  assert.equal(syncAnchorToml("[provider]\n", ONES, "tsix_payments", ["devnet"]),
    `[provider]\n\n[programs.devnet]\ntsix_payments = "${ONES}"\n`);
});

test("initialize_config data is the Anchor discriminator and fee_bps little endian", () => {
  assert.deepEqual([...initializeConfigData(25)], [208, 127, 21, 1, 194, 190, 196, 70, 25, 0]);
  assert.deepEqual([...initializeConfigData(9999)], [208, 127, 21, 1, 194, 190, 196, 70, 15, 39]);
  assert.throws(() => initializeConfigData(10000), RangeError);
});

test("upgradeable loader accounts and deployed bytes", () => {
  const program = Buffer.concat([Buffer.from([2, 0, 0, 0]), Buffer.alloc(32, 1)]);
  assert.deepEqual(parseProgramAccount(program), { programData: ONES });
  assert.throws(() => parseProgramAccount(Buffer.alloc(36)), /not an upgradeable program/);

  const header = Buffer.alloc(45);
  header.writeUInt32LE(3, 0);
  header.writeBigUInt64LE(123n, 4);
  header[12] = 1;
  Buffer.alloc(32, 2).copy(header, 13);
  const so = Buffer.from([0x7f, 0x45, 0x4c, 0x46, 9]);
  const data = parseProgramData(Buffer.concat([header, so, Buffer.alloc(3)]));
  assert.equal(data.slot, 123n);
  assert.equal(data.authority, TWOS);
  assert.equal(programMatches(data.elf, so), true);
  assert.equal(programMatches(Buffer.concat([so, Buffer.from([0, 1])]), so), false);
  assert.equal(programMatches(Buffer.from([0x7f, 0x45, 0x4c, 0x46, 8, 0]), so), false);
  assert.equal(programMatches(so.subarray(0, 4), so), false);
  header[12] = 0;
  assert.equal(parseProgramData(header).authority, null);
});

test("PayConfig decodes from account bytes", () => {
  const bytes = Buffer.concat([
    Buffer.from([46, 180, 219, 72, 57, 225, 101, 83]),
    Buffer.alloc(32, 1), Buffer.alloc(32, 2), Buffer.alloc(32, 3),
    Buffer.from([25, 0, 254]),
  ]);
  assert.deepEqual(decodePayConfig(bytes), { mint: ONES, treasury: TWOS, treasuryOwner: THREES, feeBps: 25, bump: 254 });
  assert.throws(() => decodePayConfig(Buffer.alloc(107)), /not a PayConfig/);
});

const expected = { mint: ONES, treasury: TWOS, treasuryOwner: THREES, feeBps: 25 };
const base = {
  record: null,
  programId: FOURS,
  wallet: THREES,
  expected,
  chain: { mint: { owner: TOKEN, decimals: 6 }, program: null, treasury: null, config: null },
};

test("config diff names each mismatched field", () => {
  assert.deepEqual(diffConfig(expected, { ...expected, bump: 255 }), []);
  assert.deepEqual(diffConfig(expected, { ...expected, feeBps: 30, treasury: ONES }), [
    { field: "treasury", expected: TWOS, actual: ONES },
    { field: "feeBps", expected: 25, actual: 30 },
  ]);
});

test("plan: fresh cluster runs every step", () => {
  assert.deepEqual(planSteps(base), [
    { name: "deploy", action: "run", reason: "program not deployed" },
    { name: "treasury", action: "run", reason: "treasury token account missing" },
    { name: "initialize", action: "run", reason: "config not initialized" },
  ]);
});

test("plan: rerun after a complete deploy skips everything", () => {
  const chain = {
    ...base.chain,
    program: { programData: ONES, authority: THREES, matches: true },
    treasury: { mint: ONES, owner: THREES },
    config: { ...expected, bump: 254 },
  };
  assert.deepEqual(planSteps({ ...base, record: { programId: FOURS }, chain }), [
    { name: "deploy", action: "skip", reason: "deployed program matches the local build" },
    { name: "treasury", action: "skip", reason: "treasury token account exists" },
    { name: "initialize", action: "skip", reason: "config initialized with matching values" },
  ]);
  assert.deepEqual(planSteps({ ...base, chain: { ...chain, program: { ...chain.program, matches: false }, config: null } }), [
    { name: "deploy", action: "run", reason: "deployed program differs from the local build (upgrade)" },
    { name: "treasury", action: "skip", reason: "treasury token account exists" },
    { name: "initialize", action: "run", reason: "config not initialized" },
  ]);
});

test("plan: refuses state it must not overwrite", () => {
  const program = { programData: ONES, authority: THREES, matches: true };
  assert.throws(() => planSteps({ ...base, record: { programId: ONES } }), /record names program 4vJ9/);
  assert.throws(() => planSteps({ ...base, chain: { ...base.chain, mint: null } }), /does not exist/);
  assert.throws(() => planSteps({ ...base, chain: { ...base.chain, mint: { owner: "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb" } } }),
    /classic SPL Token mints only/);
  assert.throws(() => planSteps({ ...base, chain: { ...base.chain, program: { ...program, authority: null } } }), /immutable/);
  assert.throws(() => planSteps({ ...base, chain: { ...base.chain, program: { ...program, authority: ONES } } }),
    /upgrade authority is 4vJ9/);
  assert.throws(() => planSteps({ ...base, chain: { ...base.chain, treasury: { mint: TWOS, owner: THREES } } }),
    /holds mint 8qbH/);
  assert.throws(() => planSteps({ ...base, chain: { ...base.chain, config: { ...expected, feeBps: 30, bump: 254 } } }),
    /feeBps is 30, wanted 25/);
});

test("record keeps signatures of skipped steps and lists changed fields", () => {
  const facts = {
    cluster: "devnet", programId: FOURS, upgradeAuthority: THREES, programDataAddress: ONES, soSha256: "ab",
    configAddress: TWOS, mint: ONES, decimals: 6, treasury: TWOS, treasuryOwner: THREES, feeBps: 25,
  };
  const first = nextRecord(null, facts, { deploy: { signature: "D1" }, initialize: { signature: "I1" } }, "2026-12-10T00:00:00.000Z");
  assert.deepEqual(first, {
    ...facts,
    deploySignature: "D1",
    deployedAt: "2026-12-10T00:00:00.000Z",
    initSignature: "I1",
    initializedAt: "2026-12-10T00:00:00.000Z",
    updatedAt: "2026-12-10T00:00:00.000Z",
  });
  const rerun = nextRecord(first, facts, {}, "2026-12-11T00:00:00.000Z");
  assert.equal(rerun.deploySignature, "D1");
  assert.equal(rerun.deployedAt, "2026-12-10T00:00:00.000Z");
  assert.equal(rerun.initSignature, "I1");
  assert.equal(rerun.updatedAt, "2026-12-11T00:00:00.000Z");
  assert.deepEqual(diffRecord(first, rerun), []);

  const upgraded = nextRecord(first, { ...facts, soSha256: "cd" }, { deploy: { signature: "D2" } }, "2026-12-12T00:00:00.000Z");
  assert.equal(upgraded.deploySignature, "D2");
  assert.equal(upgraded.initSignature, "I1");
  assert.deepEqual(diffRecord(first, upgraded), ["soSha256"]);

  const other = nextRecord({ ...first, programId: ONES }, facts, {}, "2026-12-12T00:00:00.000Z");
  assert.equal(other.deploySignature, null);
  assert.deepEqual(diffRecord(null, first),
    ["programId", "upgradeAuthority", "soSha256", "configAddress", "mint", "treasury", "treasuryOwner", "feeBps"]);
});
