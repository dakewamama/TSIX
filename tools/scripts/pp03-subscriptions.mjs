// PP-03 on-chain proof: Solana Subscriptions charges a full cycle once and pays
// the keeper fee to a second whitelisted destination.
//
// The instructions are produced by `crates/tsix_subscriptions` through the
// test-only `pp03-encode` binary. The harness forks devnet with Surfpool,
// creates a plan whose per-period amount is invoice + keeper fee, subscribes,
// then checks:
//   - the merchant and keeper shares arrive in one cycle, as one transaction;
//   - a second full collection in the same period is refused (400);
//   - the next period can collect again;
//   - cancellation stops pulls after the grace period (508).
//
// Usage: node tools/scripts/pp03-subscriptions.mjs
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, openSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { assertProgramRefusal } from "../../docs/research/rs-02-refusal.mjs";

const kit = await import(
  pathToFileURL(
    createRequire(new URL("../../apps/capstone-cli/package.json", import.meta.url)).resolve(
      "@solana/kit",
    ),
  ).href
);

const {
  AccountRole,
  address,
  appendTransactionMessageInstructions,
  assertIsFullySignedTransaction,
  compileTransaction,
  createSolanaRpc,
  createSolanaRpcSubscriptions,
  createTransactionMessage,
  generateKeyPairSigner,
  getAddressEncoder,
  getBase64EncodedWireTransaction,
  getProgramDerivedAddress,
  getSignatureFromTransaction,
  pipe,
  sendAndConfirmTransactionFactory,
  setTransactionMessageFeePayerSigner,
  setTransactionMessageLifetimeUsingBlockhash,
  signTransaction,
} = kit;

const repoRoot = join(dirname(fileURLToPath(import.meta.url)), "..", "..");
const RPC_PORT = 18988;
const WS_PORT = 18989;
const RPC_URL = `http://127.0.0.1:${RPC_PORT}`;
const WS_URL = `ws://127.0.0.1:${WS_PORT}`;
const DECIMALS = 6;
const FUNDED = 500_000_000n;
const INVOICE = 50_000_000n;
const KEEPER_FEE = 500_000n;
const TOTAL = INVOICE + KEEPER_FEE;
const PERIOD_HOURS = 1n;

const SUBSCRIPTIONS_PROGRAM = address("De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44");
const TOKEN_PROGRAM = address("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
const ATA_PROGRAM = address("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
const SYSTEM_PROGRAM = address("11111111111111111111111111111111");
const SYSVAR_CLOCK = address("SysvarC1ock11111111111111111111111111111111");

const addressEncoder = getAddressEncoder();

function u64(value) {
  const buffer = Buffer.alloc(8);
  buffer.writeBigUInt64LE(value);
  return buffer;
}

function putAddress(buffer, offset, value) {
  Buffer.from(addressEncoder.encode(value)).copy(buffer, offset);
}

function instruction(programAddress, accounts, data) {
  return { programAddress, accounts, data: new Uint8Array(data) };
}

function createAccountIx(payer, account, lamports, space, owner) {
  const data = Buffer.alloc(52);
  data.writeUInt32LE(0, 0);
  data.writeBigUInt64LE(lamports, 4);
  data.writeBigUInt64LE(space, 12);
  putAddress(data, 20, owner);
  return instruction(SYSTEM_PROGRAM, [
    { address: payer.address, role: AccountRole.WRITABLE_SIGNER },
    { address: account.address, role: AccountRole.WRITABLE_SIGNER },
  ], data);
}

function initializeMint2Ix(mint, authority) {
  const data = Buffer.alloc(35);
  data.writeUInt8(20, 0);
  data.writeUInt8(DECIMALS, 1);
  putAddress(data, 2, authority);
  data.writeUInt8(0, 34);
  return instruction(TOKEN_PROGRAM, [{ address: mint, role: AccountRole.WRITABLE }], data);
}

function createAssociatedTokenIx(payer, ata, owner, mint) {
  return instruction(ATA_PROGRAM, [
    { address: payer.address, role: AccountRole.WRITABLE_SIGNER },
    { address: ata, role: AccountRole.WRITABLE },
    { address: owner, role: AccountRole.READONLY },
    { address: mint, role: AccountRole.READONLY },
    { address: SYSTEM_PROGRAM, role: AccountRole.READONLY },
    { address: TOKEN_PROGRAM, role: AccountRole.READONLY },
  ], Buffer.from([0]));
}

function mintToIx(mint, destination, authority, amount) {
  return instruction(TOKEN_PROGRAM, [
    { address: mint, role: AccountRole.WRITABLE },
    { address: destination, role: AccountRole.WRITABLE },
    { address: authority.address, role: AccountRole.READONLY_SIGNER },
  ], Buffer.concat([Buffer.from([7]), u64(amount)]));
}

function toKitInstruction(encoded) {
  return {
    programAddress: address(encoded.program_id),
    accounts: encoded.accounts.map((account) => ({
      address: address(account.pubkey),
      role: account.is_signer
        ? account.is_writable
          ? AccountRole.WRITABLE_SIGNER
          : AccountRole.READONLY_SIGNER
        : account.is_writable
          ? AccountRole.WRITABLE
          : AccountRole.READONLY,
    })),
    data: new Uint8Array(Buffer.from(encoded.data, "base64")),
  };
}

function buildEncoder() {
  const cargo = process.platform === "win32" ? "cargo.exe" : "cargo";
  const build = spawnSync(
    cargo,
    ["build", "--locked", "-p", "tsix_subscriptions", "--bin", "pp03-encode"],
    { cwd: repoRoot, encoding: "utf8" },
  );
  if (build.status !== 0) {
    throw new Error(`cargo build failed:\n${build.stdout}\n${build.stderr}`);
  }
  const binary = process.platform === "win32" ? "pp03-encode.exe" : "pp03-encode";
  return join(repoRoot, "target", "debug", binary);
}

function runEncoder(binary, input) {
  return spawnSync(binary, [], { input: JSON.stringify(input), encoding: "utf8" });
}

function encode(binary, input) {
  const result = runEncoder(binary, input);
  if (result.status !== 0) {
    throw new Error(`pp03-encode failed for ${input.kind}: ${result.stderr.trim()}`);
  }
  return JSON.parse(result.stdout);
}

function encodeError(binary, input) {
  const result = runEncoder(binary, input);
  assert.notEqual(result.status, 0, `expected pp03-encode to refuse ${input.kind}`);
  return result.stderr.trim();
}

async function rpcJson(method, params = []) {
  const response = await fetch(RPC_URL, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method, params }),
  });
  const body = await response.json();
  if (body.error) throw new Error(`${method}: ${body.error.message}`);
  return body.result;
}

async function waitFor(check, label, timeoutMs = 60_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      if (await check()) return;
    } catch {
      // Retry until the deadline.
    }
    await new Promise((resolve) => setTimeout(resolve, 400));
  }
  throw new Error(`timed out waiting for ${label}`);
}

async function sign(rpc, feePayer, instructions, extraSigners) {
  const { value: latestBlockhash } = await rpc
    .getLatestBlockhash({ commitment: "confirmed" })
    .send();
  const message = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayerSigner(feePayer, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash(latestBlockhash, m),
    (m) => appendTransactionMessageInstructions(instructions, m),
  );
  const compiled = compileTransaction(message);
  const signed = await signTransaction(
    [feePayer.keyPair, ...extraSigners.map((signer) => signer.keyPair)],
    compiled,
  );
  assertIsFullySignedTransaction(signed);
  return { ...signed, lifetimeConstraint: latestBlockhash };
}

async function send(rpc, sendAndConfirm, feePayer, instructions, extraSigners = []) {
  const signed = await sign(rpc, feePayer, instructions, extraSigners);
  const signature = getSignatureFromTransaction(signed);
  await sendAndConfirm(signed, { commitment: "confirmed" });
  return signature;
}

async function expectRefused(rpc, feePayer, instructions, extraSigners, error) {
  const signed = await sign(rpc, feePayer, instructions, extraSigners);
  const { value } = await rpc
    .simulateTransaction(getBase64EncodedWireTransaction(signed), {
      commitment: "confirmed",
      encoding: "base64",
      sigVerify: true,
    })
    .send();
  assertProgramRefusal(value, {
    program: SUBSCRIPTIONS_PROGRAM,
    instructionIndex: 0,
    error,
  });
}

async function tokenAmount(rpc, account) {
  const { value } = await rpc.getTokenAccountBalance(account, { commitment: "confirmed" }).send();
  return BigInt(value.amount);
}

async function accountData(rpc, account) {
  const { value } = await rpc.getAccountInfo(account, { encoding: "base64" }).send();
  assert.ok(value, `account ${account} not found`);
  return Array.isArray(value.data) ? value.data[0] : value.data;
}

async function getClockUnixTs(rpc) {
  const data = await accountData(rpc, SYSVAR_CLOCK);
  const buffer = Buffer.from(data, "base64");
  return buffer.readBigInt64LE(32);
}

async function timeTravelSec(rpc, targetUnixSec) {
  await rpcJson("surfnet_timeTravel", [{ absoluteTimestamp: Number(targetUnixSec) * 1000 }]);
  await waitFor(async () => (await getClockUnixTs(rpc)) >= targetUnixSec, `clock >= ${targetUnixSec}`, 15_000);
}

async function airdrop(rpc, signer, lamports) {
  await rpcJson("requestAirdrop", [signer.address, Number(lamports)]);
  await waitFor(async () => {
    const balance = await rpc.getBalance(signer.address, { commitment: "confirmed" }).send();
    return balance.value >= lamports;
  }, `airdrop ${signer.address}`);
}

async function associatedTokenAddress(owner, mint) {
  return (
    await getProgramDerivedAddress({
      programAddress: ATA_PROGRAM,
      seeds: [
        addressEncoder.encode(owner),
        addressEncoder.encode(TOKEN_PROGRAM),
        addressEncoder.encode(mint),
      ],
    })
  )[0];
}

async function main() {
  const encoder = buildEncoder();
  const workDir = mkdtempSync(join(tmpdir(), "tsix-pp03-"));
  const logPath = join(workDir, "surfpool.log");
  const logFd = openSync(logPath, "a");
  const surfpool = spawn(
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
    { cwd: workDir, stdio: ["ignore", logFd, logFd] },
  );

  const rpc = createSolanaRpc(RPC_URL);
  const rpcSubscriptions = createSolanaRpcSubscriptions(WS_URL);
  const sendAndConfirm = sendAndConfirmTransactionFactory({ rpc, rpcSubscriptions });

  try {
    await waitFor(async () => (await rpcJson("getHealth")) === "ok", "Surfpool startup");
    await waitFor(async () => {
      const account = await rpc.getAccountInfo(SUBSCRIPTIONS_PROGRAM, { encoding: "base64" }).send();
      return account.value?.executable === true;
    }, "forked Solana Subscriptions program");

    const payer = await generateKeyPairSigner();
    const subscriber = await generateKeyPairSigner();
    const merchant = await generateKeyPairSigner();
    const keeper = await generateKeyPairSigner();
    for (const signer of [payer, subscriber, merchant, keeper]) {
      await airdrop(rpc, signer, 10_000_000_000n);
    }

    const mint = await generateKeyPairSigner();
    const mintRent = await rpc.getMinimumBalanceForRentExemption(82n).send();
    const subscriberAta = await associatedTokenAddress(subscriber.address, mint.address);
    const merchantAta = await associatedTokenAddress(merchant.address, mint.address);
    const keeperAta = await associatedTokenAddress(keeper.address, mint.address);

    await send(rpc, sendAndConfirm, payer, [
      createAccountIx(payer, mint, mintRent, 82n, TOKEN_PROGRAM),
      initializeMint2Ix(mint.address, payer.address),
    ], [mint]);
    await send(rpc, sendAndConfirm, payer, [
      createAssociatedTokenIx(payer, subscriberAta, subscriber.address, mint.address),
      createAssociatedTokenIx(payer, merchantAta, merchant.address, mint.address),
      createAssociatedTokenIx(payer, keeperAta, keeper.address, mint.address),
      mintToIx(mint.address, subscriberAta, payer, FUNDED),
    ]);
    assert.equal(await tokenAmount(rpc, subscriberAta), FUNDED);

    const init = encode(encoder, {
      kind: "init_subscription_authority",
      owner: subscriber.address,
      mint: mint.address,
      user_ata: subscriberAta,
    });
    await send(rpc, sendAndConfirm, payer, [toKitInstruction(init.instruction)], [subscriber]);
    const subscriptionAuthority = init.subscription_authority;
    const authority = encode(encoder, {
      kind: "decode_subscription_authority",
      data: await accountData(rpc, subscriptionAuthority),
    });
    assert.equal(authority.user, subscriber.address);
    assert.equal(authority.mint, mint.address);
    console.log(`PASS init_subscription_authority sa=${subscriptionAuthority} init_id=${authority.init_id}`);

    const plan = encode(encoder, {
      kind: "create_plan",
      owner: merchant.address,
      plan_id: 1,
      mint: mint.address,
      invoice_amount: INVOICE.toString(),
      keeper_fee: KEEPER_FEE.toString(),
      period_hours: Number(PERIOD_HOURS),
      merchant_destination: merchant.address,
      keeper_destination: keeper.address,
      keeper_puller: keeper.address,
      metadata_uri: "https://tsix.example/plans/pro",
    });
    await send(rpc, sendAndConfirm, payer, [toKitInstruction(plan.instruction)], [merchant]);
    const planPda = plan.plan_pda;
    const planData = await accountData(rpc, planPda);
    const live = encode(encoder, { kind: "decode_plan", data: planData });
    assert.equal(live.owner, merchant.address);
    assert.equal(live.mint, mint.address);
    assert.equal(live.amount, TOTAL.toString());
    assert.equal(live.period_hours, Number(PERIOD_HOURS));
    console.log(`PASS create_plan plan=${planPda} amount=${live.amount} period_hours=${live.period_hours}`);

    const subscribe = encode(encoder, {
      kind: "subscribe",
      plan_data: planData,
      subscriber: subscriber.address,
      subscription_authority_init_id: authority.init_id,
    });
    await send(rpc, sendAndConfirm, payer, [toKitInstruction(subscribe.instruction)], [subscriber]);
    const subscriptionPda = subscribe.subscription;
    const subscriptionData = await accountData(rpc, subscriptionPda);
    const subscribed = encode(encoder, { kind: "decode_subscription", data: subscriptionData });
    assert.equal(subscribed.amount, TOTAL.toString());
    assert.equal(subscribed.amount_pulled_in_period, "0");
    console.log(`PASS subscribe subscription=${subscriptionPda} period_start=${subscribed.current_period_start_ts}`);

    const pull = (receiverAta, amount) =>
      encode(encoder, {
        kind: "transfer_subscription",
        subscription: subscriptionPda,
        plan: planPda,
        subscription_authority: subscriptionAuthority,
        delegator: subscriber.address,
        delegator_ata: subscriberAta,
        receiver_ata: receiverAta,
        caller: keeper.address,
        mint: mint.address,
        amount: amount.toString(),
      }).instruction;

    const onChainPolicy = async () => ({
      invoice_amount: INVOICE.toString(),
      keeper_fee: KEEPER_FEE.toString(),
      now: Number(await getClockUnixTs(rpc)),
      plan: encode(encoder, { kind: "decode_plan", data: await accountData(rpc, planPda) }),
      subscription: encode(encoder, {
        kind: "decode_subscription",
        data: await accountData(rpc, subscriptionPda),
      }),
    });

    const collectCycle = async () => {
      const cycle = encode(encoder, {
        kind: "pull_cycle",
        ...(await onChainPolicy()),
        subscription_pda: subscriptionPda,
        subscription_authority: subscriptionAuthority,
        delegator: subscriber.address,
        delegator_ata: subscriberAta,
        merchant_ata: merchantAta,
        keeper_ata: keeperAta,
        caller: keeper.address,
      });
      assert.equal(cycle.merchant, INVOICE.toString());
      assert.equal(cycle.keeper, KEEPER_FEE.toString());
      await send(rpc, sendAndConfirm, payer, cycle.instructions.map(toKitInstruction), [keeper]);
    };

    await collectCycle();
    assert.equal(await tokenAmount(rpc, merchantAta), INVOICE);
    assert.equal(await tokenAmount(rpc, keeperAta), KEEPER_FEE);
    assert.equal(await tokenAmount(rpc, subscriberAta), FUNDED - TOTAL);
    console.log(`PASS cycle_one invoice=${INVOICE} keeper_fee=${KEEPER_FEE}`);

    const exhausted = encodeError(encoder, { kind: "pull_plan", ...(await onChainPolicy()) });
    assert.match(exhausted, /already collected/);
    await expectRefused(rpc, payer, [toKitInstruction(pull(merchantAta, INVOICE))], [keeper], 400);
    console.log("REFUSED [PASS] double_collection error=400");

    const subscribedAfter = encode(encoder, {
      kind: "decode_subscription",
      data: await accountData(rpc, subscriptionPda),
    });
    const nextPeriod = BigInt(subscribedAfter.current_period_start_ts) + PERIOD_HOURS * 3600n + 5n;
    const clock = await getClockUnixTs(rpc);
    await timeTravelSec(rpc, nextPeriod > clock ? nextPeriod : clock + 5n);

    await collectCycle();
    assert.equal(await tokenAmount(rpc, merchantAta), INVOICE * 2n);
    assert.equal(await tokenAmount(rpc, keeperAta), KEEPER_FEE * 2n);
    console.log(`PASS cycle_two invoice=${INVOICE * 2n} keeper_fee=${KEEPER_FEE * 2n}`);

    const cancel = encode(encoder, {
      kind: "cancel_subscription",
      subscriber: subscriber.address,
      plan: planPda,
      subscription: subscriptionPda,
    });
    await send(rpc, sendAndConfirm, payer, [toKitInstruction(cancel.instruction)], [subscriber]);
    const cancelled = encode(encoder, {
      kind: "decode_subscription",
      data: await accountData(rpc, subscriptionPda),
    });
    assert.ok(BigInt(cancelled.expires_at_ts) > 0n);
    console.log(`PASS cancel_subscription expires_at_ts=${cancelled.expires_at_ts}`);

    await timeTravelSec(rpc, BigInt(cancelled.expires_at_ts) + 5n);
    await expectRefused(rpc, payer, [toKitInstruction(pull(merchantAta, INVOICE))], [keeper], 508);
    console.log("REFUSED [PASS] pull_after_cancel error=508");

    console.log("ALL CHECKS PASSED");
  } catch (error) {
    const log = readFileSync(logPath, "utf8");
    console.error(`Surfpool log tail:\n${log.split("\n").slice(-40).join("\n")}`);
    throw error;
  } finally {
    surfpool.kill("SIGTERM");
    await new Promise((resolve) => setTimeout(resolve, 300));
    rmSync(workDir, { recursive: true, force: true });
  }
}

await main();
