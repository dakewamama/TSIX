import test from "node:test";
import assert from "node:assert/strict";
import crypto from "node:crypto";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, "..", "..");

const BASE58_ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
const BASE58_MAP = new Map([...BASE58_ALPHABET].map((ch, i) => [ch, i]));
const BASE_UNIT_PATTERN = /^[1-9][0-9]{0,19}$/;
const SOLANA_ADDRESS_PATTERN = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;
const DELIVERY_ID_PATTERN = /^[a-f0-9]{64}-(confirmed|finalized|reversed)$/;
const REQUEST_AUTH_WINDOW_SECONDS = 300;

function base58Encode(bytes) {
  const digits = [0];
  for (const byte of bytes) {
    let carry = byte;
    for (let i = 0; i < digits.length; i += 1) {
      carry += digits[i] << 8;
      digits[i] = carry % 58;
      carry = (carry / 58) | 0;
    }
    while (carry > 0) {
      digits.push(carry % 58);
      carry = (carry / 58) | 0;
    }
  }
  let leadingZeros = 0;
  for (const byte of bytes) {
    if (byte === 0) leadingZeros += 1;
    else break;
  }
  let out = "1".repeat(leadingZeros);
  for (let i = digits.length - 1; i >= 0; i -= 1) {
    out += BASE58_ALPHABET[digits[i]];
  }
  return out;
}

function base58Decode(input) {
  if (!input || typeof input !== "string") return null;
  const bytes = [0];
  for (const ch of input) {
    const val = BASE58_MAP.get(ch);
    if (val === undefined) return null;
    let carry = val;
    for (let i = 0; i < bytes.length; i += 1) {
      carry += bytes[i] * 58;
      bytes[i] = carry & 0xff;
      carry >>= 8;
    }
    while (carry > 0) {
      bytes.push(carry & 0xff);
      carry >>= 8;
    }
  }
  let leadingZeros = 0;
  for (const ch of input) {
    if (ch === "1") leadingZeros += 1;
    else break;
  }
  const out = Buffer.alloc(leadingZeros + bytes.length);
  for (let i = 0; i < bytes.length; i += 1) {
    out[leadingZeros + i] = bytes[bytes.length - 1 - i];
  }
  return out;
}

function sha256(data) {
  return crypto.createHash("sha256").update(data).digest();
}

function sha256Hex(data) {
  return crypto.createHash("sha256").update(data).digest("hex");
}

function buildAgentSigningMessage(method, target, bodyBuffer, timestamp, nonce) {
  const bodyHash = sha256Hex(bodyBuffer);
  return Buffer.from(
    `tsix-agent-request-v1\n${method}\n${target}\n${bodyHash}\n${timestamp}\n${nonce}`,
    "utf8",
  );
}

function signAgentRequest({ privateKey, method, target, bodyBuffer, timestamp, nonce }) {
  const msg = buildAgentSigningMessage(method, target, bodyBuffer, timestamp, nonce);
  const sig = crypto.sign(null, msg, privateKey);
  return {
    "X-TSIX-Timestamp": String(timestamp),
    "X-TSIX-Nonce": nonce,
    "X-TSIX-Signature": base58Encode(sig),
  };
}

function decodeWhsec(secret) {
  assert.ok(secret.startsWith("whsec_"), "webhook secret must start with whsec_");
  const key = Buffer.from(secret.slice("whsec_".length), "base64");
  assert.ok(key.length >= 24, "webhook secret key must be at least 24 bytes");
  return key;
}

function signStandardWebhook({ secret, webhookId, timestamp, bodyBuffer }) {
  const key = decodeWhsec(secret);
  const mac = crypto
    .createHmac("sha256", key)
    .update(`${webhookId}.${timestamp}.`)
    .update(bodyBuffer)
    .digest("base64");
  return {
    "Webhook-Id": webhookId,
    "Webhook-Timestamp": String(timestamp),
    "Webhook-Signature": `v1,${mac}`,
  };
}

function verifyStandardWebhook({ secret, webhookId, timestamp, signatureHeader, bodyBuffer, nowSec }) {
  if (!DELIVERY_ID_PATTERN.test(webhookId || "")) return false;
  if (!/^[0-9]+$/.test(timestamp || "")) return false;
  const ts = Number.parseInt(timestamp, 10);
  if (Math.abs(nowSec - ts) > REQUEST_AUTH_WINDOW_SECONDS) return false;
  if (!signatureHeader) return false;

  const key = decodeWhsec(secret);
  const expected = crypto
    .createHmac("sha256", key)
    .update(`${webhookId}.${timestamp}.`)
    .update(bodyBuffer)
    .digest();

  for (const part of signatureHeader.trim().split(/\s+/)) {
    if (!part.startsWith("v1,")) continue;
    const provided = Buffer.from(part.slice(3), "base64");
    if (provided.length === expected.length && crypto.timingSafeEqual(provided, expected)) {
      return true;
    }
  }
  return false;
}

async function readBody(req) {
  const chunks = [];
  for await (const chunk of req) {
    chunks.push(chunk);
  }
  return Buffer.concat(chunks);
}

function sendJson(res, status, payload) {
  const body = JSON.stringify(payload);
  res.writeHead(status, {
    "Content-Type": "application/json",
    "Content-Length": Buffer.byteLength(body),
  });
  res.end(body);
}

async function listen(server) {
  await new Promise((resolve, reject) => {
    server.once("error", reject);
    server.listen(0, "127.0.0.1", resolve);
  });
  const addr = server.address();
  return `http://127.0.0.1:${addr.port}`;
}

async function closeServer(server) {
  await new Promise((resolve, reject) => {
    server.close((err) => (err ? reject(err) : resolve()));
  });
}

function startPaymentsCoreHarness({
  merchantToken,
  organizationId,
  chainEventSecret,
  settlementProgramId,
  treasuryAccount,
  feeBps,
}) {
  const intentsById = new Map();
  const intentByReference = new Map();
  const idempotencyRecords = new Map();
  const dedupeRecords = new Map();
  const ledgerBatches = [];

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    const rawBody = await readBody(req);

    if (req.method === "GET" && url.pathname === "/healthz") {
      return sendJson(res, 200, { status: "ok" });
    }

    if (req.method === "POST" && url.pathname === "/v1/payment_intents") {
      if (req.headers.authorization !== `Bearer ${merchantToken}`) {
        return sendJson(res, 401, { code: "unauthorized", message: "Invalid merchant key." });
      }
      const idempotencyKey = req.headers["idempotency-key"];
      if (!idempotencyKey || typeof idempotencyKey !== "string") {
        return sendJson(res, 400, { code: "invalid_request", message: "Idempotency-Key is required." });
      }

      let parsed;
      try {
        parsed = JSON.parse(rawBody.toString("utf8"));
      } catch {
        return sendJson(res, 400, { code: "invalid_request", message: "Malformed JSON." });
      }

      if (
        typeof parsed.amount !== "string" ||
        !BASE_UNIT_PATTERN.test(parsed.amount) ||
        BigInt(parsed.amount) > 18446744073709551615n
      ) {
        return sendJson(res, 422, { code: "invalid_amount", message: "Amount must be integer base units." });
      }
      if (!SOLANA_ADDRESS_PATTERN.test(parsed.asset || "")) {
        return sendJson(res, 422, { code: "invalid_asset", message: "Asset must be a Solana mint address." });
      }
      if (parsed.network !== "solana-devnet" && parsed.network !== "solana-localnet") {
        return sendJson(res, 422, { code: "invalid_network", message: "Network must be devnet or localnet." });
      }
      if (!SOLANA_ADDRESS_PATTERN.test(parsed.destination || "")) {
        return sendJson(res, 422, { code: "invalid_destination", message: "Invalid destination." });
      }
      const expiresAt = Date.parse(parsed.expires_at);
      if (!Number.isFinite(expiresAt) || expiresAt <= Date.now()) {
        return sendJson(res, 422, { code: "invalid_expires_at", message: "expires_at must be in the future." });
      }

      const bodyHash = sha256Hex(rawBody);
      const existing = idempotencyRecords.get(idempotencyKey);
      if (existing) {
        if (existing.bodyHash !== bodyHash) {
          return sendJson(res, 422, { code: "idempotency_key_reused", message: "Body mismatch for key." });
        }
        return sendJson(res, 201, existing.response);
      }

      const intentId = crypto.randomUUID();
      const reference = base58Encode(sha256(`tsix-intent-ref:${intentId}`));
      const record = {
        intent: {
          intent_id: intentId,
          revision: 1,
          organization_id: organizationId,
          amount: parsed.amount,
          asset: parsed.asset,
          network: parsed.network,
          destination: parsed.destination,
          purpose: parsed.purpose,
          expires_at: new Date(expiresAt).toISOString(),
          idempotency_key: idempotencyKey,
          payment_mode: "immediate",
        },
        status: "requires_payment",
        settlement_signature: null,
        settlement: {
          program_id: settlementProgramId,
          reference,
          treasury: treasuryAccount,
          fee_bps: feeBps,
        },
      };

      intentsById.set(intentId, record);
      intentByReference.set(`${parsed.network}:${reference}`, record);
      const response = structuredClone(record);
      idempotencyRecords.set(idempotencyKey, { bodyHash, response });
      return sendJson(res, 201, response);
    }

    const intentMatch = url.pathname.match(/^\/v1\/payment_intents\/([^/]+)$/);
    if (req.method === "GET" && intentMatch) {
      if (req.headers.authorization !== `Bearer ${merchantToken}`) {
        return sendJson(res, 401, { code: "unauthorized", message: "Invalid merchant key." });
      }
      const record = intentsById.get(intentMatch[1]);
      if (!record) {
        return sendJson(res, 404, { code: "payment_intent_not_found", message: "Not found." });
      }
      return sendJson(res, 200, structuredClone(record));
    }

    if (req.method === "POST" && url.pathname === "/internal/chain-events") {
      const webhookId = req.headers["webhook-id"];
      const webhookTimestamp = req.headers["webhook-timestamp"];
      const webhookSignature = req.headers["webhook-signature"];
      const nowSec = Math.floor(Date.now() / 1000);

      const validSig = verifyStandardWebhook({
        secret: chainEventSecret,
        webhookId: typeof webhookId === "string" ? webhookId : "",
        timestamp: typeof webhookTimestamp === "string" ? webhookTimestamp : "",
        signatureHeader: typeof webhookSignature === "string" ? webhookSignature : "",
        bodyBuffer: rawBody,
        nowSec,
      });
      if (!validSig) {
        res.writeHead(401);
        res.end();
        return;
      }

      let delivery;
      try {
        delivery = JSON.parse(rawBody.toString("utf8"));
      } catch {
        res.writeHead(422);
        res.end();
        return;
      }

      const { commitment, event } = delivery;
      if (
        (commitment !== "confirmed" && commitment !== "finalized") ||
        !webhookId.endsWith(`-${commitment}`) ||
        event?.version !== 1 ||
        event?.type !== "payment_executed"
      ) {
        res.writeHead(422);
        res.end();
        return;
      }

      const ixIndex = event.source?.instruction_index ?? 0;
      const dedupeKey = `${event.signature}:${ixIndex}`;
      const payloadDigest = sha256Hex(rawBody);
      const dedupe = dedupeRecords.get(dedupeKey) ?? {
        highest: null,
        confirmedDigest: null,
        finalizedDigest: null,
      };

      if (commitment === "confirmed") {
        if (dedupe.confirmedDigest !== null) {
          if (dedupe.confirmedDigest !== payloadDigest) {
            res.writeHead(409);
            res.end();
            return;
          }
          res.writeHead(204);
          res.end();
          return;
        }
        if (dedupe.highest === "finalized") {
          res.writeHead(204);
          res.end();
          return;
        }
      } else if (commitment === "finalized") {
        if (dedupe.finalizedDigest !== null) {
          if (dedupe.finalizedDigest !== payloadDigest) {
            res.writeHead(409);
            res.end();
            return;
          }
          res.writeHead(204);
          res.end();
          return;
        }
      }

      const record = intentByReference.get(`${event.network}:${event.data?.reference}`);
      if (!record) {
        res.writeHead(404);
        res.end();
        return;
      }

      const gross = BigInt(record.intent.amount);
      const merchantAmount = BigInt(event.data.merchant_amount);
      const treasuryAmount = BigInt(event.data.treasury_amount);
      if (
        event.program !== record.settlement.program_id ||
        event.data.mint !== record.intent.asset ||
        event.data.destination !== record.intent.destination ||
        merchantAmount + treasuryAmount !== gross
      ) {
        res.writeHead(422);
        res.end();
        return;
      }

      if (commitment === "confirmed" || record.status === "requires_payment") {
        if (record.status !== "requires_payment") {
          res.writeHead(409);
          res.end();
          return;
        }
        record.status = "processing";
        record.intent.revision += 1;
        record.settlement_signature = event.signature;
        const entries = [
          { account: "payer_clearing", mint: record.intent.asset, amount: -gross },
          { account: "merchant_pending", mint: record.intent.asset, amount: merchantAmount },
        ];
        if (treasuryAmount > 0n) {
          entries.push({ account: "fees", mint: record.intent.asset, amount: treasuryAmount });
        }
        ledgerBatches.push({
          ref: `payment_intent:${record.intent.intent_id}:confirmed`,
          entries,
        });
      }

      if (commitment === "finalized") {
        if (record.status !== "processing" || record.settlement_signature !== event.signature) {
          res.writeHead(409);
          res.end();
          return;
        }
        record.status = "succeeded";
        record.intent.revision += 1;
        ledgerBatches.push({
          ref: `payment_intent:${record.intent.intent_id}:finalized`,
          entries: [
            { account: "merchant_pending", mint: record.intent.asset, amount: -merchantAmount },
            { account: "merchant_available", mint: record.intent.asset, amount: merchantAmount },
          ],
        });
      }

      if (commitment === "confirmed") {
        dedupe.confirmedDigest = payloadDigest;
        if (!dedupe.highest) dedupe.highest = "confirmed";
      } else {
        dedupe.finalizedDigest = payloadDigest;
        dedupe.highest = "finalized";
      }
      dedupeRecords.set(dedupeKey, dedupe);

      res.writeHead(204);
      res.end();
      return;
    }

    res.writeHead(404);
    res.end();
  });

  return {
    server,
    ledgerBatches,
    async start() {
      return listen(server);
    },
    async stop() {
      await closeServer(server);
    },
  };
}

function startAgentControlHarness({ organizationId, agentId, requestPublicKey, policy }) {
  const usedNonces = new Set();
  const executionStore = new Map();
  let signCount = 0;

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    const rawBody = await readBody(req);

    if (req.method === "GET" && url.pathname === "/healthz") {
      return sendJson(res, 200, { status: "ok" });
    }

    const execPath = `/v1/organizations/${organizationId}/agents/${agentId}/executions`;
    if (req.method === "POST" && url.pathname === execPath) {
      const tsHeader = req.headers["x-tsix-timestamp"];
      const nonceHeader = req.headers["x-tsix-nonce"];
      const sigHeader = req.headers["x-tsix-signature"];

      if (
        typeof tsHeader !== "string" ||
        !/^[1-9][0-9]*$/.test(tsHeader) ||
        typeof nonceHeader !== "string" ||
        nonceHeader.length < 16 ||
        nonceHeader.length > 64 ||
        typeof sigHeader !== "string"
      ) {
        res.writeHead(401);
        res.end();
        return;
      }

      const timestamp = Number.parseInt(tsHeader, 10);
      const nowSec = Math.floor(Date.now() / 1000);
      if (Math.abs(nowSec - timestamp) > REQUEST_AUTH_WINDOW_SECONDS) {
        res.writeHead(401);
        res.end();
        return;
      }

      const sigBytes = base58Decode(sigHeader);
      if (!sigBytes || sigBytes.length !== 64) {
        res.writeHead(401);
        res.end();
        return;
      }

      const target = `${url.pathname}${url.search}`;
      const message = buildAgentSigningMessage(req.method, target, rawBody, timestamp, nonceHeader);
      if (!crypto.verify(null, message, requestPublicKey, sigBytes)) {
        res.writeHead(401);
        res.end();
        return;
      }

      if (usedNonces.has(nonceHeader)) {
        res.writeHead(401);
        res.end();
        return;
      }
      usedNonces.add(nonceHeader);

      const idempotencyKey = req.headers["idempotency-key"];
      if (typeof idempotencyKey !== "string" || idempotencyKey.length === 0 || idempotencyKey.length > 128) {
        res.writeHead(400);
        res.end();
        return;
      }

      let parsed;
      try {
        parsed = JSON.parse(rawBody.toString("utf8"));
      } catch {
        res.writeHead(400);
        res.end();
        return;
      }

      const { transaction, intent } = parsed;
      if (
        typeof transaction !== "string" ||
        !intent ||
        typeof intent.amount !== "string" ||
        !BASE_UNIT_PATTERN.test(intent.amount)
      ) {
        res.writeHead(400);
        res.end();
        return;
      }

      const payloadHash = sha256Hex(
        Buffer.concat([
          Buffer.from("tsix-execution-payload-v1"),
          Buffer.from(transaction, "base64"),
          Buffer.from(
            JSON.stringify([
              intent.payer,
              intent.source_token_account,
              intent.destination_token_account,
              intent.mint,
              intent.amount,
              intent.decimals,
            ]),
          ),
        ]),
      );

      const slotKey = `${organizationId}:${agentId}:${idempotencyKey}`;
      const existing = executionStore.get(slotKey);
      if (existing) {
        if (existing.payloadHash !== payloadHash) {
          res.writeHead(409);
          res.end();
          return;
        }
        return sendJson(res, 200, existing.receipt);
      }

      const executionId = `exec_${sha256Hex(`tsix-execution-v1:${slotKey}:${payloadHash}`).slice(0, 32)}`;
      const inspectionId = `insp_${sha256Hex(`tsix-inspection-v1:${payloadHash}`).slice(0, 24)}`;

      const amount = BigInt(intent.amount);
      const allowed =
        intent.mint === policy.mint &&
        intent.payer === policy.payer &&
        intent.source_token_account === policy.sourceTokenAccount &&
        amount > 0n &&
        amount <= BigInt(policy.limit);

      if (!allowed) {
        const denied = {
          execution_id: executionId,
          idempotency_key: idempotencyKey,
          outcome: "denied",
          inspection_id: inspectionId,
        };
        executionStore.set(slotKey, { payloadHash, receipt: denied });
        return sendJson(res, 200, denied);
      }

      signCount += 1;
      const sigPart1 = sha256(`tsix-tx-sig-lo:${executionId}:${payloadHash}`);
      const sigPart2 = sha256(`tsix-tx-sig-hi:${executionId}:${payloadHash}`);
      const signature = base58Encode(Buffer.concat([sigPart1, sigPart2]));

      const receipt = {
        execution_id: executionId,
        idempotency_key: idempotencyKey,
        outcome: "submitted",
        signature,
        signer_activity_id: `act_${executionId.slice(5, 21)}`,
        inspection_id: inspectionId,
      };
      executionStore.set(slotKey, { payloadHash, receipt });
      return sendJson(res, 200, receipt);
    }

    res.writeHead(404);
    res.end();
  });

  return {
    server,
    getSignCount() {
      return signCount;
    },
    async start() {
      return listen(server);
    },
    async stop() {
      await closeServer(server);
    },
  };
}

function collectFiles(dir, extension) {
  const results = [];
  for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
    const fullPath = path.join(dir, entry.name);
    if (entry.isDirectory()) {
      if (entry.name === "target" || entry.name === "node_modules") continue;
      results.push(...collectFiles(fullPath, extension));
    } else if (entry.name.endsWith(extension)) {
      results.push(fullPath);
    }
  }
  return results;
}

test("AP-01 Criterion 1: Spec Flow C end-to-end (agent pays a TSIX merchant)", async () => {
  const organizationId = "org_merchant_ap01";
  const agentId = "agent_buyer_01";
  const merchantToken = "sk_test_ap01_merchant_token";
  const chainEventSecret = `whsec_${crypto.randomBytes(32).toString("base64")}`;

  const usdcDevnetMint = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU";
  const merchantDestination = base58Encode(sha256("merchant-usdc-ata"));
  const settlementProgramId = base58Encode(sha256("tsix-payments-program"));
  const treasuryAccount = base58Encode(sha256("tsix-treasury-usdc-ata"));
  const agentPayer = base58Encode(sha256("agent-role-authority"));
  const agentSourceAta = base58Encode(sha256("agent-swig-wallet-usdc-ata"));
  const feeBps = 50; // 0.50%

  const { publicKey: agentRequestPub, privateKey: agentRequestPriv } = crypto.generateKeyPairSync("ed25519");

  const paymentsCore = startPaymentsCoreHarness({
    merchantToken,
    organizationId,
    chainEventSecret,
    settlementProgramId,
    treasuryAccount,
    feeBps,
  });
  const agentControl = startAgentControlHarness({
    organizationId,
    agentId,
    requestPublicKey: agentRequestPub,
    policy: {
      mint: usdcDevnetMint,
      payer: agentPayer,
      sourceTokenAccount: agentSourceAta,
      limit: "10000000",
    },
  });

  const paymentsUrl = await paymentsCore.start();
  const agentControlUrl = await agentControl.start();

  try {
    // 1. Merchant creates a payment intent via POST /v1/payment_intents.
    const createIntentBody = JSON.stringify({
      amount: "2500000",
      asset: usdcDevnetMint,
      network: "solana-devnet",
      destination: merchantDestination,
      purpose: "API usage invoice #81",
      expires_at: new Date(Date.now() + 15 * 60 * 1000).toISOString(),
    });
    const intentIdemKey = "idem-intent-ap01-001";

    const createRes = await fetch(`${paymentsUrl}/v1/payment_intents`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${merchantToken}`,
        "Content-Type": "application/json",
        "Idempotency-Key": intentIdemKey,
      },
      body: createIntentBody,
    });
    assert.equal(createRes.status, 201);
    const created = await createRes.json();
    assert.equal(created.status, "requires_payment");
    assert.equal(created.intent.amount, "2500000");
    assert.equal(created.intent.asset, usdcDevnetMint);
    assert.equal(created.intent.network, "solana-devnet");
    assert.equal(created.intent.destination, merchantDestination);
    assert.equal(created.intent.revision, 1);
    assert.equal(created.settlement.program_id, settlementProgramId);
    assert.ok(SOLANA_ADDRESS_PATTERN.test(created.settlement.reference));

    // Replaying POST /v1/payment_intents with the same Idempotency-Key returns the same intent.
    const replayIntentRes = await fetch(`${paymentsUrl}/v1/payment_intents`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${merchantToken}`,
        "Content-Type": "application/json",
        "Idempotency-Key": intentIdemKey,
      },
      body: createIntentBody,
    });
    assert.equal(replayIntentRes.status, 201);
    const replayedIntent = await replayIntentRes.json();
    assert.equal(replayedIntent.intent.intent_id, created.intent.intent_id);

    // 2. Agent signs an Ed25519 request to Agent Control POST /v1/organizations/{org}/agents/{agent}/executions.
    const execPath = `/v1/organizations/${organizationId}/agents/${agentId}/executions`;
    const execIdemKey = "idem-exec-ap01-001";
    const execBodyBuffer = Buffer.from(
      JSON.stringify({
        transaction: Buffer.from(`unsigned-solana-tx:${created.settlement.reference}:2500000`).toString("base64"),
        intent: {
          payer: agentPayer,
          source_token_account: agentSourceAta,
          destination_token_account: created.intent.destination,
          mint: created.intent.asset,
          amount: created.intent.amount,
          decimals: 6,
        },
      }),
      "utf8",
    );

    const nowSec = Math.floor(Date.now() / 1000);
    const firstNonce = `nonce_ap01_${crypto.randomBytes(8).toString("hex")}`;
    const authHeaders1 = signAgentRequest({
      privateKey: agentRequestPriv,
      method: "POST",
      target: execPath,
      bodyBuffer: execBodyBuffer,
      timestamp: nowSec,
      nonce: firstNonce,
    });

    const execRes = await fetch(`${agentControlUrl}${execPath}`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Idempotency-Key": execIdemKey,
        ...authHeaders1,
      },
      body: execBodyBuffer,
    });
    assert.equal(execRes.status, 200);
    const receipt = await execRes.json();
    assert.equal(receipt.outcome, "submitted");
    assert.equal(receipt.idempotency_key, execIdemKey);
    assert.match(receipt.execution_id, /^exec_[0-9a-f]{32}$/);
    assert.ok(receipt.signature, "execution receipt must include transaction signature");
    assert.equal(base58Decode(receipt.signature)?.length, 64);
    assert.equal(agentControl.getSignCount(), 1);

    // Reusing the exact same nonce must be rejected (replay protection).
    const replayNonceRes = await fetch(`${agentControlUrl}${execPath}`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Idempotency-Key": execIdemKey,
        ...authHeaders1,
      },
      body: execBodyBuffer,
    });
    assert.equal(replayNonceRes.status, 401);

    // Duplicate Idempotency-Key with a fresh nonce returns the exact same signature without re-signing.
    const secondNonce = `nonce_ap01_${crypto.randomBytes(8).toString("hex")}`;
    const authHeaders2 = signAgentRequest({
      privateKey: agentRequestPriv,
      method: "POST",
      target: execPath,
      bodyBuffer: execBodyBuffer,
      timestamp: nowSec,
      nonce: secondNonce,
    });
    const dupExecRes = await fetch(`${agentControlUrl}${execPath}`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Idempotency-Key": execIdemKey,
        ...authHeaders2,
      },
      body: execBodyBuffer,
    });
    assert.equal(dupExecRes.status, 200);
    const dupReceipt = await dupExecRes.json();
    assert.deepEqual(dupReceipt, receipt);
    assert.equal(agentControl.getSignCount(), 1);

    // Reusing the same Idempotency-Key with a different payload must return 409 Conflict.
    const conflictBody = Buffer.from(
      JSON.stringify({
        transaction: Buffer.from(`unsigned-solana-tx:${created.settlement.reference}:9999999`).toString("base64"),
        intent: {
          payer: agentPayer,
          source_token_account: agentSourceAta,
          destination_token_account: created.intent.destination,
          mint: created.intent.asset,
          amount: "9999999",
          decimals: 6,
        },
      }),
      "utf8",
    );
    const conflictNonce = `nonce_ap01_${crypto.randomBytes(8).toString("hex")}`;
    const conflictRes = await fetch(`${agentControlUrl}${execPath}`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Idempotency-Key": execIdemKey,
        ...signAgentRequest({
          privateKey: agentRequestPriv,
          method: "POST",
          target: execPath,
          bodyBuffer: conflictBody,
          timestamp: nowSec,
          nonce: conflictNonce,
        }),
      },
      body: conflictBody,
    });
    assert.equal(conflictRes.status, 409);

    // 3. Signed chain-indexer deliveries advance Payments Core: requires_payment -> processing -> succeeded.
    const gross = BigInt(created.intent.amount);
    const treasuryAmount = (gross * BigInt(feeBps)) / 10000n;
    const merchantAmount = gross - treasuryAmount;
    const executedAt = new Date().toISOString();
    const deliveryKeyHash = sha256Hex(`${receipt.signature}:0`);

    function buildChainDelivery(commitment, slot) {
      const bodyBuffer = Buffer.from(
        JSON.stringify({
          commitment,
          event: {
            type: "payment_executed",
            version: 1,
            network: "solana-devnet",
            program: settlementProgramId,
            signature: receipt.signature,
            slot: String(slot),
            source: {
              kind: "inner_instruction",
              instruction_index: 0,
              inner_index: 0,
            },
            data: {
              intent_pda: base58Encode(sha256(`intent-pda:${created.intent.intent_id}`)),
              merchant_pda: base58Encode(sha256(`merchant-pda:${organizationId}`)),
              mint: usdcDevnetMint,
              destination: merchantDestination,
              treasury: treasuryAccount,
              reference: created.settlement.reference,
              merchant_amount: merchantAmount.toString(),
              treasury_amount: treasuryAmount.toString(),
              executed_at: executedAt,
            },
          },
        }),
        "utf8",
      );
      const webhookId = `${deliveryKeyHash}-${commitment}`;
      const headers = signStandardWebhook({
        secret: chainEventSecret,
        webhookId,
        timestamp: Math.floor(Date.now() / 1000),
        bodyBuffer,
      });
      return { bodyBuffer, headers };
    }

    const confirmedDelivery = buildChainDelivery("confirmed", 310000100);

    // Unsigned or tampered webhook signature must be rejected fail-closed.
    const badSigRes = await fetch(`${paymentsUrl}/internal/chain-events`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        ...confirmedDelivery.headers,
        "Webhook-Signature": "v1,AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=",
      },
      body: confirmedDelivery.bodyBuffer,
    });
    assert.equal(badSigRes.status, 401);

    // Confirmed delivery moves intent from requires_payment -> processing.
    const confirmedRes = await fetch(`${paymentsUrl}/internal/chain-events`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        ...confirmedDelivery.headers,
      },
      body: confirmedDelivery.bodyBuffer,
    });
    assert.equal(confirmedRes.status, 204);

    const processingIntent = await (
      await fetch(`${paymentsUrl}/v1/payment_intents/${created.intent.intent_id}`, {
        headers: { Authorization: `Bearer ${merchantToken}` },
      })
    ).json();
    assert.equal(processingIntent.status, "processing");
    assert.equal(processingIntent.intent.revision, 2);
    assert.equal(processingIntent.settlement_signature, receipt.signature);
    assert.equal(paymentsCore.ledgerBatches.length, 1);

    // Duplicate confirmed delivery has no effect.
    const dupConfirmedRes = await fetch(`${paymentsUrl}/internal/chain-events`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        ...confirmedDelivery.headers,
      },
      body: confirmedDelivery.bodyBuffer,
    });
    assert.equal(dupConfirmedRes.status, 204);
    assert.equal(paymentsCore.ledgerBatches.length, 1);

    // Finalized delivery moves intent from processing -> succeeded.
    const finalizedDelivery = buildChainDelivery("finalized", 310000132);
    const finalizedRes = await fetch(`${paymentsUrl}/internal/chain-events`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        ...finalizedDelivery.headers,
      },
      body: finalizedDelivery.bodyBuffer,
    });
    assert.equal(finalizedRes.status, 204);
    assert.equal(paymentsCore.ledgerBatches.length, 2);

    // Duplicate finalized delivery has no effect.
    const dupFinalizedRes = await fetch(`${paymentsUrl}/internal/chain-events`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        ...finalizedDelivery.headers,
      },
      body: finalizedDelivery.bodyBuffer,
    });
    assert.equal(dupFinalizedRes.status, 204);
    assert.equal(paymentsCore.ledgerBatches.length, 2);

    // Every posted ledger batch must balance to zero in integer base units.
    for (const batch of paymentsCore.ledgerBatches) {
      const sum = batch.entries.reduce((acc, entry) => acc + entry.amount, 0n);
      assert.equal(sum, 0n, `ledger batch ${batch.ref} must balance to zero`);
    }

    // 4. GET /v1/payment_intents/{intent_id} reports succeeded with the exact Agent Control signature.
    const finalRes = await fetch(`${paymentsUrl}/v1/payment_intents/${created.intent.intent_id}`, {
      headers: { Authorization: `Bearer ${merchantToken}` },
    });
    assert.equal(finalRes.status, 200);
    const finalIntent = await finalRes.json();
    assert.equal(finalIntent.status, "succeeded");
    assert.equal(finalIntent.intent.revision, 3);
    assert.equal(finalIntent.settlement_signature, receipt.signature);
  } finally {
    await Promise.all([paymentsCore.stop(), agentControl.stop()]);
  }
});

test("AP-01 Criterion 2: payments-core and agent-control share no database or private internals", () => {
  const compose = fs.readFileSync(path.join(REPO_ROOT, "deploy", "compose.yaml"), "utf8");
  const initSql = fs.readFileSync(
    path.join(REPO_ROOT, "deploy", "postgres", "init", "01-databases.sql"),
    "utf8",
  );
  const flyPayments = fs.readFileSync(
    path.join(REPO_ROOT, "deploy", "fly", "fly.payments-core.toml"),
    "utf8",
  );
  const flyAgents = fs.readFileSync(
    path.join(REPO_ROOT, "deploy", "fly", "fly.agent-control.toml"),
    "utf8",
  );

  // Distinct database URLs and distinct PostgreSQL databases in Compose.
  const paymentsDbMatch = compose.match(/PAYMENTS_CORE_DATABASE_URL:\s*"([^"]+)"/);
  const agentsDbMatch = compose.match(/AGENT_CONTROL_DATABASE_URL:\s*"([^"]+)"/);
  assert.ok(paymentsDbMatch, "compose.yaml must configure PAYMENTS_CORE_DATABASE_URL");
  assert.ok(agentsDbMatch, "compose.yaml must configure AGENT_CONTROL_DATABASE_URL");
  const paymentsDbName = new URL(paymentsDbMatch[1]).pathname.replace(/^\//, "");
  const agentsDbName = new URL(agentsDbMatch[1]).pathname.replace(/^\//, "");
  assert.equal(paymentsDbName, "payments");
  assert.equal(agentsDbName, "agents");
  assert.notEqual(paymentsDbName, agentsDbName);

  // Postgres init creates both separate databases.
  assert.match(initSql, /CREATE DATABASE payments;/);
  assert.match(initSql, /CREATE DATABASE agents;/);

  // Distinct Fly apps and internal ports.
  assert.match(flyPayments, /app\s*=\s*"tsix-payments-core"/);
  assert.match(flyAgents, /app\s*=\s*"tsix-agent-control"/);
  assert.match(flyPayments, /internal_port\s*=\s*8080/);
  assert.match(flyAgents, /internal_port\s*=\s*8081/);

  // Migrations use disjoint schemas.
  const paymentsMigrations = collectFiles(
    path.join(REPO_ROOT, "services", "payments-core", "db", "migrations"),
    ".up.sql",
  )
    .map((f) => fs.readFileSync(f, "utf8"))
    .join("\n");
  const agentMigrations = collectFiles(
    path.join(REPO_ROOT, "services", "agent-control", "migrations"),
    ".sql",
  )
    .map((f) => fs.readFileSync(f, "utf8"))
    .join("\n");

  assert.match(paymentsMigrations, /payments_intents/);
  assert.doesNotMatch(paymentsMigrations, /\bagent_control\b/);
  assert.match(agentMigrations, /agent_control/);
  assert.doesNotMatch(agentMigrations, /\bpayments_intents\b|\bpayments_ledger\b|\bpayments_outbox\b/);

  // Neither service references the other's database URL, schemas, or private internals.
  const paymentsGoFiles = collectFiles(path.join(REPO_ROOT, "services", "payments-core"), ".go");
  assert.ok(paymentsGoFiles.length > 0, "payments-core must have Go source files");
  for (const file of paymentsGoFiles) {
    const content = fs.readFileSync(file, "utf8");
    const rel = path.relative(REPO_ROOT, file);
    assert.doesNotMatch(
      content,
      /AGENT_CONTROL_DATABASE_URL|agent_control\.|services\/agent-control/,
      `${rel} must not reference agent-control database or internals`,
    );
  }

  const agentRsFiles = collectFiles(path.join(REPO_ROOT, "services", "agent-control", "src"), ".rs");
  assert.ok(agentRsFiles.length > 0, "agent-control must have Rust source files");
  for (const file of agentRsFiles) {
    const content = fs.readFileSync(file, "utf8");
    const rel = path.relative(REPO_ROOT, file);
    assert.doesNotMatch(
      content,
      /PAYMENTS_CORE_DATABASE_URL|payments_intents\.|payments_ledger\.|payments_outbox\.|services\/payments-core/,
      `${rel} must not reference payments-core database or internals`,
    );
  }
});
