// Reproducible RS-03 selection gate harness for Payment Channels v1 (CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX).
// Exercises channel open (escrow deposit + distribution hash + self-CPI Opened event),
// Ed25519 precompile voucher settle and guard refusals, topUp ceiling increase,
// cooperative settleAndSeal + immediate withdrawPayer unused-capacity release,
// forced requestClose -> grace period -> seal, and mid-grace settleAndSeal override.
//
// Usage:
//   node docs/research/rs-03-payment-channels.mjs --sdk-dir /tmp/payment-channels-rs03-sdk --url surfpool
//   node docs/research/rs-03-payment-channels.mjs --sdk-dir /tmp/payment-channels-rs03-sdk --url devnet --payer /path/to/payer.json
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, openSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";

const DECIMALS = 6;
const RPC_PORT = 18997;
const WS_PORT = 18999;
const PROGRAM_ID = "CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX";
const ED25519_PROGRAM_ID = "Ed25519SigVerify111111111111111111111111111";
const SYSTEM_PROGRAM_ID = "11111111111111111111111111111111";
const ASSOCIATED_TOKEN_PROGRAM_ID = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";
const SYSVAR_CLOCK = "SysvarC1ock11111111111111111111111111111111";
const SYSVAR_RENT = "SysvarRent111111111111111111111111111111111";
const SYSVAR_INSTRUCTIONS = "Sysvar1nstructions1111111111111111111111111";
const VOUCHER_MAGIC = [0x56, 0x01];

const CHANNEL_STATUS = {
  Open: 0,
  Sealed: 1,
  Closing: 2,
  Distributed: 3,
};

const { values } = parseArgs({
  options: {
    "sdk-dir": { type: "string", default: process.env.PC_SDK_DIR || process.cwd() },
    url: { type: "string", default: "surfpool" },
    payer: { type: "string" },
  },
});

const sdkDir = resolve(values["sdk-dir"]);
if (!existsSync(join(sdkDir, "package.json"))) {
  console.error(
    `Missing package.json in --sdk-dir (${sdkDir}). Install @solana/kit@8.6.0 @solana-program/token@0.18.0 @solana-program/system@0.16.0 in a temp directory first.`,
  );
  process.exit(2);
}

const sdkRequire = createRequire(join(sdkDir, "package.json"));
const loadPkg = (name) => import(pathToFileURL(sdkRequire.resolve(name)).href);

const [kit, systemProg, tokenProg] = await Promise.all([
  loadPkg("@solana/kit"),
  loadPkg("@solana-program/system"),
  loadPkg("@solana-program/token"),
]);

const {
  AccountRole,
  appendTransactionMessageInstructions,
  createKeyPairSignerFromBytes,
  createSolanaRpc,
  createSolanaRpcSubscriptions,
  createTransactionMessage,
  generateKeyPairSigner,
  getAddressCodec,
  getProgramDerivedAddress,
  getSignatureFromTransaction,
  pipe,
  sendAndConfirmTransactionFactory,
  setTransactionMessageFeePayerSigner,
  setTransactionMessageLifetimeUsingBlockhash,
  signBytes,
  signTransactionMessageWithSigners,
} = kit;

const { getCreateAccountInstruction, getTransferSolInstruction } = systemProg;
const {
  findAssociatedTokenPda,
  getCreateAssociatedTokenInstruction,
  getInitializeMint2Instruction,
  getMintSize,
  getMintToInstruction,
  TOKEN_PROGRAM_ADDRESS,
} = tokenProg;

const addressCodec = getAddressCodec();
const u64Le = (v) => {
  const b = Buffer.alloc(8);
  b.writeBigUInt64LE(BigInt(v));
  return b;
};
const i64Le = (v) => {
  const b = Buffer.alloc(8);
  b.writeBigInt64LE(BigInt(v));
  return b;
};
const u32Le = (v) => {
  const b = Buffer.alloc(4);
  b.writeUInt32LE(Number(v));
  return b;
};
const u16Le = (v) => {
  const b = Buffer.alloc(2);
  b.writeUInt16LE(Number(v));
  return b;
};
const addrBytes = (a) => Buffer.from(addressCodec.encode(a));
const readAddr = (buf, offset) => addressCodec.decode(buf.subarray(offset, offset + 32));

function wsUrlFor(http) {
  const u = new URL(http);
  u.protocol = u.protocol === "https:" ? "wss:" : "ws:";
  if (u.port === String(RPC_PORT)) u.port = String(WS_PORT);
  else if (u.port) u.port = String(Number(u.port) + 1);
  return u.toString();
}

async function waitFor(fn, label, timeoutMs = 60_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      if (await fn()) return;
    } catch {}
    await new Promise((r) => setTimeout(r, 400));
  }
  throw new Error(`Timed out waiting for ${label}`);
}

async function rpcJson(rpcUrl, method, params = []) {
  const res = await fetch(rpcUrl, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  });
  const body = await res.json();
  if (body.error) throw new Error(`${method}: ${body.error.message}`);
  return body.result;
}

async function getClockUnixTs(rpc) {
  const acct = await rpc.getAccountInfo(SYSVAR_CLOCK, { encoding: "base64" }).send();
  const data = acct.value?.data;
  if (!Array.isArray(data) || typeof data[0] !== "string") {
    throw new Error("Unable to read SysvarClock");
  }
  return Buffer.from(data[0], "base64").readBigInt64LE(32);
}

async function timeTravelSec(rpcUrl, rpc, targetUnixSec) {
  await rpcJson(rpcUrl, "surfnet_timeTravel", [{ absoluteTimestamp: Number(targetUnixSec) * 1000 }]);
  await waitFor(async () => (await getClockUnixTs(rpc)) >= targetUnixSec, `clock >= ${targetUnixSec}`, 15_000);
}

async function sendIxs(rpc, sendAndConfirm, feePayer, ixs) {
  const { value: latestBlockhash } = await rpc.getLatestBlockhash().send();
  const txMessage = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayerSigner(feePayer, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(latestBlockhash, m),
    (m) => appendTransactionMessageInstructions(ixs, m),
  );
  const signedTx = await signTransactionMessageWithSigners(txMessage);
  const sig = getSignatureFromTransaction(signedTx);
  await sendAndConfirm({ ...signedTx, lifetimeConstraint: latestBlockhash }, { commitment: "confirmed" });
  return sig;
}

function formatError(err) {
  const parts = [];
  let cur = err;
  while (cur) {
    if (cur.message) parts.push(cur.message);
    if (cur.context) {
      parts.push(JSON.stringify(cur.context, (_, v) => (typeof v === "bigint" ? v.toString() : v)));
    }
    if (Array.isArray(cur.logs)) parts.push(cur.logs.join(" | "));
    cur = cur.cause;
  }
  return parts.join(" :: ");
}

async function expectRefused(label, fn, matchCodeOrText) {
  let threw = null;
  try {
    await fn();
  } catch (err) {
    threw = err;
  }
  assert(threw, `${label}: expected refusal but transaction succeeded`);
  const detail = formatError(threw);
  if (matchCodeOrText) {
    const ok = matchCodeOrText.some((needle) => detail.includes(needle));
    assert(ok, `${label}: expected one of ${JSON.stringify(matchCodeOrText)}, got: ${detail}`);
  }
  const hexMatch = detail.match(/custom program error: 0x([0-9a-fA-F]+)/);
  const ctxCodeMatch = detail.match(/"code":(\d+)/);
  const code = hexMatch
    ? `0x${hexMatch[1]} (${Number.parseInt(hexMatch[1], 16)})`
    : ctxCodeMatch
      ? `code=${ctxCodeMatch[1]} (${detail.slice(0, 140)})`
      : detail.slice(0, 160);
  console.log(`PASS ${label} [refused]: ${code}`);
  return code;
}

async function tokenBalance(rpc, ata) {
  const res = await rpc.getTokenAccountBalance(ata).send();
  return BigInt(res.value.amount);
}

async function deriveChannelPda({ payer, payee, mint, authorizedSigner, salt, openSlot }) {
  const [pda, bump] = await getProgramDerivedAddress({
    programAddress: PROGRAM_ID,
    seeds: [
      Buffer.from("channel"),
      addrBytes(payer),
      addrBytes(payee),
      addrBytes(mint),
      addrBytes(authorizedSigner),
      u64Le(salt),
      u64Le(openSlot),
    ],
  });
  return [pda, bump];
}

async function deriveEventAuthorityPda() {
  const [pda] = await getProgramDerivedAddress({
    programAddress: PROGRAM_ID,
    seeds: [Buffer.from("event_authority")],
  });
  return pda;
}

async function decodeChannel(rpc, channelPda) {
  const acct = await rpc.getAccountInfo(channelPda, { encoding: "base64" }).send();
  assert(acct.value, `Channel ${channelPda} does not exist`);
  const buf = Buffer.from(acct.value.data[0], "base64");
  assert.equal(buf.length, 256, "Channel size must be 256 bytes");
  assert.equal(buf[0], 1, "AccountDiscriminator::Channel must be 1");
  return {
    status: buf[3],
    salt: buf.readBigUInt64LE(4),
    deposit: buf.readBigUInt64LE(12),
    settled: buf.readBigUInt64LE(20),
    payoutWatermark: buf.readBigUInt64LE(28),
    closureStartedAt: buf.readBigInt64LE(36),
    payerWithdrawnAt: buf.readBigInt64LE(44),
    gracePeriod: buf.readUInt32LE(52),
    payer: readAddr(buf, 88),
    payee: readAddr(buf, 120),
    authorizedSigner: readAddr(buf, 152),
    mint: readAddr(buf, 184),
    rentPayer: readAddr(buf, 216),
    openSlot: buf.readBigUInt64LE(248),
  };
}

function encodeSplitsPreimage(entries) {
  return Buffer.concat([
    u32Le(entries.length),
    ...entries.map((e) => Buffer.concat([addrBytes(e.recipient), u16Le(e.bps)])),
  ]);
}

function encodeVoucherArgs(channelId, cumulativeAmount, expiresAt = 0n) {
  return Buffer.concat([Buffer.from(VOUCHER_MAGIC), addrBytes(channelId), u64Le(cumulativeAmount), i64Le(expiresAt)]);
}

async function buildEd25519VoucherIx(signer, message) {
  assert.equal(message.length, 50, "Voucher message must be 50 bytes");
  const signature = Buffer.from(await signBytes(signer.keyPair.privateKey, message));
  const pubkey = addrBytes(signer.address);
  // Canonical 162-byte inline Ed25519 precompile layout: [1, 0, offsets(14), pubkey(32), sig(64), msg(50)]
  const data = Buffer.concat([
    Buffer.from([1, 0]),
    u16Le(48),
    u16Le(0xffff),
    u16Le(16),
    u16Le(0xffff),
    u16Le(112),
    u16Le(50),
    u16Le(0xffff),
    pubkey,
    signature,
    message,
  ]);
  return {
    programAddress: ED25519_PROGRAM_ID,
    accounts: [],
    data: new Uint8Array(data),
  };
}

async function buildOpenIx({
  payer,
  rentPayer,
  payee,
  mint,
  authorizedSigner,
  channelPda,
  payerAta,
  channelAta,
  eventAuthority,
  salt,
  deposit,
  gracePeriod,
  openSlot,
  splits = [],
}) {
  const data = Buffer.concat([
    Buffer.from([1]),
    u64Le(salt),
    u64Le(deposit),
    u32Le(gracePeriod),
    u64Le(openSlot),
    encodeSplitsPreimage(splits),
  ]);
  return {
    programAddress: PROGRAM_ID,
    accounts: [
      { address: payer.address, role: AccountRole.WRITABLE_SIGNER, signer: payer },
      { address: rentPayer.address, role: AccountRole.WRITABLE_SIGNER, signer: rentPayer },
      { address: payee, role: AccountRole.READONLY },
      { address: mint, role: AccountRole.READONLY },
      { address: authorizedSigner, role: AccountRole.READONLY },
      { address: channelPda, role: AccountRole.WRITABLE },
      { address: payerAta, role: AccountRole.WRITABLE },
      { address: channelAta, role: AccountRole.WRITABLE },
      { address: TOKEN_PROGRAM_ADDRESS, role: AccountRole.READONLY },
      { address: SYSTEM_PROGRAM_ID, role: AccountRole.READONLY },
      { address: SYSVAR_RENT, role: AccountRole.READONLY },
      { address: ASSOCIATED_TOKEN_PROGRAM_ID, role: AccountRole.READONLY },
      { address: eventAuthority, role: AccountRole.READONLY },
      { address: PROGRAM_ID, role: AccountRole.READONLY },
    ],
    data: new Uint8Array(data),
  };
}

function buildSettleIx(channelPda) {
  return {
    programAddress: PROGRAM_ID,
    accounts: [
      { address: channelPda, role: AccountRole.WRITABLE },
      { address: SYSVAR_INSTRUCTIONS, role: AccountRole.READONLY },
    ],
    data: new Uint8Array([2]),
  };
}

function buildTopUpIx({ payer, channelPda, payerAta, channelAta, mint, amount }) {
  return {
    programAddress: PROGRAM_ID,
    accounts: [
      { address: payer.address, role: AccountRole.WRITABLE_SIGNER, signer: payer },
      { address: channelPda, role: AccountRole.WRITABLE },
      { address: payerAta, role: AccountRole.WRITABLE },
      { address: channelAta, role: AccountRole.WRITABLE },
      { address: mint, role: AccountRole.READONLY },
      { address: TOKEN_PROGRAM_ADDRESS, role: AccountRole.READONLY },
    ],
    data: new Uint8Array(Buffer.concat([Buffer.from([3]), u64Le(amount)])),
  };
}

function buildSettleAndSealIx({ payee, channelPda, hasVoucher }) {
  return {
    programAddress: PROGRAM_ID,
    accounts: [
      { address: payee.address, role: AccountRole.READONLY_SIGNER, signer: payee },
      { address: channelPda, role: AccountRole.WRITABLE },
      { address: SYSVAR_INSTRUCTIONS, role: AccountRole.READONLY },
    ],
    data: new Uint8Array([4, hasVoucher ? 1 : 0]),
  };
}

function buildRequestCloseIx({ payer, channelPda }) {
  return {
    programAddress: PROGRAM_ID,
    accounts: [
      { address: payer.address, role: AccountRole.READONLY_SIGNER, signer: payer },
      { address: channelPda, role: AccountRole.WRITABLE },
    ],
    data: new Uint8Array([5]),
  };
}

function buildSealIx(channelPda) {
  return {
    programAddress: PROGRAM_ID,
    accounts: [{ address: channelPda, role: AccountRole.WRITABLE }],
    data: new Uint8Array([6]),
  };
}

function buildWithdrawPayerIx({ payer, channelPda, channelAta, payerAta, mint }) {
  return {
    programAddress: PROGRAM_ID,
    accounts: [
      { address: payer.address, role: AccountRole.READONLY_SIGNER, signer: payer },
      { address: channelPda, role: AccountRole.WRITABLE },
      { address: channelAta, role: AccountRole.WRITABLE },
      { address: payerAta, role: AccountRole.WRITABLE },
      { address: mint, role: AccountRole.READONLY },
      { address: TOKEN_PROGRAM_ADDRESS, role: AccountRole.READONLY },
    ],
    data: new Uint8Array([8]),
  };
}

let surfpoolProc = null;
let surfpoolTempDir = null;
let rpcUrl = values.url;
const isSurfpool = values.url === "surfpool";

if (isSurfpool) {
  rpcUrl = `http://127.0.0.1:${RPC_PORT}`;
  surfpoolTempDir = mkdtempSync(join(tmpdir(), "tsix-rs03-surfpool-"));
  const logFd = openSync(join(surfpoolTempDir, "surfpool.log"), "a");
  surfpoolProc = spawn(
    "surfpool",
    [
      "start",
      "--network",
      "devnet",
      "--no-deploy",
      "--no-tui",
      "--no-studio",
      "--ci",
      "--port",
      String(RPC_PORT),
      "--ws-port",
      String(WS_PORT),
    ],
    { cwd: surfpoolTempDir, stdio: ["ignore", logFd, logFd] },
  );
  await waitFor(async () => {
    const r = await fetch(rpcUrl, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "getHealth" }),
    });
    const j = await r.json();
    return j.result === "ok";
  }, "surfpool startup");
} else if (values.url === "devnet") {
  rpcUrl = "https://api.devnet.solana.com";
}

try {
  const wsUrl = isSurfpool ? `ws://127.0.0.1:${WS_PORT}` : wsUrlFor(rpcUrl);
  const rpc = createSolanaRpc(rpcUrl);
  const rpcSubscriptions = createSolanaRpcSubscriptions(wsUrl);
  const sendAndConfirm = sendAndConfirmTransactionFactory({ rpc, rpcSubscriptions });

  const feePayer = values.payer
    ? await createKeyPairSignerFromBytes(Uint8Array.from(JSON.parse(readFileSync(resolve(values.payer), "utf8"))))
    : await generateKeyPairSigner();

  const initialLamports = (await rpc.getBalance(feePayer.address).send()).value;
  if (initialLamports < 500_000_000n) {
    if (!isSurfpool) {
      await rpc.requestAirdrop(feePayer.address, 2_000_000_000n).send();
      await waitFor(async () => (await rpc.getBalance(feePayer.address).send()).value >= 500_000_000n, "devnet airdrop");
    } else {
      await rpcJson(rpcUrl, "requestAirdrop", [feePayer.address, 10_000_000_000]);
      await waitFor(async () => (await rpc.getBalance(feePayer.address).send()).value >= 5_000_000_000n, "surfpool airdrop");
    }
  }

  const progAcct = await rpc.getAccountInfo(PROGRAM_ID, { encoding: "base64" }).send();
  assert(progAcct.value?.executable, `Payment Channels program ${PROGRAM_ID} must be executable on ${rpcUrl}`);
  console.log(`ENV url=${rpcUrl} program=${PROGRAM_ID} feePayer=${feePayer.address}`);

  const payer = await generateKeyPairSigner();
  const payee = await generateKeyPairSigner();
  const authorizedSigner = await generateKeyPairSigner();
  const rogueSigner = await generateKeyPairSigner();

  await sendIxs(rpc, sendAndConfirm, feePayer, [
    getTransferSolInstruction({ source: feePayer, destination: payer.address, amount: 200_000_000n }),
    getTransferSolInstruction({ source: feePayer, destination: payee.address, amount: 50_000_000n }),
  ]);

  const mintSigner = await generateKeyPairSigner();
  const mintSpace = BigInt(getMintSize());
  const mintRent = await rpc.getMinimumBalanceForRentExemption(mintSpace).send();
  const [payerAta] = await findAssociatedTokenPda({
    mint: mintSigner.address,
    owner: payer.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });

  const setupSig = await sendIxs(rpc, sendAndConfirm, feePayer, [
    getCreateAccountInstruction({
      payer: feePayer,
      newAccount: mintSigner,
      lamports: mintRent,
      space: mintSpace,
      programAddress: TOKEN_PROGRAM_ADDRESS,
    }),
    getInitializeMint2Instruction({
      mint: mintSigner.address,
      decimals: DECIMALS,
      mintAuthority: feePayer.address,
      freezeAuthority: null,
    }),
    getCreateAssociatedTokenInstruction({
      payer: feePayer,
      ata: payerAta,
      owner: payer.address,
      mint: mintSigner.address,
      tokenProgram: TOKEN_PROGRAM_ADDRESS,
    }),
    getMintToInstruction({
      mint: mintSigner.address,
      token: payerAta,
      mintAuthority: feePayer,
      amount: 500_000_000n,
    }),
  ]);
  console.log(`SETUP mint=${mintSigner.address} payerAta=${payerAta} sig=${setupSig}`);

  const eventAuthority = await deriveEventAuthorityPda();

  // Channel 1: open (deposit 100M) -> voucher settle (30M) -> guard refusals -> topUp (+50M) ->
  // settle (110M) -> cooperative settleAndSeal (120M) -> immediate withdrawPayer (30M refund)
  const openSlot1 = await rpc.getSlot({ commitment: "confirmed" }).send();
  const [channel1Pda] = await deriveChannelPda({
    payer: payer.address,
    payee: payee.address,
    mint: mintSigner.address,
    authorizedSigner: authorizedSigner.address,
    salt: 1n,
    openSlot: openSlot1,
  });
  const [channel1Ata] = await findAssociatedTokenPda({
    mint: mintSigner.address,
    owner: channel1Pda,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });

  const open1Sig = await sendIxs(rpc, sendAndConfirm, feePayer, [
    await buildOpenIx({
      payer,
      rentPayer: feePayer,
      payee: payee.address,
      mint: mintSigner.address,
      authorizedSigner: authorizedSigner.address,
      channelPda: channel1Pda,
      payerAta,
      channelAta: channel1Ata,
      eventAuthority,
      salt: 1n,
      deposit: 100_000_000n,
      gracePeriod: 4,
      openSlot: openSlot1,
    }),
  ]);

  const ch1Open = await decodeChannel(rpc, channel1Pda);
  assert.equal(ch1Open.status, CHANNEL_STATUS.Open);
  assert.equal(ch1Open.deposit, 100_000_000n);
  assert.equal(ch1Open.settled, 0n);
  assert.equal(await tokenBalance(rpc, channel1Ata), 100_000_000n);
  assert.equal(await tokenBalance(rpc, payerAta), 400_000_000n);

  const openTx = await rpc.getTransaction(open1Sig, { maxSupportedTransactionVersion: 0, encoding: "json" }).send();
  const openInnerPrograms = (openTx.meta?.innerInstructions ?? []).flatMap((g) =>
    g.instructions.map((ix) => openTx.transaction.message.accountKeys[ix.programIdIndex]),
  );
  assert(openInnerPrograms.includes(PROGRAM_ID), "Expected Opened self-CPI emitEvent inner instruction");
  console.log(`PASS open_channel1: channel=${channel1Pda} escrow=100000000 sig=${open1Sig}`);

  // Settle cumulative voucher 30M
  const v30 = encodeVoucherArgs(channel1Pda, 30_000_000n, 0n);
  const settle30Sig = await sendIxs(rpc, sendAndConfirm, feePayer, [
    await buildEd25519VoucherIx(authorizedSigner, v30),
    buildSettleIx(channel1Pda),
  ]);
  const ch1After30 = await decodeChannel(rpc, channel1Pda);
  assert.equal(ch1After30.settled, 30_000_000n);
  assert.equal(await tokenBalance(rpc, channel1Ata), 100_000_000n);
  console.log(`PASS settle_voucher_30m: settled=30000000 escrow=100000000 sig=${settle30Sig}`);

  // Voucher refusal guards
  await expectRefused(
    "voucher_non_monotonic_replay",
    async () =>
      sendIxs(rpc, sendAndConfirm, feePayer, [
        await buildEd25519VoucherIx(authorizedSigner, encodeVoucherArgs(channel1Pda, 30_000_000n, 0n)),
        buildSettleIx(channel1Pda),
      ]),
    ["0xea", "234"],
  );

  await expectRefused(
    "voucher_over_deposit",
    async () =>
      sendIxs(rpc, sendAndConfirm, feePayer, [
        await buildEd25519VoucherIx(authorizedSigner, encodeVoucherArgs(channel1Pda, 120_000_000n, 0n)),
        buildSettleIx(channel1Pda),
      ]),
    ["0xeb", "235"],
  );

  await expectRefused(
    "voucher_wrong_signer",
    async () =>
      sendIxs(rpc, sendAndConfirm, feePayer, [
        await buildEd25519VoucherIx(rogueSigner, encodeVoucherArgs(channel1Pda, 40_000_000n, 0n)),
        buildSettleIx(channel1Pda),
      ]),
    ["0xed", "237"],
  );

  const nowTs = await getClockUnixTs(rpc);
  await expectRefused(
    "voucher_expired",
    async () =>
      sendIxs(rpc, sendAndConfirm, feePayer, [
        await buildEd25519VoucherIx(authorizedSigner, encodeVoucherArgs(channel1Pda, 40_000_000n, nowTs - 10n)),
        buildSettleIx(channel1Pda),
      ]),
    ["0xe9", "233"],
  );

  await expectRefused(
    "voucher_wrong_channel",
    async () =>
      sendIxs(rpc, sendAndConfirm, feePayer, [
        await buildEd25519VoucherIx(authorizedSigner, encodeVoucherArgs(payer.address, 40_000_000n, 0n)),
        buildSettleIx(channel1Pda),
      ]),
    ["0xe8", "232"],
  );

  // Top up ceiling by +50M (new deposit 150M) and settle 110M
  const topUpSig = await sendIxs(rpc, sendAndConfirm, feePayer, [
    buildTopUpIx({
      payer,
      channelPda: channel1Pda,
      payerAta,
      channelAta: channel1Ata,
      mint: mintSigner.address,
      amount: 50_000_000n,
    }),
  ]);
  const ch1AfterTopUp = await decodeChannel(rpc, channel1Pda);
  assert.equal(ch1AfterTopUp.deposit, 150_000_000n);
  console.log(`PASS top_up_50m: deposit=150000000 sig=${topUpSig}`);

  const settle110Sig = await sendIxs(rpc, sendAndConfirm, feePayer, [
    await buildEd25519VoucherIx(authorizedSigner, encodeVoucherArgs(channel1Pda, 110_000_000n, 0n)),
    buildSettleIx(channel1Pda),
  ]);
  assert.equal((await decodeChannel(rpc, channel1Pda)).settled, 110_000_000n);
  console.log(`PASS settle_voucher_110m_after_top_up: settled=110000000 sig=${settle110Sig}`);

  // Cooperative settleAndSeal at 120M
  const sealSig = await sendIxs(rpc, sendAndConfirm, feePayer, [
    await buildEd25519VoucherIx(authorizedSigner, encodeVoucherArgs(channel1Pda, 120_000_000n, 0n)),
    buildSettleAndSealIx({ payee, channelPda: channel1Pda, hasVoucher: true }),
  ]);
  const ch1Sealed = await decodeChannel(rpc, channel1Pda);
  assert.equal(ch1Sealed.status, CHANNEL_STATUS.Sealed);
  assert.equal(ch1Sealed.settled, 120_000_000n);
  console.log(`PASS settle_and_seal_120m: status=SEALED settled=120000000 sig=${sealSig}`);

  await expectRefused(
    "settle_after_sealed_rejected",
    async () =>
      sendIxs(rpc, sendAndConfirm, feePayer, [
        await buildEd25519VoucherIx(authorizedSigner, encodeVoucherArgs(channel1Pda, 130_000_000n, 0n)),
        buildSettleIx(channel1Pda),
      ]),
    ["0x2"],
  );

  // Release unused capacity immediately via withdrawPayer (150M - 120M = 30M)
  const payerBalBeforeRefund = await tokenBalance(rpc, payerAta);
  const withdrawSig = await sendIxs(rpc, sendAndConfirm, feePayer, [
    buildWithdrawPayerIx({
      payer,
      channelPda: channel1Pda,
      channelAta: channel1Ata,
      payerAta,
      mint: mintSigner.address,
    }),
  ]);
  assert.equal(await tokenBalance(rpc, payerAta), payerBalBeforeRefund + 30_000_000n);
  assert.equal(await tokenBalance(rpc, channel1Ata), 120_000_000n);
  assert((await decodeChannel(rpc, channel1Pda)).payerWithdrawnAt > 0n);
  console.log(`PASS withdraw_payer_unused_capacity: refunded=30000000 remainingEscrow=120000000 sig=${withdrawSig}`);

  await expectRefused(
    "withdraw_payer_replay_rejected",
    async () =>
      sendIxs(rpc, sendAndConfirm, feePayer, [
        buildWithdrawPayerIx({
          payer,
          channelPda: channel1Pda,
          channelAta: channel1Ata,
          payerAta,
          mint: mintSigner.address,
        }),
      ]),
    ["0x8fc", "2300"],
  );

  // Channel 2: adversarial close (requestClose -> mid-grace seal refused -> post-grace seal -> withdrawPayer refund)
  const openSlot2 = await rpc.getSlot({ commitment: "confirmed" }).send();
  const [channel2Pda] = await deriveChannelPda({
    payer: payer.address,
    payee: payee.address,
    mint: mintSigner.address,
    authorizedSigner: authorizedSigner.address,
    salt: 2n,
    openSlot: openSlot2,
  });
  const [channel2Ata] = await findAssociatedTokenPda({
    mint: mintSigner.address,
    owner: channel2Pda,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });

  await sendIxs(rpc, sendAndConfirm, feePayer, [
    await buildOpenIx({
      payer,
      rentPayer: feePayer,
      payee: payee.address,
      mint: mintSigner.address,
      authorizedSigner: authorizedSigner.address,
      channelPda: channel2Pda,
      payerAta,
      channelAta: channel2Ata,
      eventAuthority,
      salt: 2n,
      deposit: 80_000_000n,
      gracePeriod: 4,
      openSlot: openSlot2,
    }),
  ]);
  await sendIxs(rpc, sendAndConfirm, feePayer, [
    await buildEd25519VoucherIx(authorizedSigner, encodeVoucherArgs(channel2Pda, 25_000_000n, 0n)),
    buildSettleIx(channel2Pda),
  ]);

  const reqCloseSig = await sendIxs(rpc, sendAndConfirm, feePayer, [
    buildRequestCloseIx({ payer, channelPda: channel2Pda }),
  ]);
  const ch2Closing = await decodeChannel(rpc, channel2Pda);
  assert.equal(ch2Closing.status, CHANNEL_STATUS.Closing);
  assert(ch2Closing.closureStartedAt > 0n);
  console.log(`PASS request_close: status=CLOSING closureStartedAt=${ch2Closing.closureStartedAt} sig=${reqCloseSig}`);

  await expectRefused(
    "seal_before_grace_period",
    async () => sendIxs(rpc, sendAndConfirm, feePayer, [buildSealIx(channel2Pda)]),
    ["0x899", "2201"],
  );

  const unlockTs = ch2Closing.closureStartedAt + BigInt(ch2Closing.gracePeriod) + 2n;
  if (isSurfpool) {
    await timeTravelSec(rpcUrl, rpc, unlockTs);
  } else {
    await waitFor(async () => (await getClockUnixTs(rpc)) >= unlockTs, "grace period elapsed", 30_000);
  }

  const sealAfterGraceSig = await sendIxs(rpc, sendAndConfirm, feePayer, [buildSealIx(channel2Pda)]);
  assert.equal((await decodeChannel(rpc, channel2Pda)).status, CHANNEL_STATUS.Sealed);
  console.log(`PASS seal_after_grace_period: status=SEALED sig=${sealAfterGraceSig}`);

  const balBeforeCh2Refund = await tokenBalance(rpc, payerAta);
  const withdrawCh2Sig = await sendIxs(rpc, sendAndConfirm, feePayer, [
    buildWithdrawPayerIx({
      payer,
      channelPda: channel2Pda,
      channelAta: channel2Ata,
      payerAta,
      mint: mintSigner.address,
    }),
  ]);
  assert.equal(await tokenBalance(rpc, payerAta), balBeforeCh2Refund + 55_000_000n);
  console.log(`PASS forced_close_withdraw_payer: refunded=55000000 sig=${withdrawCh2Sig}`);

  // Channel 3: mid-grace cooperative settleAndSeal override clears closure_started_at
  const openSlot3 = await rpc.getSlot({ commitment: "confirmed" }).send();
  const [channel3Pda] = await deriveChannelPda({
    payer: payer.address,
    payee: payee.address,
    mint: mintSigner.address,
    authorizedSigner: authorizedSigner.address,
    salt: 3n,
    openSlot: openSlot3,
  });
  const [channel3Ata] = await findAssociatedTokenPda({
    mint: mintSigner.address,
    owner: channel3Pda,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });

  await sendIxs(rpc, sendAndConfirm, feePayer, [
    await buildOpenIx({
      payer,
      rentPayer: feePayer,
      payee: payee.address,
      mint: mintSigner.address,
      authorizedSigner: authorizedSigner.address,
      channelPda: channel3Pda,
      payerAta,
      channelAta: channel3Ata,
      eventAuthority,
      salt: 3n,
      deposit: 40_000_000n,
      gracePeriod: 300,
      openSlot: openSlot3,
    }),
  ]);
  await sendIxs(rpc, sendAndConfirm, feePayer, [buildRequestCloseIx({ payer, channelPda: channel3Pda })]);
  const midGraceSealSig = await sendIxs(rpc, sendAndConfirm, feePayer, [
    await buildEd25519VoucherIx(authorizedSigner, encodeVoucherArgs(channel3Pda, 15_000_000n, 0n)),
    buildSettleAndSealIx({ payee, channelPda: channel3Pda, hasVoucher: true }),
  ]);
  const ch3Sealed = await decodeChannel(rpc, channel3Pda);
  assert.equal(ch3Sealed.status, CHANNEL_STATUS.Sealed);
  assert.equal(ch3Sealed.closureStartedAt, 0n);
  assert.equal(ch3Sealed.settled, 15_000_000n);
  console.log(`PASS mid_grace_settle_and_seal: status=SEALED settled=15000000 sig=${midGraceSealSig}`);

  console.log("ALL CHECKS PASSED");
} finally {
  if (surfpoolProc) {
    surfpoolProc.kill("SIGTERM");
    await new Promise((r) => setTimeout(r, 300));
  }
  if (surfpoolTempDir) {
    rmSync(surfpoolTempDir, { recursive: true, force: true });
  }
}
