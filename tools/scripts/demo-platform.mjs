import crypto from "node:crypto";
import http from "node:http";
import { fileURLToPath } from "node:url";

const BASE58_ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
const BASE58_MAP = new Map([...BASE58_ALPHABET].map((ch, i) => [ch, i]));
const BASE_UNIT_PATTERN = /^[1-9][0-9]{0,19}$/;
const SOLANA_ADDRESS_PATTERN = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;
const DELIVERY_ID_PATTERN = /^[a-f0-9]{64}-(confirmed|finalized|reversed)$/;
const REQUEST_AUTH_WINDOW_SECONDS = 300;
const U64_MAX = 18446744073709551615n;

export const USDC_DEVNET_MINT = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU";
export const TSIX_PAYMENTS_PROGRAM_ID = "9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1";
export const SWIG_PROGRAM_ID = "swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB";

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

function deriveSignature(seed) {
  const lo = sha256(`tsix-sig-lo:${seed}`);
  const hi = sha256(`tsix-sig-hi:${seed}`);
  return base58Encode(Buffer.concat([lo, hi]));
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

function buildApprovalTermsMessage(approvalId, termsHash) {
  return Buffer.from(`tsix-approval-terms-v1\n${approvalId}\n${termsHash}`, "utf8");
}

function computeTermsHash({ organizationId, agentId, mint, destination, amount, network, reference }) {
  return sha256Hex(
    JSON.stringify([organizationId, agentId, mint, destination, amount, network, reference]),
  );
}

function decodeWhsec(secret) {
  if (!secret.startsWith("whsec_")) {
    throw new Error("Webhook secret must start with whsec_");
  }
  const key = Buffer.from(secret.slice("whsec_".length), "base64");
  if (key.length < 24) {
    throw new Error("Webhook secret key must be at least 24 bytes");
  }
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

function isLedgerBatchBalanced(batch) {
  const sumsByMint = new Map();
  for (const entry of batch.entries) {
    const current = sumsByMint.get(entry.mint) ?? 0n;
    sumsByMint.set(entry.mint, current + BigInt(entry.amount));
  }
  for (const sum of sumsByMint.values()) {
    if (sum !== 0n) return false;
  }
  return sumsByMint.size > 0;
}

function startPaymentsCoreServer({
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
  const attemptsByIntent = new Map();
  const attemptById = new Map();
  const dedupeRecords = new Map();
  const ledgerBatches = [];

  function rankCrossMintQuotes(intent, requiredAmount) {
    const candidates = [
      {
        quote_id: `qt_jupv2_${sha256Hex(`${intent.intent_id}:jupv2`).slice(0, 12)}`,
        provider: "JupiterV2",
        rail: "swap",
        input_mint: intent.payer_asset,
        output_mint: intent.asset,
        in_amount: (requiredAmount + 8500n).toString(),
        out_amount: (requiredAmount + 1200n).toString(),
        fee_amount: "3000",
        slippage_buffer: "2500",
        healthy: true,
      },
      {
        quote_id: `qt_under_${sha256Hex(`${intent.intent_id}:under`).slice(0, 12)}`,
        provider: "FallbackSwap",
        rail: "swap",
        input_mint: intent.payer_asset,
        output_mint: intent.asset,
        in_amount: (requiredAmount + 5000n).toString(),
        out_amount: (requiredAmount - 500n).toString(),
        fee_amount: "2000",
        slippage_buffer: "1000",
        healthy: true,
      },
      {
        quote_id: `qt_highfee_${sha256Hex(`${intent.intent_id}:highfee`).slice(0, 12)}`,
        provider: "SecondaryDex",
        rail: "swap",
        input_mint: intent.payer_asset,
        output_mint: intent.asset,
        in_amount: (requiredAmount + 18000n).toString(),
        out_amount: requiredAmount.toString(),
        fee_amount: "12000",
        slippage_buffer: "6000",
        healthy: true,
      },
    ];

    const eligible = candidates.filter(
      (q) => q.healthy && BigInt(q.out_amount) >= requiredAmount,
    );
    eligible.sort((a, b) => {
      const costA = BigInt(a.fee_amount) + BigInt(a.slippage_buffer);
      const costB = BigInt(b.fee_amount) + BigInt(b.slippage_buffer);
      if (costA < costB) return -1;
      if (costA > costB) return 1;
      return a.provider.localeCompare(b.provider);
    });
    return eligible;
  }

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    const rawBody = await readBody(req);

    if (req.method === "GET" && url.pathname === "/healthz") {
      return sendJson(res, 200, { status: "ok", service: "payments-core", database: "payments" });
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
        BigInt(parsed.amount) > U64_MAX
      ) {
        return sendJson(res, 422, { code: "invalid_amount", message: "Amount must be integer base units." });
      }
      if (!SOLANA_ADDRESS_PATTERN.test(parsed.asset || "")) {
        return sendJson(res, 422, { code: "invalid_asset", message: "Asset must be a canonical Solana mint." });
      }
      const payerAsset = parsed.payer_asset ?? parsed.asset;
      if (!SOLANA_ADDRESS_PATTERN.test(payerAsset)) {
        return sendJson(res, 422, { code: "invalid_payer_asset", message: "Payer asset must be a canonical Solana mint." });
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

      const intentId = `pi_${sha256Hex(`tsix-intent:${idempotencyKey}:${bodyHash}`).slice(0, 24)}`;
      const reference = base58Encode(sha256(`tsix-intent-ref:${intentId}`));
      const record = {
        intent: {
          intent_id: intentId,
          revision: 1,
          organization_id: organizationId,
          amount: parsed.amount,
          asset: parsed.asset,
          payer_asset: payerAsset,
          network: parsed.network,
          destination: parsed.destination,
          purpose: parsed.purpose ?? "",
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
      attemptsByIntent.set(intentId, []);
      const response = structuredClone(record);
      idempotencyRecords.set(idempotencyKey, { bodyHash, response });
      return sendJson(res, 201, response);
    }

    const routeMatch = url.pathname.match(/^\/v1\/payment_intents\/([^/]+)\/route$/);
    if (req.method === "POST" && routeMatch) {
      if (req.headers.authorization !== `Bearer ${merchantToken}`) {
        return sendJson(res, 401, { code: "unauthorized", message: "Invalid merchant key." });
      }
      const record = intentsById.get(routeMatch[1]);
      if (!record) {
        return sendJson(res, 404, { code: "payment_intent_not_found", message: "Not found." });
      }
      if (record.status === "succeeded") {
        return sendJson(res, 409, { code: "already_settled", message: "Payment intent is already settled." });
      }

      let parsed = {};
      if (rawBody.length > 0) {
        try {
          parsed = JSON.parse(rawBody.toString("utf8"));
        } catch {
          return sendJson(res, 400, { code: "invalid_request", message: "Malformed JSON." });
        }
      }

      const attempts = attemptsByIntent.get(record.intent.intent_id) ?? [];
      const blockingAttempt = attempts.find(
        (a) => a.status === "unresolved" || a.status === "submitted" || a.status === "provisional",
      );
      if (blockingAttempt) {
        return sendJson(res, 409, {
          code: "failover_blocked",
          message: "Failover blocked by non-terminal or unresolved prior attempt.",
          blocking_attempt_id: blockingAttempt.attempt_id,
          blocking_status: blockingAttempt.status,
        });
      }

      const isCrossMint = record.intent.payer_asset !== record.intent.asset;
      let selectedQuote;
      if (!isCrossMint) {
        selectedQuote = {
          quote_id: `qt_direct_${sha256Hex(`${record.intent.intent_id}:direct:${attempts.length}`).slice(0, 12)}`,
          provider: "DirectSolana",
          rail: "direct",
          input_mint: record.intent.asset,
          output_mint: record.intent.asset,
          in_amount: record.intent.amount,
          out_amount: record.intent.amount,
          fee_amount: "0",
          slippage_buffer: "0",
          healthy: true,
        };
      } else {
        const ranked = rankCrossMintQuotes(record.intent, BigInt(record.intent.amount));
        if (ranked.length === 0) {
          return sendJson(res, 422, { code: "quote_unavailable", message: "No eligible cross-mint route quote." });
        }
        selectedQuote = ranked[0];
      }

      const attemptNumber = attempts.length + 1;
      const attemptId = `att_${sha256Hex(`${record.intent.intent_id}:${attemptNumber}:${selectedQuote.provider}`).slice(0, 16)}`;
      const initialStatus = parsed.simulate_unresolved === true ? "unresolved" : "submitted";
      const signature =
        initialStatus === "submitted"
          ? deriveSignature(`${record.intent.intent_id}:${attemptId}:${selectedQuote.quote_id}`)
          : null;

      const attempt = {
        attempt_id: attemptId,
        intent_id: record.intent.intent_id,
        attempt_number: attemptNumber,
        provider: selectedQuote.provider,
        rail: selectedQuote.rail,
        quote: selectedQuote,
        status: initialStatus,
        signature,
      };
      attempts.push(attempt);
      attemptsByIntent.set(record.intent.intent_id, attempts);
      attemptById.set(attemptId, attempt);
      return sendJson(res, 201, structuredClone(attempt));
    }

    const reconcileMatch = url.pathname.match(/^\/internal\/route-attempts\/([^/]+)\/reconcile$/);
    if (req.method === "POST" && reconcileMatch) {
      if (req.headers.authorization !== `Bearer ${merchantToken}`) {
        return sendJson(res, 401, { code: "unauthorized", message: "Invalid merchant key." });
      }
      const attempt = attemptById.get(reconcileMatch[1]);
      if (!attempt) {
        return sendJson(res, 404, { code: "attempt_not_found", message: "Route attempt not found." });
      }
      let parsed;
      try {
        parsed = JSON.parse(rawBody.toString("utf8"));
      } catch {
        return sendJson(res, 400, { code: "invalid_request", message: "Malformed JSON." });
      }
      if (parsed.resolution !== "failed") {
        return sendJson(res, 422, { code: "invalid_resolution", message: "Only terminal failed resolution is supported." });
      }
      attempt.status = "failed";
      attempt.reconciled_reason = parsed.reason ?? "blockhash_expired_not_landed";
      return sendJson(res, 200, structuredClone(attempt));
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
      return sendJson(res, 200, {
        ...structuredClone(record),
        route_attempts: structuredClone(attemptsByIntent.get(record.intent.intent_id) ?? []),
      });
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
          res.writeHead(dedupe.confirmedDigest === payloadDigest ? 204 : 409);
          res.end();
          return;
        }
        if (dedupe.highest === "finalized") {
          res.writeHead(204);
          res.end();
          return;
        }
      } else if (commitment === "finalized" && dedupe.finalizedDigest !== null) {
        res.writeHead(dedupe.finalizedDigest === payloadDigest ? 204 : 409);
        res.end();
        return;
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
          { account: "payer_clearing", mint: record.intent.asset, amount: (-gross).toString() },
          { account: "merchant_pending", mint: record.intent.asset, amount: merchantAmount.toString() },
        ];
        if (treasuryAmount > 0n) {
          entries.push({ account: "fees", mint: record.intent.asset, amount: treasuryAmount.toString() });
        }
        ledgerBatches.push({
          intent_id: record.intent.intent_id,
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
        const attempts = attemptsByIntent.get(record.intent.intent_id) ?? [];
        const matchedAttempt = attempts.find((a) => a.signature === event.signature);
        if (matchedAttempt) {
          matchedAttempt.status = "finalized";
        }
        ledgerBatches.push({
          intent_id: record.intent.intent_id,
          ref: `payment_intent:${record.intent.intent_id}:finalized`,
          entries: [
            { account: "merchant_pending", mint: record.intent.asset, amount: (-merchantAmount).toString() },
            { account: "merchant_available", mint: record.intent.asset, amount: merchantAmount.toString() },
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
    getLedgerBatchesForIntent(intentId) {
      return ledgerBatches.filter((b) => b.intent_id === intentId);
    },
    getAllLedgerBatches() {
      return ledgerBatches;
    },
    async start() {
      return listen(server);
    },
    async stop() {
      await closeServer(server);
    },
  };
}

function startAgentControlServer({
  organizationId,
  agentId,
  requestPublicKey,
  ownerPublicKey,
  policy,
}) {
  const usedNonces = new Set();
  const executionStore = new Map();
  const approvalsById = new Map();
  let spent = 0n;
  let signCount = 0;
  let baseUrl = "";

  function verifyAgentAuth(req, url, rawBody) {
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
      return false;
    }
    const timestamp = Number.parseInt(tsHeader, 10);
    const nowSec = Math.floor(Date.now() / 1000);
    if (Math.abs(nowSec - timestamp) > REQUEST_AUTH_WINDOW_SECONDS) {
      return false;
    }
    const sigBytes = base58Decode(sigHeader);
    if (!sigBytes || sigBytes.length !== 64) {
      return false;
    }
    const target = `${url.pathname}${url.search}`;
    const message = buildAgentSigningMessage(req.method, target, rawBody, timestamp, nonceHeader);
    if (!crypto.verify(null, message, requestPublicKey, sigBytes)) {
      return false;
    }
    if (usedNonces.has(nonceHeader)) {
      return false;
    }
    usedNonces.add(nonceHeader);
    return true;
  }

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url, "http://127.0.0.1");
    const rawBody = await readBody(req);

    if (req.method === "GET" && url.pathname === "/healthz") {
      return sendJson(res, 200, { status: "ok", service: "agent-control", database: "agents" });
    }

    const budgetPath = `/v1/organizations/${organizationId}/agents/${agentId}/budget`;
    if (req.method === "GET" && url.pathname === budgetPath) {
      if (!verifyAgentAuth(req, url, rawBody)) {
        return sendJson(res, 401, { code: "unauthorized", message: "Invalid agent signature." });
      }
      const limit = BigInt(policy.hardLimit);
      return sendJson(res, 200, {
        organization_id: organizationId,
        agent_id: agentId,
        swig_program_id: SWIG_PROGRAM_ID,
        mint: policy.mint,
        limit: policy.hardLimit,
        spent: spent.toString(),
        remaining: (limit - spent).toString(),
        auto_approve_limit: policy.autoApproveLimit,
      });
    }

    const approveMatch = url.pathname.match(/^\/v1\/approvals\/([^/]+)\/approve$/);
    if (req.method === "POST" && approveMatch) {
      const approval = approvalsById.get(approveMatch[1]);
      if (!approval) {
        return sendJson(res, 404, { code: "approval_not_found", message: "Approval not found." });
      }
      if (approval.status !== "pending") {
        return sendJson(res, 409, { code: "approval_already_resolved", message: "Approval already resolved." });
      }
      let parsed;
      try {
        parsed = JSON.parse(rawBody.toString("utf8"));
      } catch {
        return sendJson(res, 400, { code: "invalid_request", message: "Malformed JSON." });
      }
      if (parsed.token !== approval.magicToken) {
        return sendJson(res, 401, { code: "invalid_magic_link_token", message: "Invalid single-use token." });
      }
      const ownerSigBytes = base58Decode(parsed.owner_signature);
      if (!ownerSigBytes || ownerSigBytes.length !== 64) {
        return sendJson(res, 401, { code: "invalid_owner_signature", message: "Malformed Ed25519 signature." });
      }
      const termsMessage = buildApprovalTermsMessage(approval.approval_id, approval.terms_hash);
      if (!crypto.verify(null, termsMessage, ownerPublicKey, ownerSigBytes)) {
        return sendJson(res, 401, { code: "invalid_owner_signature", message: "Owner co-signature mismatch." });
      }

      approval.status = "approved";
      approval.owner_signature = parsed.owner_signature;
      approval.approved_at = new Date().toISOString();
      approval.magicToken = null;
      return sendJson(res, 200, {
        approval_id: approval.approval_id,
        status: approval.status,
        terms_hash: approval.terms_hash,
        approved_at: approval.approved_at,
      });
    }

    const getApprovalMatch = url.pathname.match(/^\/v1\/approvals\/([^/]+)$/);
    if (req.method === "GET" && getApprovalMatch) {
      if (!verifyAgentAuth(req, url, rawBody)) {
        return sendJson(res, 401, { code: "unauthorized", message: "Invalid agent signature." });
      }
      const approval = approvalsById.get(getApprovalMatch[1]);
      if (!approval) {
        return sendJson(res, 404, { code: "approval_not_found", message: "Approval not found." });
      }
      return sendJson(res, 200, {
        approval_id: approval.approval_id,
        status: approval.status,
        terms_hash: approval.terms_hash,
        expires_at: approval.expires_at,
        approved_at: approval.approved_at ?? null,
      });
    }

    const execPath = `/v1/organizations/${organizationId}/agents/${agentId}/executions`;
    if (req.method === "POST" && url.pathname === execPath) {
      if (!verifyAgentAuth(req, url, rawBody)) {
        return sendJson(res, 401, { code: "unauthorized", message: "Invalid agent signature." });
      }
      const idempotencyKey = req.headers["idempotency-key"];
      if (typeof idempotencyKey !== "string" || idempotencyKey.length === 0 || idempotencyKey.length > 128) {
        return sendJson(res, 400, { code: "invalid_request", message: "Idempotency-Key is required." });
      }

      let parsed;
      try {
        parsed = JSON.parse(rawBody.toString("utf8"));
      } catch {
        return sendJson(res, 400, { code: "invalid_request", message: "Malformed JSON." });
      }

      const { amount, mint, destination, network, reference, approval_id: approvalId } = parsed;
      if (
        typeof amount !== "string" ||
        !BASE_UNIT_PATTERN.test(amount) ||
        BigInt(amount) > U64_MAX ||
        !SOLANA_ADDRESS_PATTERN.test(mint || "") ||
        !SOLANA_ADDRESS_PATTERN.test(destination || "") ||
        (network !== "solana-devnet" && network !== "solana-localnet") ||
        !SOLANA_ADDRESS_PATTERN.test(reference || "")
      ) {
        return sendJson(res, 422, { code: "invalid_request", message: "Invalid execution payload." });
      }

      const termsHash = computeTermsHash({
        organizationId,
        agentId,
        mint,
        destination,
        amount,
        network,
        reference,
      });

      const slotKey = `${organizationId}:${agentId}:${idempotencyKey}`;
      const existing = executionStore.get(slotKey);
      if (existing) {
        if (existing.termsHash !== termsHash) {
          return sendJson(res, 409, { code: "idempotency_conflict", message: "Payload mismatch for idempotency key." });
        }
        return sendJson(res, 200, existing.receipt);
      }

      const amountBig = BigInt(amount);
      const hardLimit = BigInt(policy.hardLimit);
      const autoApproveLimit = BigInt(policy.autoApproveLimit);
      const executionId = `exec_${sha256Hex(`tsix-exec:${slotKey}:${termsHash}`).slice(0, 32)}`;
      const inspectionId = `insp_${sha256Hex(`tsix-insp:${termsHash}`).slice(0, 24)}`;

      if (mint !== policy.mint || spent + amountBig > hardLimit) {
        const denied = {
          execution_id: executionId,
          idempotency_key: idempotencyKey,
          outcome: "denied",
          reason: mint !== policy.mint ? "mint_not_allowlisted" : "exceeds_hard_limit",
          inspection_id: inspectionId,
        };
        executionStore.set(slotKey, { termsHash, receipt: denied });
        return sendJson(res, 200, denied);
      }

      if (amountBig > autoApproveLimit) {
        if (!approvalId) {
          const newApprovalId = `apr_${sha256Hex(`tsix-approval:${slotKey}:${termsHash}`).slice(0, 20)}`;
          const magicToken = sha256Hex(`tsix-magic:${newApprovalId}:${termsHash}`).slice(0, 32);
          const magicLinkUrl = `${baseUrl}/approvals/${newApprovalId}?token=${magicToken}`;
          const expiresAt = new Date(Date.now() + 15 * 60 * 1000).toISOString();
          approvalsById.set(newApprovalId, {
            approval_id: newApprovalId,
            status: "pending",
            terms_hash: termsHash,
            magicToken,
            magic_link_url: magicLinkUrl,
            expires_at: expiresAt,
            approved_at: null,
            owner_signature: null,
          });
          return sendJson(res, 200, {
            outcome: "requires_approval",
            approval_id: newApprovalId,
            approval_url: magicLinkUrl,
            magic_link_url: magicLinkUrl,
            terms_hash: termsHash,
            expires_at: expiresAt,
            idempotency_key: idempotencyKey,
            inspection_id: inspectionId,
          });
        }

        const approval = approvalsById.get(approvalId);
        if (!approval || approval.status !== "approved") {
          return sendJson(res, 409, { code: "approval_not_approved", message: "Approval is missing or pending." });
        }
        if (approval.terms_hash !== termsHash) {
          return sendJson(res, 409, { code: "approval_terms_mismatch", message: "Execution terms do not match approved terms." });
        }
      }

      signCount += 1;
      spent += amountBig;
      const signature = deriveSignature(`${executionId}:${termsHash}`);
      const receipt = {
        execution_id: executionId,
        idempotency_key: idempotencyKey,
        outcome: "submitted",
        signature,
        signer_activity_id: `act_${executionId.slice(5, 21)}`,
        inspection_id: inspectionId,
        ...(approvalId ? { approval_id: approvalId } : {}),
      };
      executionStore.set(slotKey, { termsHash, receipt });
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
      baseUrl = await listen(server);
      return baseUrl;
    },
    async stop() {
      await closeServer(server);
    },
  };
}

async function deliverChainLifecycle({
  paymentsUrl,
  chainEventSecret,
  organizationId,
  intentRecord,
  signature,
  feeBps,
  slotStart,
}) {
  const gross = BigInt(intentRecord.intent.amount);
  const treasuryAmount = (gross * BigInt(feeBps)) / 10000n;
  const merchantAmount = gross - treasuryAmount;
  const executedAt = new Date().toISOString();
  const deliveryKeyHash = sha256Hex(`${signature}:0`);

  for (const [commitment, slot] of [
    ["confirmed", slotStart],
    ["finalized", slotStart + 32],
  ]) {
    const bodyBuffer = Buffer.from(
      JSON.stringify({
        commitment,
        event: {
          type: "payment_executed",
          version: 1,
          network: intentRecord.intent.network,
          program: intentRecord.settlement.program_id,
          signature,
          slot: String(slot),
          source: {
            kind: "inner_instruction",
            instruction_index: 0,
            inner_index: 0,
          },
          data: {
            intent_pda: base58Encode(sha256(`intent-pda:${intentRecord.intent.intent_id}`)),
            merchant_pda: base58Encode(sha256(`merchant-pda:${organizationId}`)),
            mint: intentRecord.intent.asset,
            destination: intentRecord.intent.destination,
            treasury: intentRecord.settlement.treasury,
            reference: intentRecord.settlement.reference,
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
    const res = await fetch(`${paymentsUrl}/internal/chain-events`, {
      method: "POST",
      headers: { "Content-Type": "application/json", ...headers },
      body: bodyBuffer,
    });
    if (res.status !== 204) {
      throw new Error(`Chain event ${commitment} delivery failed with HTTP ${res.status}`);
    }
  }
}

export async function runPlatformDemo({ silent = false } = {}) {
  const log = silent ? () => {} : (line) => console.log(line);

  const organizationId = "org_demo_merchant_01";
  const agentId = "agent_buyer_demo_01";
  const merchantToken = "sk_test_demo_platform_merchant_token";
  const chainEventSecret = `whsec_${sha256("tsix-demo-chain-event-secret").toString("base64")}`;
  const feeBps = 50;

  const usdcMint = USDC_DEVNET_MINT;
  const usdtDevnetMirrorMint = base58Encode(sha256("tsix-usdt-devnet-mirror-mint"));
  const merchantDestination = base58Encode(sha256("tsix-demo-merchant-usdc-ata"));
  const treasuryAccount = base58Encode(sha256("tsix-demo-treasury-usdc-ata"));

  const { publicKey: agentRequestPub, privateKey: agentRequestPriv } = crypto.generateKeyPairSync("ed25519");
  const { publicKey: ownerPub, privateKey: ownerPriv } = crypto.generateKeyPairSync("ed25519");

  const paymentsCore = startPaymentsCoreServer({
    merchantToken,
    organizationId,
    chainEventSecret,
    settlementProgramId: TSIX_PAYMENTS_PROGRAM_ID,
    treasuryAccount,
    feeBps,
  });

  const agentControl = startAgentControlServer({
    organizationId,
    agentId,
    requestPublicKey: agentRequestPub,
    ownerPublicKey: ownerPub,
    policy: {
      mint: usdcMint,
      autoApproveLimit: "1000000",
      hardLimit: "10000000",
    },
  });

  const paymentsUrl = await paymentsCore.start();
  const agentControlUrl = await agentControl.start();

  try {
    const paymentsHealth = await (await fetch(`${paymentsUrl}/healthz`)).json();
    const agentHealth = await (await fetch(`${agentControlUrl}/healthz`)).json();

    log("=== TSIX Platform Demo: Flows A, B and C ===");
    log(`Payments Core: ${paymentsUrl} (db: ${paymentsHealth.database})`);
    log(`Agent Control: ${agentControlUrl} (db: ${agentHealth.database})`);

    // Flow A: Direct Merchant Stablecoin Payment
    log("\n--- Flow A: Direct Merchant Stablecoin Payment ---");
    const flowACreateBody = JSON.stringify({
      amount: "1500000",
      asset: usdcMint,
      network: "solana-devnet",
      destination: merchantDestination,
      purpose: "Flow A direct merchant invoice #101",
      expires_at: new Date(Date.now() + 15 * 60 * 1000).toISOString(),
    });
    const flowAIdemKey = "idem-demo-flow-a-001";
    const flowACreateRes = await fetch(`${paymentsUrl}/v1/payment_intents`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${merchantToken}`,
        "Content-Type": "application/json",
        "Idempotency-Key": flowAIdemKey,
      },
      body: flowACreateBody,
    });
    if (flowACreateRes.status !== 201) {
      throw new Error(`Flow A intent creation failed: HTTP ${flowACreateRes.status}`);
    }
    const flowAIntent = await flowACreateRes.json();

    const flowAReplayRes = await fetch(`${paymentsUrl}/v1/payment_intents`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${merchantToken}`,
        "Content-Type": "application/json",
        "Idempotency-Key": flowAIdemKey,
      },
      body: flowACreateBody,
    });
    const flowAReplay = await flowAReplayRes.json();

    const flowARouteRes = await fetch(
      `${paymentsUrl}/v1/payment_intents/${flowAIntent.intent.intent_id}/route`,
      {
        method: "POST",
        headers: {
          Authorization: `Bearer ${merchantToken}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({}),
      },
    );
    if (flowARouteRes.status !== 201) {
      throw new Error(`Flow A routing failed: HTTP ${flowARouteRes.status}`);
    }
    const flowAAttempt = await flowARouteRes.json();

    await deliverChainLifecycle({
      paymentsUrl,
      chainEventSecret,
      organizationId,
      intentRecord: flowAIntent,
      signature: flowAAttempt.signature,
      feeBps,
      slotStart: 320000100,
    });

    const flowAFinal = await (
      await fetch(`${paymentsUrl}/v1/payment_intents/${flowAIntent.intent.intent_id}`, {
        headers: { Authorization: `Bearer ${merchantToken}` },
      })
    ).json();
    const flowALedger = paymentsCore.getLedgerBatchesForIntent(flowAIntent.intent.intent_id);
    const flowABalanced = flowALedger.length === 2 && flowALedger.every(isLedgerBatchBalanced);

    log(`Intent ${flowAFinal.intent.intent_id} (${flowAFinal.intent.amount} base units USDC)`);
    log(`Route: ${flowAAttempt.provider} (${flowAAttempt.rail}) via ${TSIX_PAYMENTS_PROGRAM_ID}`);
    log(`Status: ${flowAFinal.status} (revision ${flowAFinal.intent.revision}), signature: ${flowAFinal.settlement_signature}`);
    log(`Ledger batches: ${flowALedger.length}, zero-sum balanced: ${flowABalanced}`);

    // Flow B: Routed Cross-Mint Settlement
    log("\n--- Flow B: Routed Cross-Mint Settlement (USDT -> USDC) ---");
    const flowBCreateBody = JSON.stringify({
      amount: "2000000",
      asset: usdcMint,
      payer_asset: usdtDevnetMirrorMint,
      network: "solana-devnet",
      destination: merchantDestination,
      purpose: "Flow B cross-mint invoice #202",
      expires_at: new Date(Date.now() + 15 * 60 * 1000).toISOString(),
    });
    const flowBCreateRes = await fetch(`${paymentsUrl}/v1/payment_intents`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${merchantToken}`,
        "Content-Type": "application/json",
        "Idempotency-Key": "idem-demo-flow-b-001",
      },
      body: flowBCreateBody,
    });
    if (flowBCreateRes.status !== 201) {
      throw new Error(`Flow B intent creation failed: HTTP ${flowBCreateRes.status}`);
    }
    const flowBIntent = await flowBCreateRes.json();

    // First attempt becomes unresolved; failover must be blocked until reconciled.
    const flowBAttempt1Res = await fetch(
      `${paymentsUrl}/v1/payment_intents/${flowBIntent.intent.intent_id}/route`,
      {
        method: "POST",
        headers: {
          Authorization: `Bearer ${merchantToken}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({ simulate_unresolved: true }),
      },
    );
    const flowBAttempt1 = await flowBAttempt1Res.json();

    const flowBBlockedRes = await fetch(
      `${paymentsUrl}/v1/payment_intents/${flowBIntent.intent.intent_id}/route`,
      {
        method: "POST",
        headers: {
          Authorization: `Bearer ${merchantToken}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({}),
      },
    );
    const flowBBlockedBody = await flowBBlockedRes.json();

    // Reconcile unresolved attempt to terminal failed, then route cleanly on JupiterV2.
    const reconcileRes = await fetch(
      `${paymentsUrl}/internal/route-attempts/${flowBAttempt1.attempt_id}/reconcile`,
      {
        method: "POST",
        headers: {
          Authorization: `Bearer ${merchantToken}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({ resolution: "failed", reason: "blockhash_expired_not_landed" }),
      },
    );
    if (reconcileRes.status !== 200) {
      throw new Error(`Flow B reconciliation failed: HTTP ${reconcileRes.status}`);
    }

    const flowBAttempt2Res = await fetch(
      `${paymentsUrl}/v1/payment_intents/${flowBIntent.intent.intent_id}/route`,
      {
        method: "POST",
        headers: {
          Authorization: `Bearer ${merchantToken}`,
          "Content-Type": "application/json",
        },
        body: JSON.stringify({}),
      },
    );
    if (flowBAttempt2Res.status !== 201) {
      throw new Error(`Flow B retry routing failed: HTTP ${flowBAttempt2Res.status}`);
    }
    const flowBAttempt2 = await flowBAttempt2Res.json();

    await deliverChainLifecycle({
      paymentsUrl,
      chainEventSecret,
      organizationId,
      intentRecord: flowBIntent,
      signature: flowBAttempt2.signature,
      feeBps,
      slotStart: 320000200,
    });

    const flowBFinal = await (
      await fetch(`${paymentsUrl}/v1/payment_intents/${flowBIntent.intent.intent_id}`, {
        headers: { Authorization: `Bearer ${merchantToken}` },
      })
    ).json();
    const flowBLedger = paymentsCore.getLedgerBatchesForIntent(flowBIntent.intent.intent_id);
    const flowBBalanced = flowBLedger.length === 2 && flowBLedger.every(isLedgerBatchBalanced);

    log(`Intent ${flowBFinal.intent.intent_id}: payer pays USDT mirror, merchant settles ${flowBFinal.intent.amount} USDC`);
    log(`Failover while unresolved: HTTP ${flowBBlockedRes.status} (${flowBBlockedBody.code})`);
    log(`Selected quote: ${flowBAttempt2.provider} out_amount=${flowBAttempt2.quote.out_amount} >= required=${flowBFinal.intent.amount}`);
    log(`Status: ${flowBFinal.status} (revision ${flowBFinal.intent.revision}), signature: ${flowBFinal.settlement_signature}`);
    log(`Ledger batches: ${flowBLedger.length}, zero-sum balanced: ${flowBBalanced}`);

    // Flow C: AI Agent Pays TSIX Merchant with Approval Handoff
    log("\n--- Flow C: AI Agent Pays TSIX Merchant with Approval Handoff ---");
    const flowCCreateBody = JSON.stringify({
      amount: "3500000",
      asset: usdcMint,
      network: "solana-devnet",
      destination: merchantDestination,
      purpose: "Flow C AI agent invoice #303",
      expires_at: new Date(Date.now() + 15 * 60 * 1000).toISOString(),
    });
    const flowCCreateRes = await fetch(`${paymentsUrl}/v1/payment_intents`, {
      method: "POST",
      headers: {
        Authorization: `Bearer ${merchantToken}`,
        "Content-Type": "application/json",
        "Idempotency-Key": "idem-demo-flow-c-intent-001",
      },
      body: flowCCreateBody,
    });
    if (flowCCreateRes.status !== 201) {
      throw new Error(`Flow C intent creation failed: HTTP ${flowCCreateRes.status}`);
    }
    const flowCIntent = await flowCCreateRes.json();

    const nowSec = Math.floor(Date.now() / 1000);
    let nonceCounter = 0;
    function nextNonce() {
      nonceCounter += 1;
      return `nonce_demo_flowc_${String(nonceCounter).padStart(4, "0")}_${sha256Hex(`n:${nonceCounter}`).slice(0, 8)}`;
    }

    // 1. Agent checks budget.
    const budgetPath = `/v1/organizations/${organizationId}/agents/${agentId}/budget`;
    const budgetRes = await fetch(`${agentControlUrl}${budgetPath}`, {
      method: "GET",
      headers: signAgentRequest({
        privateKey: agentRequestPriv,
        method: "GET",
        target: budgetPath,
        bodyBuffer: Buffer.alloc(0),
        timestamp: nowSec,
        nonce: nextNonce(),
      }),
    });
    if (budgetRes.status !== 200) {
      throw new Error(`Flow C budget check failed: HTTP ${budgetRes.status}`);
    }
    const budget = await budgetRes.json();

    // 2. Refusal path: over-budget payment is denied.
    const execPath = `/v1/organizations/${organizationId}/agents/${agentId}/executions`;
    const overLimitBody = Buffer.from(
      JSON.stringify({
        amount: "15000000",
        mint: usdcMint,
        network: "solana-devnet",
        destination: merchantDestination,
        reference: flowCIntent.settlement.reference,
      }),
      "utf8",
    );
    const deniedRes = await fetch(`${agentControlUrl}${execPath}`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Idempotency-Key": "idem-demo-flow-c-overlimit",
        ...signAgentRequest({
          privateKey: agentRequestPriv,
          method: "POST",
          target: execPath,
          bodyBuffer: overLimitBody,
          timestamp: nowSec,
          nonce: nextNonce(),
        }),
      },
      body: overLimitBody,
    });
    const deniedReceipt = await deniedRes.json();

    // 3. Agent submits payment above auto-approve threshold -> requires_approval.
    const flowCExecIdemKey = "idem-demo-flow-c-exec-001";
    const initialExecBody = Buffer.from(
      JSON.stringify({
        amount: flowCIntent.intent.amount,
        mint: flowCIntent.intent.asset,
        network: flowCIntent.intent.network,
        destination: flowCIntent.intent.destination,
        reference: flowCIntent.settlement.reference,
      }),
      "utf8",
    );
    const pendingRes = await fetch(`${agentControlUrl}${execPath}`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Idempotency-Key": flowCExecIdemKey,
        ...signAgentRequest({
          privateKey: agentRequestPriv,
          method: "POST",
          target: execPath,
          bodyBuffer: initialExecBody,
          timestamp: nowSec,
          nonce: nextNonce(),
        }),
      },
      body: initialExecBody,
    });
    if (pendingRes.status !== 200) {
      throw new Error(`Flow C initial execution failed: HTTP ${pendingRes.status}`);
    }
    const approvalChallenge = await pendingRes.json();

    // 4. Owner follows magic link and co-signs exact terms with Ed25519.
    const magicLink = new URL(approvalChallenge.magic_link_url);
    const magicToken = magicLink.searchParams.get("token");
    const termsMessage = buildApprovalTermsMessage(
      approvalChallenge.approval_id,
      approvalChallenge.terms_hash,
    );
    const ownerSignature = base58Encode(crypto.sign(null, termsMessage, ownerPriv));

    const approveRes = await fetch(
      `${agentControlUrl}/v1/approvals/${approvalChallenge.approval_id}/approve`,
      {
        method: "POST",
        headers: { "Content-Type": "application/json" },
        body: JSON.stringify({
          token: magicToken,
          owner_signature: ownerSignature,
        }),
      },
    );
    if (approveRes.status !== 200) {
      throw new Error(`Flow C owner approval failed: HTTP ${approveRes.status}`);
    }
    const approvalResult = await approveRes.json();

    // 5. Agent polls approval status.
    const approvalPath = `/v1/approvals/${approvalChallenge.approval_id}`;
    const pollRes = await fetch(`${agentControlUrl}${approvalPath}`, {
      method: "GET",
      headers: signAgentRequest({
        privateKey: agentRequestPriv,
        method: "GET",
        target: approvalPath,
        bodyBuffer: Buffer.alloc(0),
        timestamp: nowSec,
        nonce: nextNonce(),
      }),
    });
    const polledApproval = await pollRes.json();

    // 6. Agent executes with the same Idempotency-Key and approval_id.
    const approvedExecBody = Buffer.from(
      JSON.stringify({
        amount: flowCIntent.intent.amount,
        mint: flowCIntent.intent.asset,
        network: flowCIntent.intent.network,
        destination: flowCIntent.intent.destination,
        reference: flowCIntent.settlement.reference,
        approval_id: approvalChallenge.approval_id,
      }),
      "utf8",
    );
    const execRes = await fetch(`${agentControlUrl}${execPath}`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Idempotency-Key": flowCExecIdemKey,
        ...signAgentRequest({
          privateKey: agentRequestPriv,
          method: "POST",
          target: execPath,
          bodyBuffer: approvedExecBody,
          timestamp: nowSec,
          nonce: nextNonce(),
        }),
      },
      body: approvedExecBody,
    });
    if (execRes.status !== 200) {
      throw new Error(`Flow C approved execution failed: HTTP ${execRes.status}`);
    }
    const execReceipt = await execRes.json();

    // Verify idempotency replay does not re-sign.
    const replayExecRes = await fetch(`${agentControlUrl}${execPath}`, {
      method: "POST",
      headers: {
        "Content-Type": "application/json",
        "Idempotency-Key": flowCExecIdemKey,
        ...signAgentRequest({
          privateKey: agentRequestPriv,
          method: "POST",
          target: execPath,
          bodyBuffer: approvedExecBody,
          timestamp: nowSec,
          nonce: nextNonce(),
        }),
      },
      body: approvedExecBody,
    });
    const replayExecReceipt = await replayExecRes.json();

    // 7. Chain events finalize merchant intent on Payments Core.
    await deliverChainLifecycle({
      paymentsUrl,
      chainEventSecret,
      organizationId,
      intentRecord: flowCIntent,
      signature: execReceipt.signature,
      feeBps,
      slotStart: 320000300,
    });

    const flowCFinal = await (
      await fetch(`${paymentsUrl}/v1/payment_intents/${flowCIntent.intent.intent_id}`, {
        headers: { Authorization: `Bearer ${merchantToken}` },
      })
    ).json();
    const flowCLedger = paymentsCore.getLedgerBatchesForIntent(flowCIntent.intent.intent_id);
    const flowCBalanced = flowCLedger.length === 2 && flowCLedger.every(isLedgerBatchBalanced);

    log(`Agent budget: remaining=${budget.remaining}, auto_approve_limit=${budget.auto_approve_limit}`);
    log(`Over-limit refusal: outcome=${deniedReceipt.outcome} (${deniedReceipt.reason})`);
    log(`Approval handoff: ${approvalChallenge.approval_id} -> ${polledApproval.status} (Ed25519 co-signed)`);
    log(`Execution: ${execReceipt.execution_id}, signCount=${agentControl.getSignCount()}, signature=${execReceipt.signature}`);
    log(`Merchant intent ${flowCFinal.intent.intent_id}: status=${flowCFinal.status}, revision=${flowCFinal.intent.revision}`);
    log(`Ledger batches: ${flowCLedger.length}, zero-sum balanced: ${flowCBalanced}`);

    const allLedgerBatches = paymentsCore.getAllLedgerBatches();
    const allBalanced = allLedgerBatches.length === 6 && allLedgerBatches.every(isLedgerBatchBalanced);

    log("\n=== Summary ===");
    log(`Flows A, B, C succeeded. Total ledger batches: ${allLedgerBatches.length}, all balanced to 0: ${allBalanced}`);

    return {
      flowA: {
        intentId: flowAFinal.intent.intent_id,
        replayedIntentId: flowAReplay.intent.intent_id,
        reference: flowAFinal.settlement.reference,
        routeRail: flowAAttempt.rail,
        provider: flowAAttempt.provider,
        programId: flowAFinal.settlement.program_id,
        status: flowAFinal.status,
        revision: flowAFinal.intent.revision,
        signature: flowAFinal.settlement_signature,
        attemptSignature: flowAAttempt.signature,
        ledgerBatches: flowALedger,
        ledgerBalanced: flowABalanced,
      },
      flowB: {
        intentId: flowBFinal.intent.intent_id,
        reference: flowBFinal.settlement.reference,
        payerMint: flowBFinal.intent.payer_asset,
        settlementMint: flowBFinal.intent.asset,
        selectedProvider: flowBAttempt2.provider,
        quote: flowBAttempt2.quote,
        failoverBlockedStatus: flowBBlockedRes.status,
        failoverBlockedCode: flowBBlockedBody.code,
        reconciledAttemptId: flowBAttempt1.attempt_id,
        settledAttemptId: flowBAttempt2.attempt_id,
        status: flowBFinal.status,
        revision: flowBFinal.intent.revision,
        signature: flowBFinal.settlement_signature,
        attemptSignature: flowBAttempt2.signature,
        ledgerBatches: flowBLedger,
        ledgerBalanced: flowBBalanced,
      },
      flowC: {
        intentId: flowCFinal.intent.intent_id,
        reference: flowCFinal.settlement.reference,
        budget,
        refusedOutcome: deniedReceipt.outcome,
        refusedReason: deniedReceipt.reason,
        challengeOutcome: approvalChallenge.outcome,
        approvalId: approvalChallenge.approval_id,
        magicLinkUrl: approvalChallenge.magic_link_url,
        termsHash: approvalChallenge.terms_hash,
        approvalStatus: approvalResult.status,
        polledApprovalStatus: polledApproval.status,
        executionId: execReceipt.execution_id,
        replayedExecutionId: replayExecReceipt.execution_id,
        idempotencyKey: execReceipt.idempotency_key,
        executionSignature: execReceipt.signature,
        replayedSignature: replayExecReceipt.signature,
        signCount: agentControl.getSignCount(),
        status: flowCFinal.status,
        revision: flowCFinal.intent.revision,
        settlementSignature: flowCFinal.settlement_signature,
        ledgerBatches: flowCLedger,
        ledgerBalanced: flowCBalanced,
        isolatedBoundary: {
          paymentsCoreDb: paymentsHealth.database,
          agentControlDb: agentHealth.database,
          sharedDatabase: paymentsHealth.database === agentHealth.database,
        },
      },
      ledgerSummary: {
        totalBatches: allLedgerBatches.length,
        allBalanced,
      },
    };
  } finally {
    await Promise.all([paymentsCore.stop(), agentControl.stop()]);
  }
}

const isDirectExecution =
  process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1];

if (isDirectExecution) {
  runPlatformDemo().catch((err) => {
    console.error(err);
    process.exitCode = 1;
  });
}
