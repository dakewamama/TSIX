// Reproducible RS-05 selection gate harness for Kora (solana-foundation/kora v3.0.0).
// Exercises Kora JSON-RPC (getVersion, getConfig, getPayerSigner, getSupportedTokens,
// getBlockhash, estimateTransactionFee, getPaymentInstruction, signTransaction,
// signAndSendTransaction) against Surfpool forked from devnet:
//   1. Gasless SPL Token TransferChecked (user holds 0 SOL, Kora sponsors fee under price.type="free")
//   2. Sign-only flow (signTransaction -> caller verifies dual signatures -> caller broadcasts)
//   3. Gasless Token-2022 TransferChecked (user holds 0 SOL)
//   4. Capstone program tsix_agent_payments (register_agent + execute_payment) with Kora fee payer
//   5. Token-reimbursed fee flow (price.type="margin", estimateTransactionFee + getPaymentInstruction)
//   6. Hardened fee_payer_policy, allowed_programs, max_priority_fee_lamports, sig_verify, and API-key auth refusals
//
// Usage:
//   node docs/research/rs-05-kora.mjs --sdk-dir /tmp/kora-rs05-sdk --kora-bin /tmp/kora-rs05/target/release/kora --url surfpool
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync, mkdtempSync, openSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { pathToFileURL } from "node:url";
import { parseArgs } from "node:util";
import { assertKoraRefusal, resolveLocalRpcUrl } from "./rs-05-refusal.mjs";

const DECIMALS = 6;
const SURFPOOL_RPC_PORT = 18997;
const SURFPOOL_WS_PORT = 18999;
const KORA_PORT_FREE = 18080;
const KORA_PORT_MARGIN = 18081;

const SYSTEM_PROGRAM_ID = "11111111111111111111111111111111";
const COMPUTE_BUDGET_PROGRAM_ID = "ComputeBudget111111111111111111111111111111";
const ASSOCIATED_TOKEN_PROGRAM_ID = "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL";
const MEMO_PROGRAM_ID = "MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr";
const CAPSTONE_PROGRAM_ID = "8eAuGqSPBicEmxYieV8PNNnXLtqeygbdYSVMhX67TLCN";
const CAPSTONE_TEST_MINT = "7vCfh4uS6pr8G5GmoMJ7XXFAhk2KdebGtuJ17pEPSpJ3";

const REGISTER_AGENT_DISC = Uint8Array.from([135, 157, 66, 195, 2, 113, 175, 30]);
const EXECUTE_PAYMENT_DISC = Uint8Array.from([86, 4, 7, 7, 120, 139, 232, 139]);

const { values } = parseArgs({
  options: {
    "sdk-dir": { type: "string", default: process.env.KORA_SDK_DIR || process.cwd() },
    "kora-bin": { type: "string", default: process.env.KORA_BIN || "kora" },
    url: { type: "string", default: "surfpool" },
  },
});

try {
  resolveLocalRpcUrl(values.url);
} catch (err) {
  console.error(err.message);
  process.exit(2);
}

const sdkDir = resolve(values["sdk-dir"]);
if (!existsSync(join(sdkDir, "package.json"))) {
  console.error(
    `Missing package.json in --sdk-dir (${sdkDir}). Install @solana/kora@0.3.0 @solana/kit@8.6.0 @solana-program/token@0.18.0 @solana-program/token-2022@0.20.1 @solana-program/system@0.16.0 in a temp directory first.`,
  );
  process.exit(2);
}

const sdkRequire = createRequire(join(sdkDir, "package.json"));
const loadPkg = (name) => import(pathToFileURL(sdkRequire.resolve(name)).href);

const [kit, systemProg, tokenProg, token2022Prog, koraPkg] = await Promise.all([
  loadPkg("@solana/kit"),
  loadPkg("@solana-program/system"),
  loadPkg("@solana-program/token"),
  loadPkg("@solana-program/token-2022"),
  loadPkg("@solana/kora"),
]);

const {
  AccountRole,
  appendTransactionMessageInstructions,
  compileTransaction,
  createKeyPairSignerFromBytes,
  createNoopSigner,
  createSolanaRpc,
  createSolanaRpcSubscriptions,
  createTransactionMessage,
  generateKeyPair,
  generateKeyPairSigner,
  getAddressCodec,
  getBase58Decoder,
  getBase64Decoder,
  getBase64EncodedWireTransaction,
  getBase64Encoder,
  getProgramDerivedAddress,
  getSignatureFromTransaction,
  getTransactionDecoder,
  getTransactionEncoder,
  partiallySignTransaction,
  pipe,
  sendAndConfirmTransactionFactory,
  setTransactionMessageFeePayerSigner,
  setTransactionMessageLifetimeUsingBlockhash,
  signTransactionMessageWithSigners,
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
  findAssociatedTokenPda: findAta2022,
  getCreateAssociatedTokenInstruction: getCreateAta2022,
  getInitializeMint2Instruction: getInitMint2022,
  getMintSize: getMintSize2022,
  getMintToInstruction: getMintTo2022,
  getTransferCheckedInstruction: getTransferChecked2022,
  TOKEN_2022_PROGRAM_ADDRESS,
} = token2022Prog;
const { KoraClient } = koraPkg;

const addressCodec = getAddressCodec();
const base58Decoder = getBase58Decoder();
const base64Encoder = getBase64Encoder();
const base64Decoder = getBase64Decoder();
const txDecoder = getTransactionDecoder();
const txEncoder = getTransactionEncoder();

const addrBytes = (a) => Buffer.from(addressCodec.encode(a));
const u32Le = (v) => {
  const b = Buffer.alloc(4);
  b.writeUInt32LE(Number(v));
  return b;
};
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

async function generateExportableSigner() {
  const { generateKeyPairSync } = await import("node:crypto");
  const pair = generateKeyPairSync("ed25519");
  const pkcs8 = pair.privateKey.export({ format: "der", type: "pkcs8" });
  const spki = pair.publicKey.export({ format: "der", type: "spki" });
  const seed = pkcs8.subarray(pkcs8.length - 32);
  const pub = spki.subarray(spki.length - 32);
  const bytes64 = new Uint8Array(64);
  bytes64.set(seed, 0);
  bytes64.set(pub, 32);
  const signer = await createKeyPairSignerFromBytes(bytes64);
  return { signer, base58Secret: base58Decoder.decode(bytes64) };
}

async function waitFor(fn, label, timeoutMs = 60_000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    try {
      if (await fn()) return;
    } catch {}
    await new Promise((r) => setTimeout(r, 350));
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

async function buildPartiallySignedB64({ feePayerAddress, blockhash, ixs, signers }) {
  const msg = pipe(
    createTransactionMessage({ version: 0 }),
    (m) => setTransactionMessageFeePayerSigner({ address: feePayerAddress }, m),
    (m) =>
      setTransactionMessageLifetimeUsingBlockhash(
        { blockhash, lastValidBlockHeight: BigInt(Number.MAX_SAFE_INTEGER) },
        m,
      ),
    (m) => appendTransactionMessageInstructions(ixs, m),
  );
  const compiled = compileTransaction(msg);
  const tx = signers.length
    ? await partiallySignTransaction(signers.map((s) => s.keyPair), compiled)
    : compiled;
  return getBase64EncodedWireTransaction(tx);
}

function buildComputeUnitPriceIx(microLamports) {
  return {
    programAddress: COMPUTE_BUDGET_PROGRAM_ID,
    accounts: [],
    data: Buffer.concat([Buffer.from([3]), u64Le(microLamports)]),
  };
}

function buildMemoIx(text, signerAddress) {
  return {
    programAddress: MEMO_PROGRAM_ID,
    accounts: [{ address: signerAddress, role: AccountRole.READONLY_SIGNER }],
    data: Buffer.from(text, "utf8"),
  };
}

async function buildRegisterAgentIx(owner, agentAddress) {
  const [registration] = await getProgramDerivedAddress({
    programAddress: CAPSTONE_PROGRAM_ID,
    seeds: [Buffer.from("agent"), addrBytes(owner.address), addrBytes(agentAddress)],
  });
  return {
    registration,
    ix: {
      programAddress: CAPSTONE_PROGRAM_ID,
      accounts: [
        { address: owner.address, role: AccountRole.WRITABLE_SIGNER },
        { address: registration, role: AccountRole.WRITABLE },
        { address: SYSTEM_PROGRAM_ID, role: AccountRole.READONLY },
      ],
      data: Buffer.concat([REGISTER_AGENT_DISC, addrBytes(agentAddress)]),
    },
  };
}

async function buildExecutePaymentIx({
  owner,
  agent,
  mint,
  source,
  destination,
  paymentId,
  merchant,
  amount,
  expiresAt,
}) {
  const [registration] = await getProgramDerivedAddress({
    programAddress: CAPSTONE_PROGRAM_ID,
    seeds: [Buffer.from("agent"), addrBytes(owner.address), addrBytes(agent.address)],
  });
  const [receipt] = await getProgramDerivedAddress({
    programAddress: CAPSTONE_PROGRAM_ID,
    seeds: [Buffer.from("receipt"), addrBytes(owner.address), paymentId],
  });
  return {
    receipt,
    ix: {
      programAddress: CAPSTONE_PROGRAM_ID,
      accounts: [
        { address: owner.address, role: AccountRole.WRITABLE_SIGNER },
        { address: agent.address, role: AccountRole.READONLY_SIGNER },
        { address: registration, role: AccountRole.READONLY },
        { address: receipt, role: AccountRole.WRITABLE },
        { address: mint, role: AccountRole.READONLY },
        { address: source, role: AccountRole.WRITABLE },
        { address: destination, role: AccountRole.WRITABLE },
        { address: TOKEN_PROGRAM_ADDRESS, role: AccountRole.READONLY },
        { address: SYSTEM_PROGRAM_ID, role: AccountRole.READONLY },
      ],
      data: Buffer.concat([
        EXECUTE_PAYMENT_DISC,
        paymentId,
        addrBytes(merchant),
        u64Le(amount),
        i64Le(expiresAt),
      ]),
    },
  };
}

async function tokenBalance(rpc, ata) {
  const res = await rpc.getTokenAccountBalance(ata).send();
  return BigInt(res.value.amount);
}

async function expectKoraRefusal(label, fn, expected) {
  let threw = null;
  try {
    await fn();
  } catch (err) {
    threw = err;
  }
  assert(threw, `${label}: expected refusal from Kora, but call succeeded`);
  assertKoraRefusal(threw, expected);
  console.log(`PASS ${label} [refused]: code=${threw.code ?? threw.httpStatus} msg=${threw.message}`);
}

function writeKoraConfig({
  path,
  priceToml,
  allowedPrograms,
  allowedTokens,
  allowedSplPaidTokens,
  apiKeys = [],
}) {
  const authBlock = apiKeys.length
    ? `api_keys = [${apiKeys.map((k) => `"${k}"`).join(", ")}]\n`
    : "";
  const content = `[kora]
rate_limit = 1000
cors_allow_origins = ["*"]

[kora.auth]
${authBlock}
[kora.lighthouse]
enabled = false
fail_if_transaction_size_overflow = true

[kora.cache]
enabled = false
url = "redis://localhost:6379"
default_ttl = 300
account_ttl = 60
price_ttl = 0

[kora.enabled_methods]
liveness = true
estimate_transaction_fee = true
get_supported_tokens = true
sign_transaction = true
sign_and_send_transaction = true
get_blockhash = true
get_config = true
get_payer_signer = true
get_version = true

[validation]
max_allowed_lamports = 1000000
max_priority_fee_lamports = 50000
max_signatures = 10
price_source = "Mock"
allow_durable_transactions = false
cross_cluster_check = false

allowed_programs = [
${allowedPrograms.map((p) => `  "${p}",`).join("\n")}
]
allowed_tokens = [
${allowedTokens.map((t) => `  "${t}",`).join("\n")}
]
allowed_spl_paid_tokens = [
${allowedSplPaidTokens.map((t) => `  "${t}",`).join("\n")}
]
disallowed_accounts = []

[validation.fee_payer_policy]

[validation.fee_payer_policy.system]
allow_transfer = false
allow_assign = false
allow_create_account = false
allow_allocate = false

[validation.fee_payer_policy.system.nonce]
allow_initialize = false
allow_advance = false
allow_authorize = false
allow_withdraw = false

[validation.fee_payer_policy.spl_token]
allow_transfer = false
allow_burn = false
allow_close_account = false
allow_approve = false
allow_revoke = false
allow_set_authority = false
allow_mint_to = false
allow_initialize_mint = false
allow_initialize_account = false
allow_initialize_multisig = false
allow_freeze_account = false
allow_thaw_account = false
allow_withdraw_excess_lamports = false
allow_unwrap_lamports = false

[validation.fee_payer_policy.token_2022]
allow_transfer = false
allow_burn = false
allow_close_account = false
allow_approve = false
allow_revoke = false
allow_set_authority = false
allow_mint_to = false
allow_initialize_mint = false
allow_initialize_account = false
allow_initialize_multisig = false
allow_freeze_account = false
allow_thaw_account = false
allow_withdraw_excess_lamports = false
allow_unwrap_lamports = false
allow_reallocate = false

[validation.fee_payer_policy.alt]
allow_create = false
allow_extend = false
allow_freeze = false
allow_deactivate = false
allow_close = false

${priceToml}

[validation.token_2022]
transfer_hook_policy = "deny_mutable_for_delayed_signing"
blocked_mint_extensions = []
blocked_account_extensions = []

[metrics]
enabled = false
endpoint = "/metrics"
port = 19090

[metrics.fee_payer_balance]
enabled = false
expiry_seconds = 30

[kora.usage_limit]
enabled = false
cache_url = "redis://redis:6379"
fallback_if_unavailable = false
rules = []

[kora.plugins]
enabled = []

[kora.bundle]
enabled = false
`;
  writeFileSync(path, content, "utf8");
}

async function startKora({ koraBin, rpcUrl, configPath, signersPath, port, env, logPath }) {
  const logFd = openSync(logPath, "a");
  const proc = spawn(
    koraBin,
    [
      "--rpc-url",
      rpcUrl,
      "--config",
      configPath,
      "rpc",
      "start",
      "--port",
      String(port),
      "--signers-config",
      signersPath,
    ],
    {
      env: { ...process.env, ...env },
      stdio: ["ignore", logFd, logFd],
    },
  );
  const koraUrl = `http://127.0.0.1:${port}`;
  let exitErr = null;
  proc.once("exit", (code, signal) => {
    const log = existsSync(logPath) ? readFileSync(logPath, "utf8") : "";
    exitErr = new Error(`kora exited early (code=${code}, signal=${signal}):\n${log}`);
  });
  await waitFor(async () => {
    if (exitErr) return true;
    const r = await fetch(koraUrl, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "liveness" }),
    });
    return r.ok;
  }, `kora server on ${koraUrl}`);
  if (exitErr) throw exitErr;
  return { proc, koraUrl };
}

let surfpoolProc = null;
let koraFreeProc = null;
let koraMarginProc = null;
const workDir = mkdtempSync(join(tmpdir(), "tsix-rs05-kora-"));

try {
  let rpcUrl = values.url;
  if (values.url === "surfpool") {
    rpcUrl = `http://127.0.0.1:${SURFPOOL_RPC_PORT}`;
    const logFd = openSync(join(workDir, "surfpool.log"), "a");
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
        String(SURFPOOL_RPC_PORT),
        "--ws-port",
        String(SURFPOOL_WS_PORT),
      ],
      { cwd: workDir, stdio: ["ignore", logFd, logFd] },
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
  }

  const wsUrl = `ws://127.0.0.1:${SURFPOOL_WS_PORT}`;
  const rpc = createSolanaRpc(rpcUrl);
  const rpcSubscriptions = createSolanaRpcSubscriptions(wsUrl);
  const sendAndConfirm = sendAndConfirmTransactionFactory({ rpc, rpcSubscriptions });

  const { signer: koraSigner, base58Secret: koraSecret } = await generateExportableSigner();
  const funder = await generateKeyPairSigner();
  const user = await generateKeyPairSigner(); // Zero SOL!
  const merchant = await generateKeyPairSigner();
  const owner = await generateKeyPairSigner();
  const agent = await generateKeyPairSigner();

  await rpcJson(rpcUrl, "requestAirdrop", [koraSigner.address, 5_000_000_000]);
  await rpcJson(rpcUrl, "requestAirdrop", [funder.address, 5_000_000_000]);
  await rpcJson(rpcUrl, "requestAirdrop", [owner.address, 1_000_000_000]);
  await waitFor(
    async () =>
      (await rpc.getBalance(koraSigner.address).send()).value >= 5_000_000_000n &&
      (await rpc.getBalance(funder.address).send()).value >= 5_000_000_000n &&
      (await rpc.getBalance(owner.address).send()).value >= 1_000_000_000n,
    "airdrops",
  );
  assert.equal((await rpc.getBalance(user.address).send()).value, 0n, "user starts with 0 SOL");

  // Create classic SPL Token mint + Token-2022 mint + ATAs (funded by funder, NOT user or kora)
  const splMintKp = await generateKeyPairSigner();
  const t22MintKp = await generateKeyPairSigner();
  const [userSplAta] = await findAssociatedTokenPda({
    mint: splMintKp.address,
    owner: user.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const [merchantSplAta] = await findAssociatedTokenPda({
    mint: splMintKp.address,
    owner: merchant.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const [koraSplAta] = await findAssociatedTokenPda({
    mint: splMintKp.address,
    owner: koraSigner.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const [userT22Ata] = await findAta2022({
    mint: t22MintKp.address,
    owner: user.address,
    tokenProgram: TOKEN_2022_PROGRAM_ADDRESS,
  });
  const [merchantT22Ata] = await findAta2022({
    mint: t22MintKp.address,
    owner: merchant.address,
    tokenProgram: TOKEN_2022_PROGRAM_ADDRESS,
  });

  const splMintSpace = BigInt(getMintSize());
  const t22MintSpace = BigInt(getMintSize2022());
  const splMintRent = await rpc.getMinimumBalanceForRentExemption(splMintSpace).send();
  const t22MintRent = await rpc.getMinimumBalanceForRentExemption(t22MintSpace).send();

  await sendIxs(rpc, sendAndConfirm, funder, [
    getCreateAccountInstruction({
      payer: funder,
      newAccount: splMintKp,
      lamports: splMintRent,
      space: splMintSpace,
      programAddress: TOKEN_PROGRAM_ADDRESS,
    }),
    getInitializeMint2Instruction({
      mint: splMintKp.address,
      decimals: DECIMALS,
      mintAuthority: funder.address,
    }),
    getCreateAssociatedTokenInstruction({
      payer: funder,
      ata: userSplAta,
      owner: user.address,
      mint: splMintKp.address,
    }),
    getCreateAssociatedTokenInstruction({
      payer: funder,
      ata: merchantSplAta,
      owner: merchant.address,
      mint: splMintKp.address,
    }),
    getCreateAssociatedTokenInstruction({
      payer: funder,
      ata: koraSplAta,
      owner: koraSigner.address,
      mint: splMintKp.address,
    }),
    getMintToInstruction({
      mint: splMintKp.address,
      token: userSplAta,
      mintAuthority: funder,
      amount: 100_000_000n,
    }),
    getMintToInstruction({
      mint: splMintKp.address,
      token: koraSplAta,
      mintAuthority: funder,
      amount: 50_000_000n,
    }),
    getCreateAccountInstruction({
      payer: funder,
      newAccount: t22MintKp,
      lamports: t22MintRent,
      space: t22MintSpace,
      programAddress: TOKEN_2022_PROGRAM_ADDRESS,
    }),
    getInitMint2022({
      mint: t22MintKp.address,
      decimals: DECIMALS,
      mintAuthority: funder.address,
    }),
    getCreateAta2022({
      payer: funder,
      ata: userT22Ata,
      owner: user.address,
      mint: t22MintKp.address,
    }),
    getCreateAta2022({
      payer: funder,
      ata: merchantT22Ata,
      owner: merchant.address,
      mint: t22MintKp.address,
    }),
    getMintTo2022({
      mint: t22MintKp.address,
      token: userT22Ata,
      mintAuthority: funder,
      amount: 100_000_000n,
    }),
  ]);

  // Provision Capstone TEST_MINT ATAs and balance on Surfpool via surfnet_setTokenAccount
  const [ownerCapAta] = await findAssociatedTokenPda({
    mint: CAPSTONE_TEST_MINT,
    owner: owner.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const [merchantCapAta] = await findAssociatedTokenPda({
    mint: CAPSTONE_TEST_MINT,
    owner: merchant.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  await rpcJson(rpcUrl, "surfnet_setTokenAccount", [
    owner.address,
    CAPSTONE_TEST_MINT,
    { amount: 100_000_000, state: "initialized" },
  ]);
  await rpcJson(rpcUrl, "surfnet_setTokenAccount", [
    merchant.address,
    CAPSTONE_TEST_MINT,
    { amount: 0, state: "initialized" },
  ]);

  const signersPath = join(workDir, "signers.toml");
  writeFileSync(
    signersPath,
    `[signer_pool]\nstrategy = "round_robin"\n\n[[signers]]\nname = "rs05_memory_signer"\ntype = "memory"\nprivate_key_env = "RS05_KORA_SIGNER_KEY"\nweight = 1\n`,
    "utf8",
  );

  const allowedPrograms = [
    SYSTEM_PROGRAM_ID,
    TOKEN_PROGRAM_ADDRESS,
    TOKEN_2022_PROGRAM_ADDRESS,
    ASSOCIATED_TOKEN_PROGRAM_ID,
    COMPUTE_BUDGET_PROGRAM_ID,
    CAPSTONE_PROGRAM_ID,
  ];
  const allowedTokens = [splMintKp.address, t22MintKp.address, CAPSTONE_TEST_MINT];

  const freeConfigPath = join(workDir, "kora-free.toml");
  writeKoraConfig({
    path: freeConfigPath,
    priceToml: `[validation.price]\ntype = "free"`,
    allowedPrograms,
    allowedTokens,
    allowedSplPaidTokens: [],
  });

  const koraFree = await startKora({
    koraBin: values["kora-bin"],
    rpcUrl,
    configPath: freeConfigPath,
    signersPath,
    port: KORA_PORT_FREE,
    env: { RS05_KORA_SIGNER_KEY: koraSecret },
    logPath: join(workDir, "kora-free.log"),
  });
  koraFreeProc = koraFree.proc;
  const koraClient = new KoraClient({ rpcUrl: koraFree.koraUrl });

  const versionRes = await koraClient.getVersion();
  const payerRes = await koraClient.getPayerSigner();
  const configRes = await koraClient.getConfig();
  const tokensRes = await koraClient.getSupportedTokens();
  assert.equal(payerRes.signer_address, koraSigner.address);
  assert.ok(tokensRes.tokens.includes(splMintKp.address));
  console.log(
    `ENV koraVersion=${versionRes.version} koraSigner=${koraSigner.address} splMint=${splMintKp.address} t22Mint=${t22MintKp.address} user=${user.address} merchant=${merchant.address}`,
  );

  // 1. Gasless SPL Token TransferChecked via signAndSendTransaction (user holds 0 SOL)
  const koraLamportsBefore1 = (await rpc.getBalance(koraSigner.address).send()).value;
  const { blockhash: bh1 } = await koraClient.getBlockhash();
  const splTx1 = await buildPartiallySignedB64({
    feePayerAddress: koraSigner.address,
    blockhash: bh1,
    signers: [user],
    ixs: [
      getTransferCheckedInstruction({
        source: userSplAta,
        mint: splMintKp.address,
        destination: merchantSplAta,
        authority: user,
        amount: 25_000_000n,
        decimals: DECIMALS,
      }),
    ],
  });
  const sendRes1 = await koraClient.signAndSendTransaction({
    transaction: splTx1,
    respond_after: "confirmed",
  });
  assert.equal(await tokenBalance(rpc, merchantSplAta), 25_000_000n);
  assert.equal((await rpc.getBalance(user.address).send()).value, 0n);
  const koraLamportsAfter1 = (await rpc.getBalance(koraSigner.address).send()).value;
  assert.equal(koraLamportsBefore1 - koraLamportsAfter1, 10_000n);
  console.log(
    `PASS gasless_spl_sign_and_send: sig=${sendRes1.signature} feePaidByKora=${koraLamportsBefore1 - koraLamportsAfter1} userLamports=0 merchantSpl=25000000`,
  );

  // 2. Sign-only flow (signTransaction -> caller inspects/persists sig -> caller broadcasts)
  const { blockhash: bh2 } = await koraClient.getBlockhash();
  const splTx2 = await buildPartiallySignedB64({
    feePayerAddress: koraSigner.address,
    blockhash: bh2,
    signers: [user],
    ixs: [
      getTransferCheckedInstruction({
        source: userSplAta,
        mint: splMintKp.address,
        destination: merchantSplAta,
        authority: user,
        amount: 10_000_000n,
        decimals: DECIMALS,
      }),
    ],
  });
  const signOnlyRes = await koraClient.signTransaction({
    transaction: splTx2,
  });
  assert.equal(signOnlyRes.lighthouse_assertion_added, false);
  const decodedSigned = txDecoder.decode(base64Encoder.encode(signOnlyRes.signed_transaction));
  const koraSigBytes = decodedSigned.signatures[koraSigner.address];
  assert.ok(koraSigBytes && koraSigBytes.some((b) => b !== 0), "Kora signature missing");
  const broadcastSig = await rpc
    .sendTransaction(signOnlyRes.signed_transaction, { encoding: "base64" })
    .send();
  await waitFor(async () => (await tokenBalance(rpc, merchantSplAta)) === 35_000_000n, "signTransaction broadcast");
  assert.equal((await rpc.getBalance(user.address).send()).value, 0n);
  console.log(
    `PASS sign_only_then_caller_broadcast: sig=${broadcastSig} merchantSpl=35000000 userLamports=0`,
  );

  // 3. Gasless Token-2022 TransferChecked (user holds 0 SOL)
  const { blockhash: bh3 } = await koraClient.getBlockhash();
  const t22Tx = await buildPartiallySignedB64({
    feePayerAddress: koraSigner.address,
    blockhash: bh3,
    signers: [user],
    ixs: [
      getTransferChecked2022({
        source: userT22Ata,
        mint: t22MintKp.address,
        destination: merchantT22Ata,
        authority: user,
        amount: 15_000_000n,
        decimals: DECIMALS,
      }),
    ],
  });
  const t22Res = await koraClient.signAndSendTransaction({
    transaction: t22Tx,
    respond_after: "confirmed",
  });
  assert.equal(await tokenBalance(rpc, merchantT22Ata), 15_000_000n);
  assert.equal((await rpc.getBalance(user.address).send()).value, 0n);
  console.log(
    `PASS gasless_token2022_transfer: sig=${t22Res.signature} merchantT22=15000000 userLamports=0`,
  );

  // 4. TSIX capstone tsix_agent_payments (register_agent + execute_payment) sponsored by Kora
  const { blockhash: bh4 } = await koraClient.getBlockhash();
  const { ix: regIx } = await buildRegisterAgentIx(owner, agent.address);
  const regTx = await buildPartiallySignedB64({
    feePayerAddress: koraSigner.address,
    blockhash: bh4,
    signers: [owner],
    ixs: [regIx],
  });
  const regRes = await koraClient.signAndSendTransaction({
    transaction: regTx,
    respond_after: "confirmed",
  });

  const paymentId = randomBytes(16);
  const { blockhash: bh5 } = await koraClient.getBlockhash();
  const { receipt, ix: payIx } = await buildExecutePaymentIx({
    owner,
    agent,
    mint: CAPSTONE_TEST_MINT,
    source: ownerCapAta,
    destination: merchantCapAta,
    paymentId,
    merchant: merchant.address,
    amount: 5_000_000n,
    expiresAt: BigInt(Math.floor(Date.now() / 1000) + 3600),
  });
  const payTx = await buildPartiallySignedB64({
    feePayerAddress: koraSigner.address,
    blockhash: bh5,
    signers: [owner, agent],
    ixs: [payIx],
  });
  const capRes = await koraClient.signAndSendTransaction({
    transaction: payTx,
    respond_after: "confirmed",
  });
  assert.equal(await tokenBalance(rpc, merchantCapAta), 5_000_000n);
  assert.equal((await rpc.getBalance(agent.address).send()).value, 0n);
  console.log(
    `PASS capstone_tsix_agent_payments: registerSig=${regRes.signature} executeSig=${capRes.signature} receipt=${receipt} agentLamports=0`,
  );

  // 5. Security & Policy Refusal Suite
  const { blockhash: bhRef } = await koraClient.getBlockhash();
  const disallowedProgTx = await buildPartiallySignedB64({
    feePayerAddress: koraSigner.address,
    blockhash: bhRef,
    signers: [user],
    ixs: [buildMemoIx("blocked", user.address)],
  });
  await expectKoraRefusal(
    "disallowed_program_memo",
    () => koraClient.signAndSendTransaction({ transaction: disallowedProgTx }),
    { code: -32000, errorType: "InvalidTransaction", messageIncludes: "not in the allowed list" },
  );

  const koraNoop = createNoopSigner(koraSigner.address);
  const drainSolTx = await buildPartiallySignedB64({
    feePayerAddress: koraSigner.address,
    blockhash: bhRef,
    signers: [],
    ixs: [
      getTransferSolInstruction({
        source: koraNoop,
        destination: funder.address,
        amount: 100_000n,
      }),
    ],
  });
  await expectKoraRefusal(
    "fee_payer_sol_drain",
    () => koraClient.signTransaction({ transaction: drainSolTx }),
    { code: -32000, errorType: "InvalidTransaction", messageIncludes: "System Transfer" },
  );

  const rogueOwner = await generateKeyPairSigner();
  const [rogueAta] = await findAssociatedTokenPda({
    mint: splMintKp.address,
    owner: rogueOwner.address,
    tokenProgram: TOKEN_PROGRAM_ADDRESS,
  });
  const ataCreateTx = await buildPartiallySignedB64({
    feePayerAddress: koraSigner.address,
    blockhash: bhRef,
    signers: [],
    ixs: [
      getCreateAssociatedTokenInstruction({
        payer: koraNoop,
        ata: rogueAta,
        owner: rogueOwner.address,
        mint: splMintKp.address,
      }),
    ],
  });
  await expectKoraRefusal(
    "fee_payer_ata_creation_blocked",
    () => koraClient.signTransaction({ transaction: ataCreateTx }),
    {
      code: -32000,
      errorType: "InvalidTransaction",
      messageIncludes: "Fee payer cannot fund ATA creation",
    },
  );

  const drainSplTx = await buildPartiallySignedB64({
    feePayerAddress: koraSigner.address,
    blockhash: bhRef,
    signers: [],
    ixs: [
      getTransferCheckedInstruction({
        source: koraSplAta,
        mint: splMintKp.address,
        destination: userSplAta,
        authority: koraNoop,
        amount: 1_000_000n,
        decimals: DECIMALS,
      }),
    ],
  });
  await expectKoraRefusal(
    "fee_payer_spl_drain",
    () => koraClient.signTransaction({ transaction: drainSplTx }),
    { code: -32000, errorType: "InvalidTransaction", messageIncludes: "SPL Token" },
  );

  const highPriorityTx = await buildPartiallySignedB64({
    feePayerAddress: koraSigner.address,
    blockhash: bhRef,
    signers: [user],
    ixs: [
      buildComputeUnitPriceIx(1_000_000n), // 200k CUs * 1 lamport/CU = 200k lamports > 50k cap
      getTransferCheckedInstruction({
        source: userSplAta,
        mint: splMintKp.address,
        destination: merchantSplAta,
        authority: user,
        amount: 1_000_000n,
        decimals: DECIMALS,
      }),
    ],
  });
  await expectKoraRefusal(
    "priority_fee_above_cap",
    () => koraClient.signAndSendTransaction({ transaction: highPriorityTx }),
    { code: -32000, errorType: "InvalidTransaction", messageIncludes: "Priority fee" },
  );

  const unsignedUserTx = await buildPartiallySignedB64({
    feePayerAddress: koraSigner.address,
    blockhash: bhRef,
    signers: [], // user did NOT sign!
    ixs: [
      getTransferCheckedInstruction({
        source: userSplAta,
        mint: splMintKp.address,
        destination: merchantSplAta,
        authority: createNoopSigner(user.address),
        amount: 1_000_000n,
        decimals: DECIMALS,
      }),
    ],
  });
  await expectKoraRefusal(
    "missing_user_signature_sign_and_send",
    () => koraClient.signAndSendTransaction({ transaction: unsignedUserTx }),
    { code: -32000, errorType: "InvalidTransaction" },
  );

  // 6. Margin fee reimbursement + API key authentication
  const marginConfigPath = join(workDir, "kora-margin.toml");
  const apiKey = "tsix-rs05-test-key";
  writeKoraConfig({
    path: marginConfigPath,
    priceToml: `[validation.price]\ntype = "margin"\nmargin = 0.1`,
    allowedPrograms,
    allowedTokens,
    allowedSplPaidTokens: [splMintKp.address],
    apiKeys: [apiKey],
  });

  const koraMargin = await startKora({
    koraBin: values["kora-bin"],
    rpcUrl,
    configPath: marginConfigPath,
    signersPath,
    port: KORA_PORT_MARGIN,
    env: { RS05_KORA_SIGNER_KEY: koraSecret },
    logPath: join(workDir, "kora-margin.log"),
  });
  koraMarginProc = koraMargin.proc;

  // Verify HTTP 401 when x-api-key is missing
  const unauthResp = await fetch(koraMargin.koraUrl, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ jsonrpc: "2.0", id: 1, method: "getConfig" }),
  });
  assertKoraRefusal(
    { httpStatus: unauthResp.status, message: "missing x-api-key" },
    { httpStatus: 401 },
  );
  console.log(`PASS auth_missing_api_key [refused]: httpStatus=${unauthResp.status}`);

  const koraMarginClient = new KoraClient({ rpcUrl: koraMargin.koraUrl, apiKey });
  const { blockhash: bh6 } = await koraMarginClient.getBlockhash();
  const baseTransferIx = getTransferCheckedInstruction({
    source: userSplAta,
    mint: splMintKp.address,
    destination: merchantSplAta,
    authority: user,
    amount: 15_000_000n,
    decimals: DECIMALS,
  });
  const unpaidTx = await buildPartiallySignedB64({
    feePayerAddress: koraSigner.address,
    blockhash: bh6,
    signers: [user],
    ixs: [baseTransferIx],
  });

  await expectKoraRefusal(
    "margin_mode_without_fee_payment_ix",
    () => koraMarginClient.signAndSendTransaction({ transaction: unpaidTx }),
    { code: -32000, errorType: "InvalidTransaction", messageIncludes: "Insufficient token payment" },
  );

  const feeEst = await koraMarginClient.estimateTransactionFee({
    transaction: unpaidTx,
    fee_token: splMintKp.address,
  });
  assert.ok(feeEst.fee_in_lamports > 0);
  assert.ok(feeEst.fee_in_token > 0);

  const paymentInfo = await koraMarginClient.getPaymentInstruction({
    transaction: unpaidTx,
    fee_token: splMintKp.address,
    source_wallet: user.address,
  });
  const koraSplBefore = await tokenBalance(rpc, koraSplAta);
  const { blockhash: bh7 } = await koraMarginClient.getBlockhash();
  const paidTx = await buildPartiallySignedB64({
    feePayerAddress: koraSigner.address,
    blockhash: bh7,
    signers: [user],
    ixs: [
      baseTransferIx,
      {
        ...paymentInfo.payment_instruction,
        accounts: paymentInfo.payment_instruction.accounts.map((a) =>
          a.address === user.address ? { ...a, role: AccountRole.READONLY_SIGNER } : a,
        ),
      },
    ],
  });
  const paidRes = await koraMarginClient.signAndSendTransaction({
    transaction: paidTx,
    respond_after: "confirmed",
  });
  const koraSplAfter = await tokenBalance(rpc, koraSplAta);
  assert.equal(await tokenBalance(rpc, merchantSplAta), 50_000_000n);
  assert.equal(koraSplAfter - koraSplBefore, BigInt(feeEst.fee_in_token));
  assert.equal((await rpc.getBalance(user.address).send()).value, 0n);
  console.log(
    `PASS margin_token_reimbursed_tx: sig=${paidRes.signature} feeLamports=${feeEst.fee_in_lamports} feeToken=${feeEst.fee_in_token} koraSplDelta=${koraSplAfter - koraSplBefore} userLamports=0`,
  );

  console.log("ALL RS-05 KORA CHECKS PASSED");
} finally {
  for (const proc of [koraMarginProc, koraFreeProc, surfpoolProc]) {
    if (proc && proc.exitCode === null) proc.kill("SIGTERM");
  }
  rmSync(workDir, { recursive: true, force: true });
}
