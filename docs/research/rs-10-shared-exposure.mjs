// Reproducible RS-10 live check for shared exposure across a direct payment
// and a Payment Channels v1 session, both funded by one Swig wallet role.
//
// Usage:
//   node docs/research/rs-10-shared-exposure.mjs --sdk-dir /tmp/rs10-swig --url surfpool
//   node docs/research/rs-10-shared-exposure.mjs --sdk-dir /tmp/rs10-swig --scenario locks
//
// The harness runs only against a local Surfpool fork of devnet with a
// generated fee payer. It refuses any other --url and reads no keypair files.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, openSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { assertProgramRefusal } from "./rs-01-refusal.mjs";
import {
  RS10,
  remaining,
  scenarioDirectThenSession,
  scenarioPartialSettle,
  scenarioSessionThenDirect,
  scenarioVaultPartialSettle,
} from "./rs-10-budget.mjs";

const DECIMALS = 6;
const RPC_PORT = 18993;
const WS_PORT = 18994;
const PC_PROGRAM_ID = "CHNLxYvVA28MJP9PrFuDXccuoGXAx7jBacfLEkahyGsX";
const ED25519_PROGRAM_ID = "Ed25519SigVerify111111111111111111111111111";
const SYSTEM_PROGRAM_ID = "11111111111111111111111111111111";
const ASSOCIATED_TOKEN_PROGRAM_ID = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";
const SYSVAR_RENT = "SysvarRent111111111111111111111111111111111";
const SYSVAR_INSTRUCTIONS = "Sysvar1nstructions1111111111111111111111111";
const VOUCHER_MAGIC = [0x56, 0x01];
const TOKEN_LIMIT_EXCEEDED = 3011;
const AUTHORIZATION_LOCK_VIOLATED = 89;
const CHANNEL_STATUS = { Open: 0, Sealed: 1, Closing: 2, Distributed: 3 };

const { values } = parseArgs({
  options: {
    "sdk-dir": { type: "string", default: process.env.RS10_SDK_DIR || process.cwd() },
    url: { type: "string", default: "surfpool" },
    scenario: { type: "string", default: "all" },
  },
});

if (values.url !== "surfpool") {
  console.error(`Refusing --url ${JSON.stringify(values.url)}: RS-10 runs only against a local Surfpool fork (--url surfpool).`);
  process.exit(2);
}

const sdkDir = resolve(values["sdk-dir"]);
if (!existsSync(join(sdkDir, "package.json"))) {
  console.error(
    `Missing package.json in --sdk-dir (${sdkDir}). Install @swig-wallet/kit@3.0.0 @solana/kit@2.3.0 @solana-program/token@0.5.1 @solana-program/system@0.7.0 in a temp directory first.`,
  );
  process.exit(2);
}

const wanted = new Set(values.scenario.split(",").map((s) => s.trim()));
const run = (name) => wanted.has("all") || wanted.has(name);

const sdkRequire = createRequire(join(sdkDir, "package.json"));
const loadPkg = (name) => import(pathToFileURL(sdkRequire.resolve(name)).href);

const [kit, systemProg, tokenProg, swigKit] = await Promise.all([
  loadPkg("@solana/kit"),
  loadPkg("@solana-program/system"),
  loadPkg("@solana-program/token"),
  loadPkg("@swig-wallet/kit"),
]);

const {
  AccountRole,
  appendTransactionMessageInstructions,
  assertIsFullySignedTransaction,
  compileTransaction,
  createSolanaRpc,
  createSolanaRpcSubscriptions,
  createTransactionMessage,
  generateKeyPairSigner,
  getAddressCodec,
  getBase64EncodedWireTransaction,
  getProgramDerivedAddress,
  getSignatureFromTransaction,
  pipe,
  sendAndConfirmTransactionFactory,
  setTransactionMessageFeePayerSigner,
  setTransactionMessageLifetimeUsingBlockhash,
  signBytes,
  signTransaction,
} = kit;

const { getCreateAccountInstruction, getTransferSolInstruction } = systemProg;
const {
  findAssociatedTokenPda,
  getCreateAssociatedTokenInstruction,
  getInitializeMint2Instruction,
  getMintSize,
  getMintToInstruction,
  getTransferCheckedInstruction,
  TOKEN_PROGRAM_ADDRESS,
} = tokenProg;

const {
  Actions,
  SWIG_PROGRAM_ADDRESS,
  createEd25519AuthorityInfo,
  fetchSwig,
  findSwigPda,
  getAddAuthorityInstructions,
  getAddTokenAuthorizationLockInstructions,
  getCreateSwigInstruction,
  getRemoveAuthorizationLockInstructions,
  getSignInstructions,
  getSwigWalletAddress,
} = swigKit;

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

function wsUrlFor(http) {
  const u = new URL(http);
  u.protocol = u.protocol === "https:" ? "wss:" : "ws:";
  if (u.port) u.port = String(Number(u.port) + 1);
  return u.toString();
}

async function signIxs(rpc, feePayer, ixs, extraSigners = []) {
  const { value: latestBlockhash } = await rpc.getLatestBlockhash().send();
  const txMessage = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayerSigner(feePayer, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(latestBlockhash, m),
    (m) => appendTransactionMessageInstructions(ixs, m),
  );
  const compiled = compileTransaction(txMessage);
  const keyPairs = [feePayer.keyPair, ...extraSigners.map((s) => s.keyPair)];
  const signedTx = await signTransaction(keyPairs, compiled);
  assertIsFullySignedTransaction(signedTx);
  return { signedTx, latestBlockhash };
}

async function sendIxs(rpc, sendAndConfirm, feePayer, ixs, extraSigners = []) {
  const { signedTx, latestBlockhash } = await signIxs(rpc, feePayer, ixs, extraSigners);
  const sig = getSignatureFromTransaction(signedTx);
  await sendAndConfirm({ ...signedTx, lifetimeConstraint: latestBlockhash }, { commitment: "confirmed" });
  return sig;
}

async function expectSwigRefused(label, rpc, feePayer, ixs, error, extraSigners = []) {
  const instructionIndex = ixs.findIndex((ix) => ix.programAddress === SWIG_PROGRAM_ADDRESS);
  assert.notEqual(instructionIndex, -1, `${label}: no Swig instruction`);
  const { signedTx } = await signIxs(rpc, feePayer, ixs, extraSigners);
  const { value } = await rpc.simulateTransaction(getBase64EncodedWireTransaction(signedTx), {
    commitment: "confirmed",
    encoding: "base64",
    sigVerify: true,
  }).send();
  try {
    assertProgramRefusal(value, { program: SWIG_PROGRAM_ADDRESS, instructionIndex, error });
  } catch (err) {
    console.error(`${label}: expected ${error}, simulated err=${JSON.stringify(value.err, (_, v) => (typeof v === "bigint" ? v.toString() : v))}`);
    console.error((value.logs ?? []).slice(-12).join("\n"));
    throw err;
  }
  console.log(`REFUSED [PASS] ${label}: ${error}`);
}

async function tokenBalance(rpc, ata) {
  const { value } = await rpc.getTokenAccountBalance(ata, { commitment: "confirmed" }).send();
  return BigInt(value.amount);
}

async function deriveEventAuthorityPda() {
  const [pda] = await getProgramDerivedAddress({
    programAddress: PC_PROGRAM_ID,
    seeds: [Buffer.from("event_authority")],
  });
  return pda;
}

async function deriveChannelPda({ payer, payee, mint, authorizedSigner, salt, openSlot }) {
  const [pda, bump] = await getProgramDerivedAddress({
    programAddress: PC_PROGRAM_ID,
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
  return Buffer.concat([
    Buffer.from(VOUCHER_MAGIC),
    addrBytes(channelId),
    u64Le(cumulativeAmount),
    i64Le(expiresAt),
  ]);
}

async function buildEd25519VoucherIx(signer, message) {
  assert.equal(message.length, 50, "Voucher message must be 50 bytes");
  const signature = Buffer.from(await signBytes(signer.keyPair.privateKey, message));
  const pubkey = addrBytes(signer.address);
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
  return { programAddress: ED25519_PROGRAM_ID, accounts: [], data: new Uint8Array(data) };
}

function buildOpenIx({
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
}) {
  const data = Buffer.concat([
    Buffer.from([1]),
    u64Le(salt),
    u64Le(deposit),
    u32Le(gracePeriod),
    u64Le(openSlot),
    encodeSplitsPreimage([]),
  ]);
  return {
    programAddress: PC_PROGRAM_ID,
    accounts: [
      { address: payer, role: AccountRole.WRITABLE_SIGNER },
      { address: rentPayer, role: AccountRole.WRITABLE_SIGNER },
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
      { address: PC_PROGRAM_ID, role: AccountRole.READONLY },
    ],
    data: new Uint8Array(data),
  };
}

function buildSettleAndSealIx({ payee, channelPda, hasVoucher }) {
  return {
    programAddress: PC_PROGRAM_ID,
    accounts: [
      { address: payee, role: AccountRole.READONLY_SIGNER },
      { address: channelPda, role: AccountRole.WRITABLE },
      { address: SYSVAR_INSTRUCTIONS, role: AccountRole.READONLY },
    ],
    data: new Uint8Array([4, hasVoucher ? 1 : 0]),
  };
}

function buildWithdrawPayerIx({ payer, channelPda, channelAta, payerAta, mint }) {
  return {
    programAddress: PC_PROGRAM_ID,
    accounts: [
      { address: payer, role: AccountRole.READONLY_SIGNER },
      { address: channelPda, role: AccountRole.WRITABLE },
      { address: channelAta, role: AccountRole.WRITABLE },
      { address: payerAta, role: AccountRole.WRITABLE },
      { address: mint, role: AccountRole.READONLY },
      { address: TOKEN_PROGRAM_ADDRESS, role: AccountRole.READONLY },
    ],
    data: new Uint8Array([8]),
  };
}

async function swigSign(swig, roleId, ixs, payer) {
  return getSignInstructions(swig, roleId, ixs, false, { payer });
}

async function agentRemaining(swig, roleId, mint) {
  const role = swig.findRoleById(roleId);
  assert.ok(role, `role ${roleId} exists`);
  return role.actions.tokenSpend(mint).spendLimit;
}

async function runSuite(rpcUrl) {
  const rpc = createSolanaRpc(rpcUrl);
  const rpcSubscriptions = createSolanaRpcSubscriptions(wsUrlFor(rpcUrl));
  const sendAndConfirm = sendAndConfirmTransactionFactory({ rpc, rpcSubscriptions });

  const feePayer = await generateKeyPairSigner();
  await rpcJson(rpcUrl, "requestAirdrop", [feePayer.address, 10_000_000_000]);
  await waitFor(async () => (await rpc.getBalance(feePayer.address).send()).value >= 5_000_000_000n, "surfpool airdrop");

  for (const [label, program] of [
    ["Swig", SWIG_PROGRAM_ADDRESS],
    ["Payment Channels", PC_PROGRAM_ID],
  ]) {
    const acct = await rpc.getAccountInfo(program, { encoding: "base64" }).send();
    assert(acct.value?.executable, `${label} program ${program} must be executable on ${rpcUrl}`);
  }
  console.log(`ENV url=${rpcUrl} swig=${SWIG_PROGRAM_ADDRESS} paymentChannels=${PC_PROGRAM_ID} feePayer=${feePayer.address}`);

  const mintSigner = await generateKeyPairSigner();
  const mintSpace = BigInt(getMintSize());
  const mintRent = await rpc.getMinimumBalanceForRentExemption(mintSpace).send();
  await sendIxs(rpc, sendAndConfirm, feePayer, [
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
  ], [mintSigner]);
  const mint = mintSigner.address;
  console.log(`SETUP mint=${mint} decimals=${DECIMALS}`);

  const eventAuthority = await deriveEventAuthorityPda();

  async function createWallet(label, funding = RS10.limit * 2n, { withLocker = false } = {}) {
    const agent = await generateKeyPairSigner();
    const locker = withLocker ? await generateKeyPairSigner() : null;
    const payee = await generateKeyPairSigner();
    const authorizedSigner = await generateKeyPairSigner();
    const swigId = crypto.getRandomValues(new Uint8Array(32));
    const swigAddress = await findSwigPda(swigId);
    const createIx = await getCreateSwigInstruction({
      payer: feePayer.address,
      id: swigId,
      authorityInfo: createEd25519AuthorityInfo(feePayer.address),
      actions: Actions.set().all().get(),
    });
    await sendIxs(rpc, sendAndConfirm, feePayer, [createIx]);
    let swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
    const walletAddress = await getSwigWalletAddress(swig);

    const [swigAta] = await findAssociatedTokenPda({
      owner: walletAddress,
      mint,
      tokenProgram: TOKEN_PROGRAM_ADDRESS,
    });
    const [payeeAta] = await findAssociatedTokenPda({
      owner: payee.address,
      mint,
      tokenProgram: TOKEN_PROGRAM_ADDRESS,
    });
    await sendIxs(rpc, sendAndConfirm, feePayer, [
      getTransferSolInstruction({ source: feePayer, destination: walletAddress, amount: 10_000_000n }),
      getCreateAssociatedTokenInstruction({ payer: feePayer, ata: swigAta, owner: walletAddress, mint }),
      getCreateAssociatedTokenInstruction({ payer: feePayer, ata: payeeAta, owner: payee.address, mint }),
      getMintToInstruction({ mint, token: swigAta, mintAuthority: feePayer, amount: funding }),
    ]);

    await sendIxs(
      rpc,
      sendAndConfirm,
      feePayer,
      await getAddAuthorityInstructions(
        swig,
        0,
        createEd25519AuthorityInfo(agent.address),
        Actions.set()
          .tokenLimit({ mint, amount: RS10.limit })
          .programLimit({ programId: TOKEN_PROGRAM_ADDRESS })
          .programLimit({ programId: PC_PROGRAM_ID })
          .get(),
        { payer: feePayer.address },
      ),
    );
    swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
    const role = swig.findRolesByEd25519SignerPk(agent.address)[0];
    assert.ok(role, `${label}: agent role created`);

    let lockerRoleId = null;
    if (locker) {
      await sendIxs(
        rpc,
        sendAndConfirm,
        feePayer,
        await getAddAuthorityInstructions(
          swig,
          0,
          createEd25519AuthorityInfo(locker.address),
          Actions.set()
            .tokenLimit({ mint, amount: RS10.limit })
            .programLimit({ programId: TOKEN_PROGRAM_ADDRESS })
            .programLimit({ programId: PC_PROGRAM_ID })
            .manageAuthorizationLocks({ maxDurationSlots: 1_000_000n })
            .get(),
          { payer: feePayer.address },
        ),
      );
      swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
      const lockerRole = swig.findRolesByEd25519SignerPk(locker.address)[0];
      assert.ok(lockerRole, `${label}: locker role created`);
      lockerRoleId = lockerRole.id;
    }

    console.log(
      `SETUP ${label}: swig=${swigAddress} wallet=${walletAddress} role=${role.id}${lockerRoleId === null ? "" : ` lockerRole=${lockerRoleId}`} ata=${swigAta} payee=${payee.address}`,
    );
    return {
      label,
      swig,
      swigAddress,
      walletAddress,
      agent,
      locker,
      roleId: role.id,
      lockerRoleId,
      payee,
      payeeAta,
      authorizedSigner,
      swigAta,
    };
  }

  async function refetch(w) {
    w.swig = await fetchSwig(rpc, w.swigAddress, { commitment: "confirmed" });
    return w.swig;
  }

  async function directPayment(w, amount, label) {
    const ix = getTransferCheckedInstruction({
      source: w.swigAta,
      mint,
      destination: w.payeeAta,
      authority: w.walletAddress,
      amount,
      decimals: DECIMALS,
    });
    const wrapped = await swigSign(w.swig, w.roleId, [ix], feePayer.address);
    const sig = await sendIxs(rpc, sendAndConfirm, feePayer, wrapped, [w.agent]);
    console.log(`PASS ${label}: amount=${amount} sig=${sig}`);
    return sig;
  }

  async function openChannel(w, deposit, salt) {
    const openSlot = await rpc.getSlot({ commitment: "confirmed" }).send();
    const [channelPda] = await deriveChannelPda({
      payer: w.walletAddress,
      payee: w.payee.address,
      mint,
      authorizedSigner: w.authorizedSigner.address,
      salt,
      openSlot,
    });
    const [channelAta] = await findAssociatedTokenPda({
      mint,
      owner: channelPda,
      tokenProgram: TOKEN_PROGRAM_ADDRESS,
    });
    const ix = buildOpenIx({
      payer: w.walletAddress,
      rentPayer: feePayer.address,
      payee: w.payee.address,
      mint,
      authorizedSigner: w.authorizedSigner.address,
      channelPda,
      payerAta: w.swigAta,
      channelAta,
      eventAuthority,
      salt,
      deposit,
      gracePeriod: 4,
      openSlot,
    });
    const wrapped = await swigSign(w.swig, w.roleId, [ix], feePayer.address);
    const sig = await sendIxs(rpc, sendAndConfirm, feePayer, wrapped, [w.agent]);
    const channel = await decodeChannel(rpc, channelPda);
    assert.equal(channel.status, CHANNEL_STATUS.Open);
    assert.equal(channel.deposit, deposit);
    assert.equal(channel.settled, 0n);
    assert.equal(await tokenBalance(rpc, channelAta), deposit);
    console.log(`PASS open_channel: channel=${channelPda} deposit=${deposit} sig=${sig}`);
    return { channelPda, channelAta, openSlot };
  }

  async function refuseDirect(w, amount, label) {
    const ix = getTransferCheckedInstruction({
      source: w.swigAta,
      mint,
      destination: w.payeeAta,
      authority: w.walletAddress,
      amount,
      decimals: DECIMALS,
    });
    const wrapped = await swigSign(w.swig, w.roleId, [ix], feePayer.address);
    await expectSwigRefused(label, rpc, feePayer, wrapped, TOKEN_LIMIT_EXCEEDED, [w.agent]);
  }

  if (run("direct-then-session")) {
    console.log("\nSCENARIO 1: 60 direct payment, then 50 session deposit");
    const expected = scenarioDirectThenSession();
    assert.equal(expected.direct.ok, true);
    assert.equal(expected.session.ok, false);
    const w = await createWallet("S1");
    const funded = RS10.limit * 2n;
    await directPayment(w, RS10.direct, "s1_direct_60");
    assert.equal(await tokenBalance(rpc, w.payeeAta), RS10.direct);
    assert.equal(await tokenBalance(rpc, w.swigAta), funded - RS10.direct);
    await refetch(w);
    assert.equal(await agentRemaining(w.swig, w.roleId, mint), remaining(expected.direct.state));

    const openSlot = await rpc.getSlot({ commitment: "confirmed" }).send();
    const [channelPda] = await deriveChannelPda({
      payer: w.walletAddress,
      payee: w.payee.address,
      mint,
      authorizedSigner: w.authorizedSigner.address,
      salt: 11n,
      openSlot,
    });
    const [channelAta] = await findAssociatedTokenPda({ mint, owner: channelPda, tokenProgram: TOKEN_PROGRAM_ADDRESS });
    const openIx = buildOpenIx({
      payer: w.walletAddress,
      rentPayer: feePayer.address,
      payee: w.payee.address,
      mint,
      authorizedSigner: w.authorizedSigner.address,
      channelPda,
      payerAta: w.swigAta,
      channelAta,
      eventAuthority,
      salt: 11n,
      deposit: RS10.session,
      gracePeriod: 4,
      openSlot,
    });
    await expectSwigRefused(
      "s1_session_50_after_direct_60",
      rpc,
      feePayer,
      await swigSign(w.swig, w.roleId, [openIx], feePayer.address),
      TOKEN_LIMIT_EXCEEDED,
      [w.agent],
    );
    assert.equal(await tokenBalance(rpc, w.swigAta), funded - RS10.direct);
    assert.equal((await rpc.getAccountInfo(channelPda, { encoding: "base64" }).send()).value, null);
  }

  if (run("session-then-direct")) {
    console.log("\nSCENARIO 2: 50 session deposit, then 60 direct payment");
    const expected = scenarioSessionThenDirect();
    assert.equal(expected.session.ok, true);
    assert.equal(expected.direct.ok, false);
    const w = await createWallet("S2");
    const funded = RS10.limit * 2n;
    const channel = await openChannel(w, RS10.session, 21n);
    assert.equal(await tokenBalance(rpc, w.swigAta), funded - RS10.session);
    await refetch(w);
    assert.equal(await agentRemaining(w.swig, w.roleId, mint), remaining(expected.session.state));

    await refuseDirect(w, RS10.direct, "s2_direct_60_after_session_50");
    assert.equal(await tokenBalance(rpc, w.swigAta), funded - RS10.session);
    assert.equal((await decodeChannel(rpc, channel.channelPda)).settled, 0n);
  }

  if (run("partial-settle")) {
    console.log("\nSCENARIO 3: 50 session, settle 30, refund 20, then 60 direct payment");
    const funded = RS10.limit * 2n;
    const expected = scenarioPartialSettle(RS10.limit, funded);
    assert.equal(expected.session.ok, true);
    assert.equal(expected.direct.ok, false);
    assert.equal(expected.balance, funded - RS10.settled);
    const w = await createWallet("S3");
    const channel = await openChannel(w, RS10.session, 31n);

    const voucher = encodeVoucherArgs(channel.channelPda, RS10.settled, 0n);
    const sealSig = await sendIxs(
      rpc,
      sendAndConfirm,
      feePayer,
      [
        await buildEd25519VoucherIx(w.authorizedSigner, voucher),
        buildSettleAndSealIx({ payee: w.payee.address, channelPda: channel.channelPda, hasVoucher: true }),
      ],
      [w.payee],
    );
    const sealed = await decodeChannel(rpc, channel.channelPda);
    assert.equal(sealed.status, CHANNEL_STATUS.Sealed);
    assert.equal(sealed.settled, RS10.settled);
    assert.equal(await tokenBalance(rpc, channel.channelAta), RS10.session);
    console.log(`PASS settle_and_seal_30: channel=${channel.channelPda} sig=${sealSig}`);

    await refetch(w);
    const refundIx = buildWithdrawPayerIx({
      payer: w.walletAddress,
      channelPda: channel.channelPda,
      channelAta: channel.channelAta,
      payerAta: w.swigAta,
      mint,
    });
    const refundSig = await sendIxs(
      rpc,
      sendAndConfirm,
      feePayer,
      await swigSign(w.swig, w.roleId, [refundIx], feePayer.address),
      [w.agent],
    );
    assert.equal(await tokenBalance(rpc, w.swigAta), expected.balance);
    assert.equal(await tokenBalance(rpc, channel.channelAta), RS10.settled);
    console.log(`PASS withdraw_payer_refund_20: walletBalance=${expected.balance} sig=${refundSig}`);

    await refetch(w);
    assert.equal(await agentRemaining(w.swig, w.roleId, mint), remaining(expected.session.state));
    await refuseDirect(w, RS10.direct, "s3_direct_60_after_refund_20");
    assert.equal(await tokenBalance(rpc, w.swigAta), expected.balance);

    const vault = scenarioVaultPartialSettle();
    assert.equal(vault.direct.ok, true);
    console.log(
      `INFO vault_comparison: after a 30 settle the vault model releases 20, so the same 60 payment fits (remaining=${remaining(vault.direct.state)})`,
    );
  }

  if (run("locks")) {
    console.log("\nSCENARIO 4: AuthorizationLock reserves 40, holds off another role, and needs an explicit remove");
    const w = await createWallet("S4", RS10.limit, { withLocker: true });
    assert.ok(w.lockerRoleId !== null);
    await refetch(w);
    const slot = await rpc.getSlot({ commitment: "confirmed" }).send();
    const lockIxs = await getAddTokenAuthorizationLockInstructions(
      w.swig,
      w.lockerRoleId,
      { tokenAccount: w.swigAta, mint, amount: 40_000_000n, expirySlot: slot + 10_000n },
      { payer: feePayer.address },
    );
    const lockSig = await sendIxs(rpc, sendAndConfirm, feePayer, lockIxs, [w.locker]);
    await refetch(w);
    const locks = w.swig.authorizationLocks();
    assert.equal(locks.locks.length, 1, "one lock stored");
    assert.equal(locks.locks[0].amount, 40_000_000n);
    assert.equal(locks.locks[0].roleId, w.lockerRoleId);
    console.log(`PASS add_lock_40: lockId=${locks.locks[0].lockId} role=${w.lockerRoleId} sig=${lockSig}`);

    await refuseDirectLocked(w, 70_000_000n, "s4_other_role_70_of_100_with_40_locked");
    await directPayment(w, 30_000_000n, "s4_other_role_30_of_100_with_40_locked");
    assert.equal(await tokenBalance(rpc, w.swigAta), 70_000_000n);

    // A refund-like inflow does not create or release locks.
    await sendIxs(rpc, sendAndConfirm, feePayer, [
      getMintToInstruction({ mint, token: w.swigAta, mintAuthority: feePayer, amount: 20_000_000n }),
    ]);
    assert.equal(await tokenBalance(rpc, w.swigAta), 90_000_000n);
    await refetch(w);
    assert.equal(w.swig.authorizationLocks().locks[0].amount, 40_000_000n);
    await refuseDirectLocked(w, 60_000_000n, "s4_other_role_60_of_90_with_40_locked");

    await refetch(w);
    const lockId = w.swig.authorizationLocks().locks[0].lockId;
    const removeIxs = await getRemoveAuthorizationLockInstructions(
      w.swig,
      w.lockerRoleId,
      { lockId },
      { payer: feePayer.address },
    );
    const removeSig = await sendIxs(rpc, sendAndConfirm, feePayer, removeIxs, [w.locker]);
    await refetch(w);
    assert.equal(w.swig.authorizationLocks().locks.length, 0, "lock removed");
    console.log(`PASS remove_lock: lockId=${lockId} sig=${removeSig}`);
    await directPayment(w, 60_000_000n, "s4_other_role_60_after_remove");
    assert.equal(await tokenBalance(rpc, w.swigAta), 30_000_000n);
  }

  async function refuseDirectLocked(w, amount, label) {
    const ix = getTransferCheckedInstruction({
      source: w.swigAta,
      mint,
      destination: w.payeeAta,
      authority: w.walletAddress,
      amount,
      decimals: DECIMALS,
    });
    const wrapped = await swigSign(w.swig, w.roleId, [ix], feePayer.address);
    await expectSwigRefused(label, rpc, feePayer, wrapped, AUTHORIZATION_LOCK_VIOLATED, [w.agent]);
  }

  console.log("\nALL CHECKS PASSED");
}

const surfpoolTempDir = mkdtempSync(join(tmpdir(), "tsix-rs10-surfpool-"));
const surfpoolLogFd = openSync(join(surfpoolTempDir, "surfpool.log"), "a");
const surfpoolProc = spawn(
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
  { cwd: surfpoolTempDir, stdio: ["ignore", surfpoolLogFd, surfpoolLogFd] },
);

const rpcUrl = `http://127.0.0.1:${RPC_PORT}`;
try {
  await waitFor(async () => {
    const r = await fetch(rpcUrl, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "getHealth" }),
    });
    return (await r.json()).result === "ok";
  }, "surfpool startup");
  await runSuite(rpcUrl);
} finally {
  surfpoolProc.kill("SIGTERM");
  await new Promise((r) => setTimeout(r, 1000));
  rmSync(surfpoolTempDir, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
}
