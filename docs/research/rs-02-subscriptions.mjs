// Reproducible RS-02 selection gate harness for Solana Subscriptions (De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44).
// Tests SubscriptionAuthority coexistence (Fixed + Recurring + Plan Subscription),
// per-period allowance and rollover, destination whitelist, self-CPI events,
// cancelSubscription vs cancelSubscriptionNow semantics, immediate revocation,
// and foreign SPL delegate overwrite behavior.
//
// Usage:
//   node docs/research/rs-02-subscriptions.mjs --sdk-dir /tmp/subscriptions-rs02-sdk --url surfpool
//   node docs/research/rs-02-subscriptions.mjs --sdk-dir /tmp/subscriptions-rs02-sdk --url devnet --payer /path/to/payer.json
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, openSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { assertProgramRefusal, refusalFromError } from "./rs-02-refusal.mjs";

const DECIMALS = 6;
const RPC_PORT = 18998;
const WS_PORT = 19000;
const SYSVAR_CLOCK = "SysvarC1ock11111111111111111111111111111111";

const { values } = parseArgs({
  options: {
    "sdk-dir": { type: "string", default: process.env.SUBSCRIPTIONS_SDK_DIR || process.cwd() },
    url: { type: "string", default: "surfpool" },
    payer: { type: "string" },
  },
});

const sdkDir = resolve(values["sdk-dir"]);
if (!existsSync(join(sdkDir, "package.json"))) {
  console.error(
    `Missing package.json in --sdk-dir (${sdkDir}). Install @solana/subscriptions@0.6.0-beta.1 @solana/kit@8.6.0 @solana-program/token@0.18.0 @solana-program/system@0.16.0 in a temp directory first.`,
  );
  process.exit(2);
}

const sdkRequire = createRequire(join(sdkDir, "package.json"));
const loadPkg = (name) => import(pathToFileURL(sdkRequire.resolve(name)).href);

const [kit, systemProg, tokenProg, subs] = await Promise.all([
  loadPkg("@solana/kit"),
  loadPkg("@solana-program/system"),
  loadPkg("@solana-program/token"),
  loadPkg("@solana/subscriptions"),
]);

const {
  appendTransactionMessageInstructions,
  createKeyPairSignerFromBytes,
  createSolanaRpc,
  createSolanaRpcSubscriptions,
  createTransactionMessage,
  generateKeyPairSigner,
  getSignatureFromTransaction,
  pipe,
  sendAndConfirmTransactionFactory,
  setTransactionMessageFeePayerSigner,
  setTransactionMessageLifetimeUsingBlockhash,
  signTransactionMessageWithSigners,
} = kit;

const { getCreateAccountInstruction, getTransferSolInstruction } = systemProg;
const {
  findAssociatedTokenPda,
  getApproveInstruction,
  getCreateAssociatedTokenInstruction,
  getInitializeMint2Instruction,
  getMintSize,
  getMintToInstruction,
  TOKEN_PROGRAM_ADDRESS,
} = tokenProg;

const {
  fetchMaybeFixedDelegation,
  fetchMaybeRecurringDelegation,
  fetchMaybeSubscriptionAuthority,
  fetchMaybeSubscriptionDelegation,
  fetchPlan,
  fetchRecurringDelegation,
  fetchSubscriptionAuthority,
  fetchSubscriptionDelegation,
  findFixedDelegationPda,
  findPlanPda,
  findRecurringDelegationPda,
  findSubscriptionAuthorityPda,
  findSubscriptionDelegationPda,
  getCancelSubscriptionNowOverlayInstructionAsync,
  getCancelSubscriptionOverlayInstructionAsync,
  getCreateFixedDelegationOverlayInstructionAsync,
  getCreatePlanOverlayInstructionAsync,
  getCreateRecurringDelegationOverlayInstructionAsync,
  getInitSubscriptionAuthorityOverlayInstructionAsync,
  getRevokeDelegationOverlayInstruction,
  getRevokeSubscriptionAuthorityOverlayInstructionAsync,
  getRevokeSubscriptionOverlayInstruction,
  getSubscribeOverlayInstructionAsync,
  getTransferFixedOverlayInstructionAsync,
  getTransferRecurringOverlayInstructionAsync,
  getTransferSubscriptionOverlayInstructionAsync,
  SUBSCRIPTIONS_PROGRAM_ADDRESS,
} = subs;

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

const DEVNET_RPC = "https://api.devnet.solana.com";
const RECORDED_DEVNET = {
  programData: "HaYb5J9eXooZuNzN3z6TfuzVDcaTfiDdDPWCFtexFfMg",
  authority: "FC2HWzdiw8U5mLu9trXWPDknuhwaVnaeCQu6pQySVSt3",
  slot: 506642674,
  sha256: "2675ad1d2b5068d47fc5d169156cf4859a9c21c0406ce63e3828e3b7320fddbf",
};

// Read-only: getAccountInfo on the program and its ProgramData account.
async function readProgramEvidence(url) {
  const prog = await rpcJson(url, "getAccountInfo", [SUBSCRIPTIONS_PROGRAM_ADDRESS, { encoding: "jsonParsed" }]);
  assert(prog.value, `program account missing on ${url}`);
  const programData = prog.value.data?.parsed?.info?.programData;
  const pd = await rpcJson(url, "getAccountInfo", [programData, { encoding: "jsonParsed" }]);
  const info = pd.value.data.parsed.info;
  const elf = Buffer.from(info.data[0], "base64");
  return {
    executable: prog.value.executable,
    loader: prog.value.owner,
    programData,
    authority: info.authority,
    slot: info.slot,
    bytes: elf.length,
    sha256: createHash("sha256").update(elf).digest("hex"),
  };
}

function reportProgramEvidence(label, ev) {
  assert.equal(ev.executable, true, `${label}: program is not executable`);
  const drift = ["programData", "authority", "slot", "sha256"].filter((k) => ev[k] !== RECORDED_DEVNET[k]);
  console.log(
    `${drift.length ? "DRIFT" : "MATCH"} ${label}_program_read: executable=${ev.executable} loader=${ev.loader} programData=${ev.programData} authority=${ev.authority} lastDeployedSlot=${ev.slot} bytes=${ev.bytes} sha256=${ev.sha256}${drift.length ? ` differs_from_record=${drift.join(",")}` : ""}`,
  );
}
async function getClockUnixTs(rpc) {
  const acct = await rpc.getAccountInfo(SYSVAR_CLOCK, { encoding: "base64" }).send();
  const data = acct.value?.data;
  if (!Array.isArray(data) || typeof data[0] !== "string") {
    throw new Error("Unable to read SysvarClock");
  }
  const buf = Buffer.from(data[0], "base64");
  return buf.readBigInt64LE(32);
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

const refusal = (error, program = SUBSCRIPTIONS_PROGRAM_ADDRESS) => ({ program, instructionIndex: 0, error });

async function expectRefused(label, fn, expected) {
  let threw = null;
  try {
    await fn();
  } catch (err) {
    threw = err;
  }
  assert(threw, `${label}: expected refusal but transaction succeeded`);
  try {
    assertProgramRefusal(refusalFromError(threw), expected);
  } catch (mismatch) {
    mismatch.message = `${label}: ${mismatch.message} :: ${formatError(threw)}`;
    throw mismatch;
  }
  const code = `0x${expected.error.toString(16)} (${expected.error}) from ${expected.program}`;
  console.log(`PASS ${label} [refused]: ${code}`);
  return code;
}

async function tokenBalance(rpc, ata) {
  const res = await rpc.getTokenAccountBalance(ata).send();
  return BigInt(res.value.amount);
}

reportProgramEvidence("devnet", await readProgramEvidence(DEVNET_RPC));

let surfpoolProc = null;
let surfpoolTempDir = null;
let rpcUrl = values.url;
const isSurfpool = values.url === "surfpool";

if (isSurfpool) {
  rpcUrl = `http://127.0.0.1:${RPC_PORT}`;
  surfpoolTempDir = mkdtempSync(join(tmpdir(), "tsix-rs02-surfpool-"));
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
  await waitFor(async () => (await readProgramEvidence(rpcUrl)).executable, "forked program account");
  reportProgramEvidence("local_fork", await readProgramEvidence(rpcUrl));
} else if (values.url === "devnet") {
  rpcUrl = "https://api.devnet.solana.com";
}

try {
  const wsUrl = isSurfpool ? `ws://127.0.0.1:${WS_PORT}` : wsUrlFor(rpcUrl);
  const rpc = createSolanaRpc(rpcUrl);
  const rpcSubscriptions = createSolanaRpcSubscriptions(wsUrl);
  const sendAndConfirm = sendAndConfirmTransactionFactory({ rpc, rpcSubscriptions });

  const payer = values.payer
    ? await createKeyPairSignerFromBytes(Uint8Array.from(JSON.parse(readFileSync(resolve(values.payer), "utf8"))))
    : await generateKeyPairSigner();

  const initialLamports = (await rpc.getBalance(payer.address).send()).value;
  if (initialLamports < 500_000_000n) {
    if (!isSurfpool) {
      try {
        await rpc.requestAirdrop(payer.address, 2_000_000_000n).send();
      } catch (err) {
        throw new Error(`Payer ${payer.address} needs SOL and devnet airdrop failed: ${err.message}`);
      }
      await waitFor(async () => (await rpc.getBalance(payer.address).send()).value >= 500_000_000n, "payer SOL airdrop");
    } else {
      await rpcJson(rpcUrl, "requestAirdrop", [payer.address, 10_000_000_000]);
      await waitFor(async () => (await rpc.getBalance(payer.address).send()).value >= 5_000_000_000n, "surfpool airdrop");
    }
  }

  const progAccount = await rpc.getAccountInfo(SUBSCRIPTIONS_PROGRAM_ADDRESS, { encoding: "base64" }).send();
  assert(progAccount.value?.executable, `Subscriptions program ${SUBSCRIPTIONS_PROGRAM_ADDRESS} must be executable on ${rpcUrl}`);
  console.log(`ENV url=${rpcUrl} program=${SUBSCRIPTIONS_PROGRAM_ADDRESS} payer=${payer.address}`);

  const subscriber = await generateKeyPairSigner();
  const merchant = await generateKeyPairSigner();
  const keeper = await generateKeyPairSigner();
  const fixedDelegatee = await generateKeyPairSigner();
  const recurringDelegatee = await generateKeyPairSigner();
  const rogue = await generateKeyPairSigner();

  const fundRecipients = [
    [subscriber.address, 200_000_000n],
    [merchant.address, 100_000_000n],
    [keeper.address, 100_000_000n],
    [fixedDelegatee.address, 50_000_000n],
    [recurringDelegatee.address, 50_000_000n],
    [rogue.address, 50_000_000n],
  ];
  await sendIxs(
    rpc,
    sendAndConfirm,
    payer,
    fundRecipients.map(([destination, amount]) => getTransferSolInstruction({ source: payer, destination, amount })),
  );

  // Create test SPL Token mint (6 decimals) and ATAs
  const mintSigner = await generateKeyPairSigner();
  const mintSpace = BigInt(getMintSize());
  const mintRent = await rpc.getMinimumBalanceForRentExemption(mintSpace).send();
  const [subscriberAta] = await findAssociatedTokenPda({
    mint: mintSigner.address,
    owner: subscriber.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const [merchantAta] = await findAssociatedTokenPda({
    mint: mintSigner.address,
    owner: merchant.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const [fixedDelegateeAta] = await findAssociatedTokenPda({
    mint: mintSigner.address,
    owner: fixedDelegatee.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const [recurringDelegateeAta] = await findAssociatedTokenPda({
    mint: mintSigner.address,
    owner: recurringDelegatee.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const [rogueAta] = await findAssociatedTokenPda({
    mint: mintSigner.address,
    owner: rogue.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });

  const setupSig = await sendIxs(rpc, sendAndConfirm, payer, [
    getCreateAccountInstruction({
      payer,
      newAccount: mintSigner,
      lamports: mintRent,
      space: mintSpace,
      programAddress: TOKEN_PROGRAM_ADDRESS,
    }),
    getInitializeMint2Instruction({
      mint: mintSigner.address,
      decimals: DECIMALS,
      mintAuthority: payer.address,
      freezeAuthority: null,
    }),
    getCreateAssociatedTokenInstruction({
      payer,
      ata: subscriberAta,
      owner: subscriber.address,
      mint: mintSigner.address,
      tokenProgram: TOKEN_PROGRAM_ADDRESS,
    }),
    getCreateAssociatedTokenInstruction({
      payer,
      ata: merchantAta,
      owner: merchant.address,
      mint: mintSigner.address,
      tokenProgram: TOKEN_PROGRAM_ADDRESS,
    }),
    getCreateAssociatedTokenInstruction({
      payer,
      ata: fixedDelegateeAta,
      owner: fixedDelegatee.address,
      mint: mintSigner.address,
      tokenProgram: TOKEN_PROGRAM_ADDRESS,
    }),
    getCreateAssociatedTokenInstruction({
      payer,
      ata: recurringDelegateeAta,
      owner: recurringDelegatee.address,
      mint: mintSigner.address,
      tokenProgram: TOKEN_PROGRAM_ADDRESS,
    }),
    getCreateAssociatedTokenInstruction({
      payer,
      ata: rogueAta,
      owner: rogue.address,
      mint: mintSigner.address,
      tokenProgram: TOKEN_PROGRAM_ADDRESS,
    }),
    getMintToInstruction({
      mint: mintSigner.address,
      token: subscriberAta,
      mintAuthority: payer,
      amount: 1_000_000_000n,
    }),
  ]);
  console.log(`SETUP mint=${mintSigner.address} subscriberAta=${subscriberAta} sig=${setupSig}`);

  // 1. Initialize SubscriptionAuthority PDA and verify u64::MAX ATA delegate
  const [saPda] = await findSubscriptionAuthorityPda({
    user: subscriber.address,
    tokenMint: mintSigner.address,
  });
  const initSaIx = await getInitSubscriptionAuthorityOverlayInstructionAsync({
    owner: subscriber,
    payer,
    tokenMint: mintSigner.address,
    userAta: subscriberAta,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const initSaSig = await sendIxs(rpc, sendAndConfirm, payer, [initSaIx]);
  const saAcct = await fetchSubscriptionAuthority(rpc, saPda);
  assert.equal(saAcct.data.user, subscriber.address);
  assert.equal(saAcct.data.payer, payer.address);
  const ataParsed = await rpc.getAccountInfo(subscriberAta, { encoding: "jsonParsed" }).send();
  const ataInfo = ataParsed.value.data.parsed.info;
  assert.equal(ataInfo.delegate, saPda);
  assert.equal(ataInfo.delegatedAmount.amount, "18446744073709551615");
  console.log(`PASS init_subscription_authority: sa=${saPda} delegate=u64::MAX sig=${initSaSig}`);

  // 2. Coexistence on ONE ATA: create Fixed + Recurring + Plan 1 Subscription simultaneously
  const nowTs = await getClockUnixTs(rpc);
  const fixedNonce = 1n;
  const createFixedIx = await getCreateFixedDelegationOverlayInstructionAsync({
    delegator: subscriber,
    payer,
    tokenMint: mintSigner.address,
    delegatee: fixedDelegatee.address,
    nonce: fixedNonce,
    amount: 30_000_000n,
    expiryTs: nowTs + 3600n,
    expectedSubscriptionAuthorityInitId: saAcct.data.initId,
  });
  const recurringNonce = 2n;
  const createRecurringIx = await getCreateRecurringDelegationOverlayInstructionAsync({
    delegator: subscriber,
    payer,
    tokenMint: mintSigner.address,
    delegatee: recurringDelegatee.address,
    nonce: recurringNonce,
    amountPerPeriod: 40_000_000n,
    periodLengthS: 4n,
    startTs: 0n,
    expiryTs: nowTs + 3600n,
    expectedSubscriptionAuthorityInitId: saAcct.data.initId,
  });
  const createPlan1Ix = await getCreatePlanOverlayInstructionAsync({
    owner: merchant,
    payer,
    planId: 1n,
    mint: mintSigner.address,
    amount: 50_000_000n,
    periodHours: 1n,
    endTs: 0n,
    destinations: [merchant.address],
    pullers: [keeper.address],
    metadataUri: "https://tsix.example/plans/pro.json",
  });
  const setupTrackSig = await sendIxs(rpc, sendAndConfirm, payer, [createFixedIx, createRecurringIx, createPlan1Ix]);

  const [plan1Pda] = await findPlanPda({ owner: merchant.address, planId: 1n });
  const plan1Acct = await fetchPlan(rpc, plan1Pda);
  const subscribe1Ix = await getSubscribeOverlayInstructionAsync({
    subscriber,
    payer,
    merchant: merchant.address,
    planId: 1n,
    tokenMint: mintSigner.address,
    expectedAmount: plan1Acct.data.data.terms.amount,
    expectedCreatedAt: plan1Acct.data.data.terms.createdAt,
    expectedPeriodHours: plan1Acct.data.data.terms.periodHours,
    expectedSubscriptionAuthorityInitId: saAcct.data.initId,
  });
  const sub1Sig = await sendIxs(rpc, sendAndConfirm, payer, [subscribe1Ix]);
  const [sub1Pda] = await findSubscriptionDelegationPda({ planPda: plan1Pda, subscriber: subscriber.address });
  const [fixedPda] = await findFixedDelegationPda({
    subscriptionAuthority: saPda,
    delegator: subscriber.address,
    delegatee: fixedDelegatee.address,
    nonce: fixedNonce,
  });
  const [recurringPda] = await findRecurringDelegationPda({
    subscriptionAuthority: saPda,
    delegator: subscriber.address,
    delegatee: recurringDelegatee.address,
    nonce: recurringNonce,
  });
  console.log(`PASS coexist_on_one_ata: fixed=${fixedPda} recurring=${recurringPda} sub=${sub1Pda} sigs=${setupTrackSig},${sub1Sig}`);

  // 3. Fixed delegation: pull 20M pass, over-limit 15M refused, wrong caller refused, immediate revoke
  const fixedPullIx = await getTransferFixedOverlayInstructionAsync({
    delegatee: fixedDelegatee,
    delegator: subscriber.address,
    delegatorAta: subscriberAta,
    receiverAta: fixedDelegateeAta,
    tokenMint: mintSigner.address,
    delegationPda: fixedPda,
    amount: 20_000_000n,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const fixedPullSig = await sendIxs(rpc, sendAndConfirm, payer, [fixedPullIx]);
  assert.equal(await tokenBalance(rpc, fixedDelegateeAta), 20_000_000n);
  console.log(`PASS fixed_pull: amount=20000000 sig=${fixedPullSig}`);

  await expectRefused(
    "fixed_over_limit",
    async () => {
      const ix = await getTransferFixedOverlayInstructionAsync({
        delegatee: fixedDelegatee,
        delegator: subscriber.address,
        delegatorAta: subscriberAta,
        receiverAta: fixedDelegateeAta,
        tokenMint: mintSigner.address,
        delegationPda: fixedPda,
        amount: 15_000_000n,
        tokenProgram: TOKEN_PROGRAM_ADDRESS,
      });
      return sendIxs(rpc, sendAndConfirm, payer, [ix]);
    },
    refusal(300),
  );

  await expectRefused(
    "fixed_unauthorized_caller",
    async () => {
      const ix = await getTransferFixedOverlayInstructionAsync({
        delegatee: rogue,
        delegator: subscriber.address,
        delegatorAta: subscriberAta,
        receiverAta: rogueAta,
        tokenMint: mintSigner.address,
        delegationPda: fixedPda,
        amount: 5_000_000n,
        tokenProgram: TOKEN_PROGRAM_ADDRESS,
      });
      return sendIxs(rpc, sendAndConfirm, payer, [ix]);
    },
    refusal(130),
  );

  const revokeFixedIx = getRevokeDelegationOverlayInstruction({
    authority: subscriber,
    delegationAccount: fixedPda,
    receiver: payer.address,
  });
  const revokeFixedSig = await sendIxs(rpc, sendAndConfirm, payer, [revokeFixedIx]);
  const fixedAfterRevoke = await fetchMaybeFixedDelegation(rpc, fixedPda);
  assert.equal(fixedAfterRevoke.exists, false);
  console.log(`PASS fixed_immediate_revoke: closed=${fixedPda} sig=${revokeFixedSig}`);

  // 4. Recurring delegation (4s period): pull 30M pass, 20M refused in period, advance >= 5s -> reset pass, revoke pass
  const recPull1Ix = await getTransferRecurringOverlayInstructionAsync({
    delegatee: recurringDelegatee,
    delegator: subscriber.address,
    delegatorAta: subscriberAta,
    receiverAta: recurringDelegateeAta,
    tokenMint: mintSigner.address,
    delegationPda: recurringPda,
    amount: 30_000_000n,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const recPull1Sig = await sendIxs(rpc, sendAndConfirm, payer, [recPull1Ix]);
  assert.equal(await tokenBalance(rpc, recurringDelegateeAta), 30_000_000n);
  console.log(`PASS recurring_period1_pull: amount=30000000 sig=${recPull1Sig}`);

  await expectRefused(
    "recurring_period_exhausted",
    async () => {
      const ix = await getTransferRecurringOverlayInstructionAsync({
        delegatee: recurringDelegatee,
        delegator: subscriber.address,
        delegatorAta: subscriberAta,
        receiverAta: recurringDelegateeAta,
        tokenMint: mintSigner.address,
        delegationPda: recurringPda,
        amount: 20_000_000n,
        tokenProgram: TOKEN_PROGRAM_ADDRESS,
      });
      return sendIxs(rpc, sendAndConfirm, payer, [ix]);
    },
    refusal(400),
  );

  const beforeResetTs = await getClockUnixTs(rpc);
  if (isSurfpool) {
    await timeTravelSec(rpcUrl, rpc, beforeResetTs + 6n);
  } else {
    await waitFor(async () => (await getClockUnixTs(rpc)) >= beforeResetTs + 6n, "devnet clock +6s", 30_000);
  }

  const recPull2Ix = await getTransferRecurringOverlayInstructionAsync({
    delegatee: recurringDelegatee,
    delegator: subscriber.address,
    delegatorAta: subscriberAta,
    receiverAta: recurringDelegateeAta,
    tokenMint: mintSigner.address,
    delegationPda: recurringPda,
    amount: 30_000_000n,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const recPull2Sig = await sendIxs(rpc, sendAndConfirm, payer, [recPull2Ix]);
  const recAfterReset = await fetchRecurringDelegation(rpc, recurringPda);
  assert.equal(recAfterReset.data.amountPulledInPeriod, 30_000_000n);
  assert.equal(await tokenBalance(rpc, recurringDelegateeAta), 60_000_000n);
  console.log(`PASS recurring_period_reset_pull: amount=30000000 pulledInNewPeriod=30000000 sig=${recPull2Sig}`);

  const revokeRecIx = getRevokeDelegationOverlayInstruction({
    authority: subscriber,
    delegationAccount: recurringPda,
    receiver: payer.address,
  });
  const revokeRecSig = await sendIxs(rpc, sendAndConfirm, payer, [revokeRecIx]);
  assert.equal((await fetchMaybeRecurringDelegation(rpc, recurringPda)).exists, false);
  console.log(`PASS recurring_immediate_revoke: closed=${recurringPda} sig=${revokeRecSig}`);

  // 5. Plan subscription pull + self-CPI event + puller & destination guards
  const subPull1Ix = await getTransferSubscriptionOverlayInstructionAsync({
    caller: keeper,
    delegator: subscriber.address,
    tokenMint: mintSigner.address,
    subscriptionPda: sub1Pda,
    planPda: plan1Pda,
    amount: 25_000_000n,
    receiverAta: merchantAta,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const subPull1Sig = await sendIxs(rpc, sendAndConfirm, payer, [subPull1Ix]);
  assert.equal(await tokenBalance(rpc, merchantAta), 25_000_000n);

  const txDetails = await rpc
    .getTransaction(subPull1Sig, { maxSupportedTransactionVersion: 0, encoding: "json" })
    .send();
  const innerPrograms = (txDetails.meta?.innerInstructions ?? []).flatMap((group) =>
    group.instructions.map((ix) => txDetails.transaction.message.accountKeys[ix.programIdIndex]),
  );
  assert(
    innerPrograms.includes(SUBSCRIPTIONS_PROGRAM_ADDRESS),
    "Expected self-CPI emit_event inner instruction on TransferSubscription",
  );
  console.log(`PASS plan_pull_and_self_cpi_event: amount=25000000 sig=${subPull1Sig}`);

  await expectRefused(
    "plan_unauthorized_puller",
    async () => {
      const ix = await getTransferSubscriptionOverlayInstructionAsync({
        caller: rogue,
        delegator: subscriber.address,
        tokenMint: mintSigner.address,
        subscriptionPda: sub1Pda,
        planPda: plan1Pda,
        amount: 5_000_000n,
        receiverAta: merchantAta,
        tokenProgram: TOKEN_PROGRAM_ADDRESS,
      });
      return sendIxs(rpc, sendAndConfirm, payer, [ix]);
    },
    refusal(130),
  );

  await expectRefused(
    "plan_unwhitelisted_destination",
    async () => {
      const ix = await getTransferSubscriptionOverlayInstructionAsync({
        caller: keeper,
        delegator: subscriber.address,
        tokenMint: mintSigner.address,
        subscriptionPda: sub1Pda,
        planPda: plan1Pda,
        amount: 5_000_000n,
        receiverAta: rogueAta,
        tokenProgram: TOKEN_PROGRAM_ADDRESS,
      });
      return sendIxs(rpc, sendAndConfirm, payer, [ix]);
    },
    refusal(506),
  );

  // 6A. Unilateral cancelSubscription preserves current billing period until period end
  const cancelSub1Ix = await getCancelSubscriptionOverlayInstructionAsync({
    subscriber,
    planPda: plan1Pda,
    subscriptionPda: sub1Pda,
  });
  const cancelSub1Sig = await sendIxs(rpc, sendAndConfirm, payer, [cancelSub1Ix]);
  const sub1Cancelled = await fetchSubscriptionDelegation(rpc, sub1Pda);
  assert(sub1Cancelled.data.expiresAtTs > 0n);
  console.log(`PASS cancel_subscription_grace_period: expiresAtTs=${sub1Cancelled.data.expiresAtTs} sig=${cancelSub1Sig}`);

  const gracePullIx = await getTransferSubscriptionOverlayInstructionAsync({
    caller: keeper,
    delegator: subscriber.address,
    tokenMint: mintSigner.address,
    subscriptionPda: sub1Pda,
    planPda: plan1Pda,
    amount: 25_000_000n,
    receiverAta: merchantAta,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const gracePullSig = await sendIxs(rpc, sendAndConfirm, payer, [gracePullIx]);
  assert.equal(await tokenBalance(rpc, merchantAta), 50_000_000n);
  console.log(`PASS grace_period_pull_allowed_after_cancel: amount=25000000 sig=${gracePullSig}`);

  await expectRefused(
    "revoke_subscription_before_period_end",
    async () => {
      const ix = getRevokeSubscriptionOverlayInstruction({
        authority: subscriber,
        subscriptionPda: sub1Pda,
        planPda: plan1Pda,
        receiver: payer.address,
      });
      return sendIxs(rpc, sendAndConfirm, payer, [ix]);
    },
    refusal(510),
  );

  if (isSurfpool) {
    await timeTravelSec(rpcUrl, rpc, sub1Cancelled.data.expiresAtTs + 5n);
    await expectRefused(
      "plan_pull_after_cancel_period_end",
      async () => {
        const ix = await getTransferSubscriptionOverlayInstructionAsync({
          caller: keeper,
          delegator: subscriber.address,
          tokenMint: mintSigner.address,
          subscriptionPda: sub1Pda,
          planPda: plan1Pda,
          amount: 10_000_000n,
          receiverAta: merchantAta,
          tokenProgram: TOKEN_PROGRAM_ADDRESS,
        });
        return sendIxs(rpc, sendAndConfirm, payer, [ix]);
      },
      refusal(508),
    );

    const revokeSub1Ix = getRevokeSubscriptionOverlayInstruction({
      authority: subscriber,
      subscriptionPda: sub1Pda,
      planPda: plan1Pda,
      receiver: payer.address,
    });
    const revokeSub1Sig = await sendIxs(rpc, sendAndConfirm, payer, [revokeSub1Ix]);
    assert.equal((await fetchMaybeSubscriptionDelegation(rpc, sub1Pda)).exists, false);
    console.log(`PASS revoke_subscription_after_period_end: closed=${sub1Pda} sig=${revokeSub1Sig}`);
  } else {
    console.log("INFO skipping_1h_period_rollover_on_live_devnet (requires 3600s wait; verified on Surfpool)");
  }

  // 6B. Dual-signed CancelSubscriptionNow expires immediately and unlocks instant revoke
  const createPlan2Ix = await getCreatePlanOverlayInstructionAsync({
    owner: merchant,
    payer,
    planId: 2n,
    mint: mintSigner.address,
    amount: 20_000_000n,
    periodHours: 1n,
    endTs: 0n,
    destinations: [merchant.address],
    pullers: [keeper.address],
    metadataUri: "https://tsix.example/plans/immediate.json",
  });
  await sendIxs(rpc, sendAndConfirm, payer, [createPlan2Ix]);
  const [plan2Pda] = await findPlanPda({ owner: merchant.address, planId: 2n });
  const plan2Acct = await fetchPlan(rpc, plan2Pda);
  await sendIxs(rpc, sendAndConfirm, payer, [
    await getSubscribeOverlayInstructionAsync({
      subscriber,
      payer,
      merchant: merchant.address,
      planId: 2n,
      tokenMint: mintSigner.address,
      expectedAmount: plan2Acct.data.data.terms.amount,
      expectedCreatedAt: plan2Acct.data.data.terms.createdAt,
      expectedPeriodHours: plan2Acct.data.data.terms.periodHours,
      expectedSubscriptionAuthorityInitId: saAcct.data.initId,
    }),
  ]);
  const [sub2Pda] = await findSubscriptionDelegationPda({ planPda: plan2Pda, subscriber: subscriber.address });
  const sub2BeforeCancel = await fetchSubscriptionDelegation(rpc, sub2Pda);

  const cancelNowIx = await getCancelSubscriptionNowOverlayInstructionAsync({
    subscriber,
    merchant,
    planPda: plan2Pda,
    subscriptionPda: sub2Pda,
    expectedCurrentPeriodStartTs: sub2BeforeCancel.data.currentPeriodStartTs,
  });
  const cancelNowSig = await sendIxs(rpc, sendAndConfirm, payer, [cancelNowIx]);
  console.log(`PASS cancel_subscription_now: sig=${cancelNowSig}`);

  await expectRefused(
    "pull_after_cancel_now",
    async () => {
      const ix = await getTransferSubscriptionOverlayInstructionAsync({
        caller: keeper,
        delegator: subscriber.address,
        tokenMint: mintSigner.address,
        subscriptionPda: sub2Pda,
        planPda: plan2Pda,
        amount: 10_000_000n,
        receiverAta: merchantAta,
        tokenProgram: TOKEN_PROGRAM_ADDRESS,
      });
      return sendIxs(rpc, sendAndConfirm, payer, [ix]);
    },
    refusal(508),
  );

  const revokeSub2Sig = await sendIxs(rpc, sendAndConfirm, payer, [
    getRevokeSubscriptionOverlayInstruction({
      authority: subscriber,
      subscriptionPda: sub2Pda,
      planPda: plan2Pda,
      receiver: payer.address,
    }),
  ]);
  assert.equal((await fetchMaybeSubscriptionDelegation(rpc, sub2Pda)).exists, false);
  console.log(`PASS revoke_after_cancel_now: closed=${sub2Pda} sig=${revokeSub2Sig}`);

  // 7. Ownership & foreign delegate overwrite check: SPL Approve overwrites delegate,
  //    keeper pull fails cleanly without corrupting state, revokeSubscriptionAuthority leaves foreign delegate intact.
  await sendIxs(rpc, sendAndConfirm, payer, [
    await getCreatePlanOverlayInstructionAsync({
      owner: merchant,
      payer,
      planId: 3n,
      mint: mintSigner.address,
      amount: 10_000_000n,
      periodHours: 1n,
      endTs: 0n,
      destinations: [merchant.address],
      pullers: [keeper.address],
      metadataUri: "https://tsix.example/plans/delegate.json",
    }),
  ]);
  const [plan3Pda] = await findPlanPda({ owner: merchant.address, planId: 3n });
  const plan3Acct = await fetchPlan(rpc, plan3Pda);
  await sendIxs(rpc, sendAndConfirm, payer, [
    await getSubscribeOverlayInstructionAsync({
      subscriber,
      payer,
      merchant: merchant.address,
      planId: 3n,
      tokenMint: mintSigner.address,
      expectedAmount: plan3Acct.data.data.terms.amount,
      expectedCreatedAt: plan3Acct.data.data.terms.createdAt,
      expectedPeriodHours: plan3Acct.data.data.terms.periodHours,
      expectedSubscriptionAuthorityInitId: saAcct.data.initId,
    }),
  ]);
  const [sub3Pda] = await findSubscriptionDelegationPda({ planPda: plan3Pda, subscriber: subscriber.address });

  const overwriteDelegateSig = await sendIxs(rpc, sendAndConfirm, payer, [
    getApproveInstruction({
      source: subscriberAta,
      delegate: rogue.address,
      owner: subscriber,
      amount: 1_000_000n,
    }),
  ]);
  console.log(`PASS foreign_spl_delegate_overwrite: delegate=${rogue.address} sig=${overwriteDelegateSig}`);

  await expectRefused(
    "pull_after_foreign_delegate_overwrite",
    async () => {
      const ix = await getTransferSubscriptionOverlayInstructionAsync({
        caller: keeper,
        delegator: subscriber.address,
        tokenMint: mintSigner.address,
        subscriptionPda: sub3Pda,
        planPda: plan3Pda,
        amount: 5_000_000n,
        receiverAta: merchantAta,
        tokenProgram: TOKEN_PROGRAM_ADDRESS,
      });
      return sendIxs(rpc, sendAndConfirm, payer, [ix]);
    },
    refusal(4, TOKEN_PROGRAM_ADDRESS),
  );

  const sub3AfterBlocked = await fetchSubscriptionDelegation(rpc, sub3Pda);
  assert.equal(sub3AfterBlocked.data.amountPulledInPeriod, 0n);

  const revokeSaSig = await sendIxs(rpc, sendAndConfirm, payer, [
    await getRevokeSubscriptionAuthorityOverlayInstructionAsync({
      user: subscriber,
      userAta: subscriberAta,
      tokenMint: mintSigner.address,
      tokenProgram: TOKEN_PROGRAM_ADDRESS,
      receiver: payer.address,
    }),
  ]);
  assert.equal((await fetchMaybeSubscriptionAuthority(rpc, saPda)).exists, false);
  const ataAfterSaRevoke = (await rpc.getAccountInfo(subscriberAta, { encoding: "jsonParsed" }).send()).value.data.parsed.info;
  assert.equal(ataAfterSaRevoke.delegate, rogue.address);
  console.log(`PASS revoke_subscription_authority_preserves_foreign_delegate: sig=${revokeSaSig}`);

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
