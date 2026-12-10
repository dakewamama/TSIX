// Reproducible RS-01 selection gate harness for Swig (swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB).
// Tests roles, TokenLimit, TokenRecurringLimit, TokenDestinationLimit, Program allowlists,
// Ed25519Session delegation and expiry, AuthorizationLock probe, and immediate revocation.
//
// Usage:
//   node docs/research/rs-01-swig.mjs --sdk-dir /tmp/swig-rs01-devnet --url surfpool
//   node docs/research/rs-01-swig.mjs --sdk-dir /tmp/swig-rs01-devnet --url devnet --payer /path/to/payer.json
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync, mkdtempSync, openSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { assertProgramRefusal } from "./rs-01-refusal.mjs";

const DECIMALS = 6;
const RPC_PORT = 18999;

const { values } = parseArgs({
  options: {
    "sdk-dir": { type: "string", default: process.env.SWIG_SDK_DIR || process.cwd() },
    url: { type: "string", default: "surfpool" },
    payer: { type: "string" },
    "swig-so": { type: "string" },
  },
});

const sdkDir = resolve(values["sdk-dir"]);
if (!existsSync(join(sdkDir, "package.json"))) {
  console.error(`Missing package.json in --sdk-dir (${sdkDir}). Install @swig-wallet/kit@3.0.0 @solana/kit@2.3.0 @solana-program/token@0.5.1 @solana-program/system@0.7.0 in a temp directory first.`);
  process.exit(2);
}

const sdkRequire = createRequire(join(sdkDir, "package.json"));
const loadPkg = (name) => import(pathToFileURL(sdkRequire.resolve(name)).href);

const [kit, systemProg, tokenProg, swigKit] = await Promise.all([
  loadPkg("@solana/kit"),
  loadPkg("@solana-program/system"),
  loadPkg("@solana-program/token"),
  loadPkg("@swig-wallet/kit"),
]);

const {
  appendTransactionMessageInstructions,
  assertIsFullySignedTransaction,
  compileTransaction,
  createKeyPairSignerFromBytes,
  createSolanaRpc,
  createSolanaRpcSubscriptions,
  createTransactionMessage,
  generateKeyPairSigner,
  getBase64EncodedWireTransaction,
  getSignatureFromTransaction,
  pipe,
  sendAndConfirmTransactionFactory,
  setTransactionMessageFeePayerSigner,
  setTransactionMessageLifetimeUsingBlockhash,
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
  createEd25519SessionAuthorityInfo,
  fetchSwig,
  findSwigPda,
  getAddAuthorityInstructions,
  getAddTokenAuthorizationLockInstructions,
  getCreateSessionInstructions,
  getCreateSwigInstruction,
  getRemoveAuthorityInstructions,
  getSignInstructions,
  getSwigWalletAddress,
} = swigKit;

function wsUrlFor(http) {
  const u = new URL(http);
  u.protocol = u.protocol === "https:" ? "wss:" : "ws:";
  if (u.port) u.port = String(Number(u.port) + 1);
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

async function signIxs(rpc, payer, ixs, extraSigners = []) {
  const { value: latestBlockhash } = await rpc.getLatestBlockhash().send();
  const txMessage = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayerSigner(payer, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(latestBlockhash, m),
    (m) => appendTransactionMessageInstructions(ixs, m),
  );
  const compiled = compileTransaction(txMessage);
  const keyPairs = [payer.keyPair, ...extraSigners.map((s) => s.keyPair)];
  const signedTx = await signTransaction(keyPairs, compiled);
  assertIsFullySignedTransaction(signedTx);
  return { ...signedTx, lifetimeConstraint: latestBlockhash };
}

async function sendIxs(rpc, sendAndConfirm, payer, ixs, extraSigners = []) {
  const signedTx = await signIxs(rpc, payer, ixs, extraSigners);
  const sig = getSignatureFromTransaction(signedTx);
  await sendAndConfirm(signedTx, { commitment: "confirmed" });
  return sig;
}

function extractError(err) {
  const parts = [];
  for (let e = err, i = 0; e && i < 8; e = e.cause, i++) {
    if (e.context?.logs) parts.push(...e.context.logs);
    if (e.context?.code !== undefined) parts.push(`code=${e.context.code}`);
    if (e.message) parts.push(e.message);
  }
  return parts.join(" | ");
}

async function expectRefused(label, error, rpc, payer, ixs, extraSigners) {
  const program = SWIG_PROGRAM_ADDRESS;
  const instructionIndex = ixs.findIndex((instruction) => instruction.programAddress === program);
  assert.notEqual(instructionIndex, -1, `${label}: no Swig instruction`);
  const signedTx = await signIxs(rpc, payer, ixs, extraSigners);
  const { value } = await rpc.simulateTransaction(getBase64EncodedWireTransaction(signedTx), {
    commitment: "confirmed", encoding: "base64", sigVerify: true,
  }).send();
  assertProgramRefusal(value, { program, instructionIndex, error });
  console.log(`REFUSED [PASS] ${label}: ${error}`);
}

async function tokenBalance(rpc, ata) {
  const { value } = await rpc.getTokenAccountBalance(ata, { commitment: "confirmed" }).send();
  return BigInt(value.amount);
}

async function runSuite(rpcUrl, payerKeypairPath) {
  if (/mainnet/i.test(rpcUrl)) throw new Error("mainnet is not allowed");
  const wsUrl = rpcUrl.includes("api.devnet.solana.com")
    ? "wss://api.devnet.solana.com"
    : wsUrlFor(rpcUrl);
  const rpc = createSolanaRpc(rpcUrl);
  const rpcSubscriptions = createSolanaRpcSubscriptions(wsUrl);
  const sendAndConfirm = sendAndConfirmTransactionFactory({ rpc, rpcSubscriptions });

  let payer;
  if (payerKeypairPath) {
    const bytes = Uint8Array.from(JSON.parse(readFileSync(payerKeypairPath, "utf8")));
    payer = await createKeyPairSignerFromBytes(bytes);
  } else {
    payer = await generateKeyPairSigner();
    const airdropSig = await rpc.requestAirdrop(payer.address, 5_000_000_000n).send();
    await waitFor(
      async () => (await rpc.getSignatureStatuses([airdropSig]).send()).value[0]?.confirmationStatus === "confirmed",
      "airdrop",
    );
  }

  const root = payer;
  const agentSpend = await generateKeyPairSigner();
  const agentRecurring = await generateKeyPairSigner();
  const agentDest = await generateKeyPairSigner();
  const sessionRoot = await generateKeyPairSigner();
  const sessionKey = await generateKeyPairSigner();
  const merchantA = await generateKeyPairSigner();
  const merchantB = await generateKeyPairSigner();
  const mintSigner = await generateKeyPairSigner();

  console.log(`Cluster RPC: ${rpcUrl}`);
  console.log(`Swig Program: ${SWIG_PROGRAM_ADDRESS}`);
  console.log(`Root / Payer: ${root.address}`);

  const swigId = crypto.getRandomValues(new Uint8Array(32));
  const swigAddress = await findSwigPda(swigId);
  const createSwigIx = await getCreateSwigInstruction({
    payer: root.address,
    id: swigId,
    authorityInfo: createEd25519AuthorityInfo(root.address),
    actions: Actions.set().all().get(),
  });
  const createSig = await sendIxs(rpc, sendAndConfirm, root, [createSwigIx]);
  let swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
  const walletAddress = await getSwigWalletAddress(swig);
  console.log(`PASS create_swig: swig=${swigAddress} wallet=${walletAddress} sig=${createSig}`);

  await sendIxs(rpc, sendAndConfirm, root, [
    getTransferSolInstruction({ source: root, destination: walletAddress, amount: 10_000_000n }),
  ]);

  const mintSpace = BigInt(getMintSize());
  const mintRent = await rpc.getMinimumBalanceForRentExemption(mintSpace).send();
  const [swigAta] = await findAssociatedTokenPda({
    owner: walletAddress,
    mint: mintSigner.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const [merchantAAta] = await findAssociatedTokenPda({
    owner: merchantA.address,
    mint: mintSigner.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const [merchantBAta] = await findAssociatedTokenPda({
    owner: merchantB.address,
    mint: mintSigner.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });

  await sendIxs(
    rpc,
    sendAndConfirm,
    root,
    [
      getCreateAccountInstruction({
        payer: root,
        newAccount: mintSigner,
        lamports: mintRent,
        space: mintSpace,
        programAddress: TOKEN_PROGRAM_ADDRESS,
      }),
      getInitializeMint2Instruction({
        mint: mintSigner.address,
        decimals: DECIMALS,
        mintAuthority: root.address,
        freezeAuthority: null,
      }),
      getCreateAssociatedTokenInstruction({
        payer: root,
        ata: swigAta,
        owner: walletAddress,
        mint: mintSigner.address,
      }),
      getCreateAssociatedTokenInstruction({
        payer: root,
        ata: merchantAAta,
        owner: merchantA.address,
        mint: mintSigner.address,
      }),
      getCreateAssociatedTokenInstruction({
        payer: root,
        ata: merchantBAta,
        owner: merchantB.address,
        mint: mintSigner.address,
      }),
      getMintToInstruction({
        mint: mintSigner.address,
        token: swigAta,
        mintAuthority: root,
        amount: 1_000_000_000n,
      }),
    ],
    [mintSigner],
  );
  console.log(`PASS setup_mint_and_atas: mint=${mintSigner.address} swigAta=${swigAta}`);

  // 1. TokenLimit (100_000_000) + Program allowlist (TOKEN_PROGRAM_ADDRESS)
  const addRole1Ixs = await getAddAuthorityInstructions(
    swig,
    0,
    createEd25519AuthorityInfo(agentSpend.address),
    Actions.set()
      .tokenLimit({ mint: mintSigner.address, amount: 100_000_000n })
      .programLimit({ programId: TOKEN_PROGRAM_ADDRESS })
      .get(),
    { payer: root.address },
  );
  const addRole1Sig = await sendIxs(rpc, sendAndConfirm, root, addRole1Ixs);
  swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
  const role1 = swig.findRolesByEd25519SignerPk(agentSpend.address)[0];
  assert.ok(role1, "role1 created");
  console.log(`PASS add_role_1: roleId=${role1.id} sig=${addRole1Sig}`);

  const transfer40Ix = getTransferCheckedInstruction({
    source: swigAta,
    mint: mintSigner.address,
    destination: merchantAAta,
    authority: walletAddress,
    amount: 40_000_000n,
    decimals: DECIMALS,
  });
  const sign1Sig = await sendIxs(
    rpc,
    sendAndConfirm,
    root,
    await getSignInstructions(swig, role1.id, [transfer40Ix], false, { payer: root.address }),
    [agentSpend],
  );
  assert.equal(await tokenBalance(rpc, merchantAAta), 40_000_000n);
  console.log(`PASS token_limit_within_cap: transferred=40000000 sig=${sign1Sig}`);

  swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
  const transfer70Ix = getTransferCheckedInstruction({
    source: swigAta,
    mint: mintSigner.address,
    destination: merchantAAta,
    authority: walletAddress,
    amount: 70_000_000n,
    decimals: DECIMALS,
  });
  await expectRefused(
    "token_limit_exceeded",
    3011,
    rpc,
    root,
    await getSignInstructions(swig, role1.id, [transfer70Ix], false, { payer: root.address }),
    [agentSpend],
  );
  assert.equal(await tokenBalance(rpc, merchantAAta), 40_000_000n);

  const solIx = getTransferSolInstruction({ source: walletAddress, destination: merchantA.address, amount: 1_000_000n });
  await expectRefused(
    "program_allowlist_refuses_system_program",
    3006,
    rpc,
    root,
    await getSignInstructions(swig, role1.id, [solIx], false, { payer: root.address }),
    [agentSpend],
  );

  // 2. TokenRecurringLimit (50_000_000 per 8 slots)
  await sendIxs(
    rpc,
    sendAndConfirm,
    root,
    await getAddAuthorityInstructions(
      swig,
      0,
      createEd25519AuthorityInfo(agentRecurring.address),
      Actions.set()
        .tokenRecurringLimit({ mint: mintSigner.address, recurringAmount: 50_000_000n, window: 8n })
        .programLimit({ programId: TOKEN_PROGRAM_ADDRESS })
        .get(),
      { payer: root.address },
    ),
  );
  swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
  const role2 = swig.findRolesByEd25519SignerPk(agentRecurring.address)[0];

  const rec40Ix = getTransferCheckedInstruction({
    source: swigAta,
    mint: mintSigner.address,
    destination: merchantAAta,
    authority: walletAddress,
    amount: 40_000_000n,
    decimals: DECIMALS,
  });
  const rec1Sig = await sendIxs(
    rpc,
    sendAndConfirm,
    root,
    await getSignInstructions(swig, role2.id, [rec40Ix], false, { payer: root.address }),
    [agentRecurring],
  );
  console.log(`PASS recurring_first_spend: roleId=${role2.id} amount=40000000 sig=${rec1Sig}`);

  swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
  const rec20Ix = getTransferCheckedInstruction({
    source: swigAta,
    mint: mintSigner.address,
    destination: merchantAAta,
    authority: walletAddress,
    amount: 20_000_000n,
    decimals: DECIMALS,
  });
  assert.ok((await tokenBalance(rpc, swigAta)) >= 20_000_000n, "The wallet must be able to fund the attempted spend");
  await expectRefused(
    "recurring_window_exhausted",
    "InsufficientFunds",
    rpc,
    root,
    await getSignInstructions(swig, role2.id, [rec20Ix], false, { payer: root.address }),
    [agentRecurring],
  );

  const slotBeforeWait = await rpc.getSlot({ commitment: "confirmed" }).send();
  await waitFor(
    async () => (await rpc.getSlot({ commitment: "confirmed" }).send()) > slotBeforeWait + 9n,
    "recurring slot window",
  );
  const recResetSig = await sendIxs(
    rpc,
    sendAndConfirm,
    root,
    await getSignInstructions(swig, role2.id, [rec40Ix], false, { payer: root.address }),
    [agentRecurring],
  );
  console.log(`PASS recurring_window_reset_spend: roleId=${role2.id} amount=40000000 sig=${recResetSig}`);

  // 3. TokenDestinationLimit (merchantAAta allowed, merchantBAta refused)
  swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
  await sendIxs(
    rpc,
    sendAndConfirm,
    root,
    await getAddAuthorityInstructions(
      swig,
      0,
      createEd25519AuthorityInfo(agentDest.address),
      Actions.set()
        .tokenDestinationLimit({ mint: mintSigner.address, amount: 100_000_000n, destination: merchantAAta })
        .programLimit({ programId: TOKEN_PROGRAM_ADDRESS })
        .get(),
      { payer: root.address },
    ),
  );
  swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
  const role3 = swig.findRolesByEd25519SignerPk(agentDest.address)[0];

  const destAllowedIx = getTransferCheckedInstruction({
    source: swigAta,
    mint: mintSigner.address,
    destination: merchantAAta,
    authority: walletAddress,
    amount: 25_000_000n,
    decimals: DECIMALS,
  });
  const destOkSig = await sendIxs(
    rpc,
    sendAndConfirm,
    root,
    await getSignInstructions(swig, role3.id, [destAllowedIx], false, { payer: root.address }),
    [agentDest],
  );
  console.log(`PASS destination_limit_allowed_merchantA: roleId=${role3.id} sig=${destOkSig}`);

  swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
  const destDisallowedIx = getTransferCheckedInstruction({
    source: swigAta,
    mint: mintSigner.address,
    destination: merchantBAta,
    authority: walletAddress,
    amount: 10_000_000n,
    decimals: DECIMALS,
  });
  await expectRefused(
    "destination_limit_refuses_merchantB",
    3006,
    rpc,
    root,
    await getSignInstructions(swig, role3.id, [destDisallowedIx], false, { payer: root.address }),
    [agentDest],
  );

  // 4. Delegated execution via Ed25519Session
  swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
  await sendIxs(
    rpc,
    sendAndConfirm,
    root,
    await getAddAuthorityInstructions(
      swig,
      0,
      createEd25519SessionAuthorityInfo(sessionRoot.address, 25n),
      Actions.set()
        .tokenLimit({ mint: mintSigner.address, amount: 60_000_000n })
        .programLimit({ programId: TOKEN_PROGRAM_ADDRESS })
        .get(),
      { payer: root.address },
    ),
  );
  swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
  const role4 = swig.roles.find((r) => r.isSessionBased());
  assert.ok(role4, "session role created");
  await sendIxs(
    rpc,
    sendAndConfirm,
    root,
    await getCreateSessionInstructions(swig, role4.id, sessionKey.address, 8n, { payer: root.address }),
    [sessionRoot],
  );
  swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
  const sessionIx = getTransferCheckedInstruction({
    source: swigAta,
    mint: mintSigner.address,
    destination: merchantAAta,
    authority: walletAddress,
    amount: 15_000_000n,
    decimals: DECIMALS,
  });
  const sessSig = await sendIxs(
    rpc,
    sendAndConfirm,
    root,
    await getSignInstructions(swig, role4.id, [sessionIx], false, { payer: root.address }),
    [sessionKey],
  );
  console.log(`PASS session_delegated_execution: roleId=${role4.id} sig=${sessSig}`);

  const sessStartSlot = await rpc.getSlot({ commitment: "confirmed" }).send();
  await waitFor(
    async () => (await rpc.getSlot({ commitment: "confirmed" }).send()) > sessStartSlot + 9n,
    "session expiry",
  );
  await expectRefused(
    "session_expired_refused",
    3014,
    rpc,
    root,
    await getSignInstructions(swig, role4.id, [sessionIx], false, { payer: root.address }),
    [sessionKey],
  );

  // 5. Authorization lock probe (verifies ManageAuthorizationLocks gating on devnet bytecode)
  try {
    swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
    const slotNow = await rpc.getSlot({ commitment: "confirmed" }).send();
    const lockIxs = await getAddTokenAuthorizationLockInstructions(
      swig,
      0,
      {
        assetAccount: swigAta,
        mint: mintSigner.address,
        amount: 10_000_000n,
        expirySlot: slotNow + 50n,
      },
      { payer: root.address },
    );
    const lockSig = await sendIxs(rpc, sendAndConfirm, root, lockIxs);
    console.log(`INFO authorization_lock_supported: sig=${lockSig}`);
  } catch (err) {
    console.log(`INFO authorization_lock_probe_without_ManageAuthorizationLocks: ${extractError(err)}`);
  }

  // 6. Revocation (RemoveAuthorityV1)
  swig = await fetchSwig(rpc, swigAddress, { commitment: "confirmed" });
  const revokeSig = await sendIxs(
    rpc,
    sendAndConfirm,
    root,
    await getRemoveAuthorityInstructions(swig, 0, role1.id, { payer: root.address }),
  );
  console.log(`PASS revoke_role_1: roleId=${role1.id} sig=${revokeSig}`);
  const postRevokeIx = getTransferCheckedInstruction({
    source: swigAta,
    mint: mintSigner.address,
    destination: merchantAAta,
    authority: walletAddress,
    amount: 1_000_000n,
    decimals: DECIMALS,
  });
  await expectRefused(
    "revoked_role_refused_on_next_tx",
    12,
    rpc,
    root,
    await getSignInstructions(swig, role1.id, [postRevokeIx], false, { payer: root.address }),
    [agentSpend],
  );

  console.log("ALL CHECKS PASSED");
}

if (values.url === "surfpool" || values.url === "localnet") {
  const dir = mkdtempSync(join(tmpdir(), "swig-rs01-val-"));
  const logPath = join(dir, "validator.log");
  const proc =
    values.url === "surfpool"
      ? spawn(
          "surfpool",
          [
            "start",
            "--network",
            "devnet",
            "--port",
            String(RPC_PORT),
            "--ws-port",
            String(RPC_PORT + 1),
            "--no-tui",
            "--no-studio",
            "--airdrop-amount",
            "0",
            "--slot-time",
            "250",
          ],
          { cwd: dir, stdio: ["ignore", openSync(logPath, "a"), openSync(logPath, "a")] },
        )
      : spawn(
          "solana-test-validator",
          [
            "--reset",
            "--quiet",
            "--ledger",
            join(dir, "ledger"),
            "--rpc-port",
            String(RPC_PORT),
            "--faucet-port",
            String(RPC_PORT + 2),
            "--upgradeable-program",
            SWIG_PROGRAM_ADDRESS,
            values["swig-so"] ?? "/tmp/swig-rs01-devnet/swig-devnet.so",
            "none",
          ],
          { cwd: dir, stdio: ["ignore", openSync(logPath, "a"), openSync(logPath, "a")] },
        );
  try {
    const url = `http://127.0.0.1:${RPC_PORT}`;
    await waitFor(async () => {
      const r = await fetch(url, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "getHealth" }),
      });
      return (await r.json()).result === "ok";
    }, `${values.url} validator`);
    await runSuite(url, values.payer);
  } finally {
    proc.kill();
    await new Promise((r) => setTimeout(r, 1000));
    rmSync(dir, { recursive: true, force: true, maxRetries: 5, retryDelay: 500 });
  }
} else {
  const url = values.url === "devnet" ? "https://api.devnet.solana.com" : values.url;
  await runSuite(url, values.payer);
}
