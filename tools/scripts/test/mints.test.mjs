import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import {
  MIRROR_SPECS,
  TOKEN_2022_PROGRAM,
  TOKEN_PROGRAM,
  commandAddress,
  compareMintToSpec,
  compareMints,
  createTokenArgs,
  displayArgs,
  initializeMetadataArgs,
  normalizeMint,
} from "../lib/mints.mjs";

const fixtures = join(dirname(fileURLToPath(import.meta.url)), "fixtures");
const fixture = (name) => JSON.parse(readFileSync(join(fixtures, name), "utf8"));
const usdtMainnet = fixture("usdt-mainnet.json");
const usdtMirror = fixture("usdt-mirror.json");
const usdgMainnet = fixture("usdg-mainnet.json");
const usdgMirror = fixture("usdg-mirror.json");

test("pinned source mints are the verified mainnet mints", () => {
  assert.equal(MIRROR_SPECS.USDT.source, "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB");
  assert.equal(MIRROR_SPECS.USDG.source, "2u1tszSeqZ3qBWF3uNGPFc8TzMk2tdiwknnRMWGWjGWH");
  assert.equal(MIRROR_SPECS.USDT.program, TOKEN_PROGRAM);
  assert.equal(MIRROR_SPECS.USDG.program, TOKEN_2022_PROGRAM);
  assert.equal(MIRROR_SPECS.USDG.metadata.name, "Global Dollar");
});

test("real USDG normalizes to the eight Token-2022 extensions", () => {
  const shape = normalizeMint(usdgMainnet);
  assert.equal(shape.programId, TOKEN_2022_PROGRAM);
  assert.equal(shape.decimals, 6);
  assert.equal(shape.mintAuthority, true);
  assert.equal(shape.freezeAuthority, true);
  assert.deepEqual(shape.extensions.map((entry) => entry.extension), [
    "confidentialTransferFeeConfig",
    "confidentialTransferMint",
    "metadataPointer",
    "mintCloseAuthority",
    "permanentDelegate",
    "tokenMetadata",
    "transferFeeConfig",
    "transferHook",
  ]);
  const byName = Object.fromEntries(shape.extensions.map((entry) => [entry.extension, entry.state]));
  assert.deepEqual(byName.transferFeeConfig, {
    older: { basisPoints: "0", maximumFee: "0" },
    newer: { basisPoints: "0", maximumFee: "0" },
  });
  assert.deepEqual(byName.transferHook, { programId: null });
  assert.deepEqual(byName.confidentialTransferMint, { autoApproveNewAccounts: false });
  assert.deepEqual(byName.metadataPointer, { pointsToSelf: true });
  assert.equal(byName.tokenMetadata.name, "Global Dollar");
  assert.equal(byName.tokenMetadata.symbol, "USDG");
});

test("mirror fixtures match their real cloned mints", () => {
  assert.deepEqual(compareMints(usdtMainnet, usdtMirror), []);
  assert.deepEqual(compareMints(usdgMainnet, usdgMirror), []);
  assert.deepEqual(compareMintToSpec(usdtMirror, MIRROR_SPECS.USDT), []);
  assert.deepEqual(compareMintToSpec(usdgMirror, MIRROR_SPECS.USDG), []);
});

test("USDT and USDG are not interchangeable", () => {
  const differences = compareMints(usdgMainnet, usdtMirror);
  assert.ok(differences.some((line) => line.startsWith("programId:")));
  assert.ok(differences.some((line) => line.includes("extension permanentDelegate: missing from mirror")));
});

test("missing and extra extensions are reported", () => {
  const missing = structuredClone(usdgMirror);
  missing.extensions = missing.extensions.filter((entry) => entry.extension !== "transferHook");
  assert.deepEqual(compareMints(usdgMainnet, missing), ["extension transferHook: missing from mirror"]);

  const extra = structuredClone(usdgMirror);
  extra.extensions.push({ extension: "pause", state: {} });
  assert.deepEqual(compareMints(usdgMainnet, extra), ["extension pause: not in source"]);
});

test("behavioral differences are reported", () => {
  const fee = structuredClone(usdgMirror);
  fee.extensions.find((entry) => entry.extension === "transferFeeConfig").state.newerTransferFee.transferFeeBasisPoints = 1;
  assert.ok(compareMints(usdgMainnet, fee).some((line) => line.startsWith("extension transferFeeConfig:")));

  const hook = structuredClone(usdgMirror);
  hook.extensions.find((entry) => entry.extension === "transferHook").state.programId = "HookProgram1111111111111111111111111111111";
  assert.ok(compareMints(usdgMainnet, hook).some((line) => line.includes("transferHook")));

  const metadata = structuredClone(usdgMirror);
  metadata.extensions.find((entry) => entry.extension === "tokenMetadata").state.symbol = "USDT";
  assert.ok(compareMints(usdgMainnet, metadata).some((line) => line.includes("tokenMetadata")));
});

test("create flags match the mint program and extensions", () => {
  const common = { mintKeypair: "/tmp/mint.json", owner: "Owner", wallet: "/tmp/wallet.json", url: "http://127.0.0.1:8899" };
  const usdt = createTokenArgs(MIRROR_SPECS.USDT, common);
  assert.equal(usdt[0], "create-token");
  assert.ok(usdt.includes("--enable-freeze"));
  assert.ok(!usdt.includes("--program-2022"));
  assert.equal(usdt.at(-1), "/tmp/mint.json");

  const usdg = createTokenArgs(MIRROR_SPECS.USDG, common);
  assert.ok(usdg.includes("--program-2022"));
  assert.deepEqual(usdg.slice(usdg.indexOf("--enable-confidential-transfers"), usdg.indexOf("--enable-confidential-transfers") + 2), [
    "--enable-confidential-transfers",
    "manual",
  ]);
  assert.ok(usdg.includes("--transfer-fee-basis-points"));
  assert.ok(usdg.includes("--enable-transfer-hook"));
  assert.equal(usdg.at(-1), "/tmp/mint.json");

  assert.equal(initializeMetadataArgs(MIRROR_SPECS.USDT, { mint: "Mint", authority: "Owner", url: "u" }), null);
  assert.deepEqual(initializeMetadataArgs(MIRROR_SPECS.USDG, { mint: "Mint", authority: "Owner", url: "u" }).slice(0, 5), [
    "initialize-metadata",
    "Mint",
    "Global Dollar",
    "USDG",
    "https://token-metadata.paxos.com/usdg_metadata/prod/solana/usdg_metadata.json",
  ]);
  assert.deepEqual(displayArgs("Mint", "http://127.0.0.1:8899"), ["display", "Mint", "--url", "http://127.0.0.1:8899", "--output", "json"]);
});

test("command output address is parsed from create-token JSON", () => {
  assert.equal(commandAddress('{"commandOutput":{"address":"Mint"}}'), "Mint");
  assert.equal(commandAddress('{"address":"Mint"}'), "Mint");
  assert.equal(commandAddress("{}"), null);
});
