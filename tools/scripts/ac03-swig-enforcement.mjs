// AC-03 on-chain proof: Swig enforces an agent spending limit and revocation.
//
// The Swig instructions are produced by the Rust adapter in
// services/agent-control/src/swig through the `swig-encode` development binary.
// The harness forks devnet with Surfpool, creates a wallet and a mint, grants an
// agent a token limit, then checks:
//   - a payment inside the limit succeeds;
//   - a payment that would exceed the limit is refused on-chain (3011);
//   - Approve or SetAuthority on the Swig token account is refused (43);
//   - CloseAccount and a transfer of a second mint are refused (3006);
//   - after revocation the next payment is refused on-chain (12).
//
// Usage: node tools/scripts/ac03-swig-enforcement.mjs
import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { mkdtempSync, openSync, readFileSync, rmSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { pathToFileURL } from "node:url";
import { assertProgramRefusal } from "../../docs/research/rs-01-refusal.mjs";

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
const RPC_PORT = 18979;
const WS_PORT = 18980;
const RPC_URL = `http://127.0.0.1:${RPC_PORT}`;
const WS_URL = `ws://127.0.0.1:${WS_PORT}`;
const DECIMALS = 6;
const LIMIT = 100_000_000n;
const FUNDED = 500_000_000n;
const WITHIN_LIMIT = 40_000_000n;
const OVER_LIMIT = 70_000_000n;
const AFTER_REVOKE = 10_000_000n;

const SWIG_PROGRAM = address("swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB");
const TOKEN_PROGRAM = address("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
const ATA_PROGRAM = address("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");
const SYSTEM_PROGRAM = address("11111111111111111111111111111111");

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

function transferCheckedIx(source, mint, destination, authority, amount) {
  return instruction(TOKEN_PROGRAM, [
    { address: source, role: AccountRole.WRITABLE },
    { address: mint, role: AccountRole.READONLY },
    { address: destination, role: AccountRole.WRITABLE },
    { address: authority, role: AccountRole.READONLY },
  ], Buffer.concat([Buffer.from([12]), u64(amount), Buffer.from([DECIMALS])]));
}

function approveIx(source, delegate, owner, amount) {
  return instruction(TOKEN_PROGRAM, [
    { address: source, role: AccountRole.WRITABLE },
    { address: delegate, role: AccountRole.READONLY },
    { address: owner, role: AccountRole.READONLY },
  ], Buffer.concat([Buffer.from([4]), u64(amount)]));
}

function setOwnerIx(account, currentOwner, newOwner) {
  const data = Buffer.alloc(35);
  data.writeUInt8(6, 0);
  data.writeUInt8(2, 1);
  data.writeUInt8(1, 2);
  putAddress(data, 3, newOwner);
  return instruction(TOKEN_PROGRAM, [
    { address: account, role: AccountRole.WRITABLE },
    { address: currentOwner, role: AccountRole.READONLY },
  ], data);
}

function closeAccountIx(account, destination, owner) {
  return instruction(TOKEN_PROGRAM, [
    { address: account, role: AccountRole.WRITABLE },
    { address: destination, role: AccountRole.WRITABLE },
    { address: owner, role: AccountRole.READONLY },
  ], Buffer.from([9]));
}

function toEncoderInner(kitInstruction) {
  return {
    program: kitInstruction.programAddress,
    accounts: kitInstruction.accounts.map((account) => ({
      pubkey: account.address,
      is_signer: false,
      is_writable: account.role === AccountRole.WRITABLE,
    })),
    data: Buffer.from(kitInstruction.data).toString("base64"),
  };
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
    ["build", "--locked", "-p", "agent-control", "--bin", "swig-encode"],
    { cwd: repoRoot, encoding: "utf8" },
  );
  if (build.status !== 0) {
    throw new Error(`cargo build failed:\n${build.stdout}\n${build.stderr}`);
  }
  const binary = process.platform === "win32" ? "swig-encode.exe" : "swig-encode";
  return join(repoRoot, "target", "debug", binary);
}

function encode(binary, input) {
  const result = spawnSync(binary, [], { input: JSON.stringify(input), encoding: "utf8" });
  if (result.status !== 0) {
    throw new Error(`swig-encode failed for ${input.kind}: ${result.stderr.trim()}`);
  }
  return JSON.parse(result.stdout);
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
  assertProgramRefusal(value, { program: SWIG_PROGRAM, instructionIndex: 0, error });
}

async function tokenAmount(rpc, account) {
  const { value } = await rpc.getTokenAccountBalance(account, { commitment: "confirmed" }).send();
  return BigInt(value.amount);
}

async function main() {
  const encoder = buildEncoder();
  const workDir = mkdtempSync(join(tmpdir(), "tsix-ac03-"));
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
    await waitFor(async () => {
      const health = await rpcJson("getHealth");
      return health === "ok";
    }, "Surfpool startup");
    await waitFor(async () => {
      const account = await rpc.getAccountInfo(SWIG_PROGRAM, { encoding: "base64" }).send();
      return account.value?.executable === true;
    }, "forked Swig program");

    const root = await generateKeyPairSigner();
    const agent = await generateKeyPairSigner();
    const merchant = await generateKeyPairSigner();

    await rpcJson("requestAirdrop", [root.address, 10_000_000_000]);
    await waitFor(async () => {
      const balance = await rpc.getBalance(root.address, { commitment: "confirmed" }).send();
      return balance.value >= 5_000_000_000n;
    }, "payer airdrop");

    const mint = await generateKeyPairSigner();
    const mintRent = await rpc.getMinimumBalanceForRentExemption(82n).send();

    const rootAta = (
      await getProgramDerivedAddress({
        programAddress: ATA_PROGRAM,
        seeds: [addressEncoder.encode(root.address), addressEncoder.encode(TOKEN_PROGRAM), addressEncoder.encode(mint.address)],
      })
    )[0];
    const merchantAta = (
      await getProgramDerivedAddress({
        programAddress: ATA_PROGRAM,
        seeds: [addressEncoder.encode(merchant.address), addressEncoder.encode(TOKEN_PROGRAM), addressEncoder.encode(mint.address)],
      })
    )[0];

    await send(rpc, sendAndConfirm, root, [
      createAccountIx(root, mint, mintRent, 82n, TOKEN_PROGRAM),
      initializeMint2Ix(mint.address, root.address),
    ], [mint]);
    await send(rpc, sendAndConfirm, root, [
      createAssociatedTokenIx(root, rootAta, root.address, mint.address),
      createAssociatedTokenIx(root, merchantAta, merchant.address, mint.address),
      mintToIx(mint.address, rootAta, root, FUNDED),
    ]);

    const id = Array.from({ length: 32 }, () => Math.floor(Math.random() * 256));
    const walletId = Buffer.from(id).toString("hex");
    const create = toKitInstruction(
      encode(encoder, {
        kind: "create_v1",
        payer: root.address,
        id: walletId,
        authority: root.address,
      }),
    );
    const createSignature = await send(rpc, sendAndConfirm, root, [create]);
    const swig = create.accounts[0].address;
    const wallet = create.accounts[2].address;

    const swigAta = (
      await getProgramDerivedAddress({
        programAddress: ATA_PROGRAM,
        seeds: [addressEncoder.encode(wallet), addressEncoder.encode(TOKEN_PROGRAM), addressEncoder.encode(mint.address)],
      })
    )[0];
    await send(rpc, sendAndConfirm, root, [
      createAssociatedTokenIx(root, swigAta, wallet, mint.address),
      mintToIx(mint.address, swigAta, root, FUNDED),
    ]);
    assert.equal(await tokenAmount(rpc, swigAta), FUNDED);

    const ataOf = async (owner, mintAddress) =>
      (
        await getProgramDerivedAddress({
          programAddress: ATA_PROGRAM,
          seeds: [addressEncoder.encode(owner), addressEncoder.encode(TOKEN_PROGRAM), addressEncoder.encode(mintAddress)],
        })
      )[0];
    const otherMint = await generateKeyPairSigner();
    const emptyMint = await generateKeyPairSigner();
    const swigOtherAta = await ataOf(wallet, otherMint.address);
    const merchantOtherAta = await ataOf(merchant.address, otherMint.address);
    const swigEmptyAta = await ataOf(wallet, emptyMint.address);
    await send(rpc, sendAndConfirm, root, [
      createAccountIx(root, otherMint, mintRent, 82n, TOKEN_PROGRAM),
      initializeMint2Ix(otherMint.address, root.address),
      createAccountIx(root, emptyMint, mintRent, 82n, TOKEN_PROGRAM),
      initializeMint2Ix(emptyMint.address, root.address),
    ], [otherMint, emptyMint]);
    await send(rpc, sendAndConfirm, root, [
      createAssociatedTokenIx(root, swigOtherAta, wallet, otherMint.address),
      createAssociatedTokenIx(root, merchantOtherAta, merchant.address, otherMint.address),
      createAssociatedTokenIx(root, swigEmptyAta, wallet, emptyMint.address),
      mintToIx(otherMint.address, swigOtherAta, root, FUNDED),
    ]);
    assert.equal(await tokenAmount(rpc, swigOtherAta), FUNDED);
    assert.equal(await tokenAmount(rpc, swigEmptyAta), 0n);
    console.log(`ENV swig=${swig} wallet=${wallet} mint=${mint.address} create=${createSignature}`);

    const addAuthority = toKitInstruction(
      encode(encoder, {
        kind: "add_authority_v1",
        swig,
        payer: root.address,
        acting_authority: root.address,
        acting_role_id: 0,
        new_authority: agent.address,
        actions: [
          { kind: "token_limit", mint: mint.address, amount: LIMIT.toString() },
          { kind: "program", program_id: TOKEN_PROGRAM },
        ],
      }),
    );
    const addSignature = await send(rpc, sendAndConfirm, root, [addAuthority]);
    const agentRole = 1;
    console.log(`PASS add_agent_authority role=${agentRole} sig=${addSignature}`);

    const asAgent = (inner) =>
      toKitInstruction(
        encode(encoder, {
          kind: "sign_v2",
          swig,
          wallet,
          authority: agent.address,
          role_id: agentRole,
          inner: [toEncoderInner(inner)],
        }),
      );
    const pay = (amount) =>
      asAgent(transferCheckedIx(swigAta, mint.address, merchantAta, wallet, amount));

    const withinSignature = await send(rpc, sendAndConfirm, root, [pay(WITHIN_LIMIT)], [agent]);
    assert.equal(await tokenAmount(rpc, swigAta), FUNDED - WITHIN_LIMIT);
    assert.equal(await tokenAmount(rpc, merchantAta), WITHIN_LIMIT);
    console.log(`PASS within_limit amount=${WITHIN_LIMIT} sig=${withinSignature}`);

    await expectRefused(rpc, root, [pay(OVER_LIMIT)], [agent], 3011);
    console.log(`REFUSED [PASS] over_limit amount=${OVER_LIMIT} error=3011`);

    // The agent holds Program(TokenProgram), so any SPL Token instruction
    // reaches Swig. Each of these would sidestep the TokenLimit if allowed.
    const bypasses = [
      ["approve_delegate", approveIx(swigAta, agent.address, wallet, FUNDED), 43],
      ["set_owner", setOwnerIx(swigAta, wallet, agent.address), 43],
      ["close_empty_account", closeAccountIx(swigEmptyAta, agent.address, wallet), 3006],
      [
        "second_mint_transfer",
        transferCheckedIx(swigOtherAta, otherMint.address, merchantOtherAta, wallet, WITHIN_LIMIT),
        3006,
      ],
    ];
    for (const [label, inner, error] of bypasses) {
      await expectRefused(rpc, root, [asAgent(inner)], [agent], error);
      console.log(`REFUSED [PASS] ${label} error=${error}`);
    }
    assert.equal(await tokenAmount(rpc, swigAta), FUNDED - WITHIN_LIMIT);
    assert.equal(await tokenAmount(rpc, swigOtherAta), FUNDED);

    const remove = toKitInstruction(
      encode(encoder, {
        kind: "remove_authority_v1",
        swig,
        payer: root.address,
        acting_authority: root.address,
        acting_role_id: 0,
        role_to_remove: agentRole,
      }),
    );
    const removeSignature = await send(rpc, sendAndConfirm, root, [remove]);
    console.log(`PASS revoke_agent role=${agentRole} sig=${removeSignature}`);

    await expectRefused(rpc, root, [pay(AFTER_REVOKE)], [agent], 12);
    console.log(`REFUSED [PASS] revoked_next_transaction amount=${AFTER_REVOKE} error=12`);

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
