import { createServer } from "node:http";
import { randomUUID } from "node:crypto";
import { pathToFileURL } from "node:url";
import { Money, parseBaseUnits, verifyWebhook } from "../../sdks/ts/src/index.js";

export const DEVNET_USDC_MINT = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU";
const ALLOWED_NETWORKS = new Set(["solana-devnet", "solana-localnet"]);
const MAX_BODY_BYTES = 16 * 1024;
const USDC_DECIMALS = 6;

function formatDecimalUnits(baseUnits, decimals = USDC_DECIMALS) {
  const value = parseBaseUnits(baseUnits);
  const scale = 10n ** BigInt(decimals);
  const whole = value / scale;
  const fraction = (value % scale).toString().padStart(decimals, "0").replace(/0+$/, "");
  return fraction.length > 0 ? `${whole}.${fraction}` : whole.toString();
}

function buildSolanaPayUrl({ destination, amount, asset, reference, purpose }) {
  const params = new URLSearchParams({
    amount: formatDecimalUnits(amount),
    "spl-token": asset,
    reference,
  });
  if (purpose) {
    params.set("label", purpose);
  }
  return `solana:${destination}?${params.toString()}`;
}

function readRawBody(req, maxBytes = MAX_BODY_BYTES) {
  return new Promise((resolve, reject) => {
    const chunks = [];
    let total = 0;
    req.on("data", (chunk) => {
      total += chunk.length;
      if (total > maxBytes) {
        const err = new Error("request body too large");
        err.statusCode = 413;
        req.destroy();
        reject(err);
        return;
      }
      chunks.push(chunk);
    });
    req.on("end", () => resolve(Buffer.concat(chunks)));
    req.on("error", reject);
  });
}

function sendJson(res, statusCode, payload) {
  const body = JSON.stringify(payload);
  res.writeHead(statusCode, {
    "Content-Type": "application/json; charset=utf-8",
    "Content-Length": Buffer.byteLength(body),
    "Cache-Control": "no-store",
  });
  res.end(body);
}

function toWebHeaders(nodeHeaders) {
  const headers = new Headers();
  for (const [key, value] of Object.entries(nodeHeaders)) {
    if (Array.isArray(value)) {
      headers.set(key, value.join(", "));
    } else if (typeof value === "string") {
      headers.set(key, value);
    }
  }
  return headers;
}

function publicOrderView(order) {
  return {
    order_id: order.order_id,
    status: order.status,
    payment_status: order.payment_status,
    intent_id: order.intent_id,
    amount: order.amount,
    asset: order.asset,
    network: order.network,
    destination: order.destination,
    purpose: order.purpose,
    expires_at: order.expires_at,
    solana_pay_url: order.solana_pay_url,
    reference: order.reference,
    paid_at: order.paid_at,
    created_at: order.created_at,
    updated_at: order.updated_at,
  };
}

function fingerprintOrderRequest({ amount, asset, network, purpose }) {
  return JSON.stringify([amount, asset, network, purpose ?? ""]);
}

export function createMerchantServer(options) {
  const {
    tsixApiBaseUrl,
    tsixApiKey,
    webhookSecret,
    destination,
    asset: defaultAsset = DEVNET_USDC_MINT,
    network: defaultNetwork = "solana-devnet",
    intentTtlSeconds = 900,
    fetchImpl = fetch,
  } = options ?? {};

  if (!tsixApiBaseUrl) throw new TypeError("tsixApiBaseUrl is required");
  if (!tsixApiKey) throw new TypeError("tsixApiKey is required");
  if (!webhookSecret) throw new TypeError("webhookSecret is required");
  if (!destination) throw new TypeError("destination is required");
  if (!ALLOWED_NETWORKS.has(defaultNetwork)) {
    throw new TypeError("network must be solana-devnet or solana-localnet");
  }

  const baseUrl = tsixApiBaseUrl.replace(/\/+$/, "");
  const ordersById = new Map();
  const orderIdByIdempotencyKey = new Map();
  const orderIdByIntentId = new Map();
  const processedWebhookIds = new Set();

  async function handleCreateOrder(req, res) {
    let rawBody;
    try {
      rawBody = await readRawBody(req);
    } catch (err) {
      sendJson(res, err.statusCode ?? 400, {
        error: { code: "payload_too_large", message: "Request body exceeds limit" },
      });
      return;
    }

    let payload;
    try {
      payload = JSON.parse(rawBody.toString("utf8"));
    } catch {
      sendJson(res, 400, {
        error: { code: "invalid_json", message: "Request body must be valid JSON" },
      });
      return;
    }

    if (!payload || typeof payload !== "object" || Array.isArray(payload)) {
      sendJson(res, 400, {
        error: { code: "invalid_request", message: "Request body must be a JSON object" },
      });
      return;
    }

    const asset = typeof payload.asset === "string" ? payload.asset : defaultAsset;
    const network = typeof payload.network === "string" ? payload.network : defaultNetwork;
    const purpose = typeof payload.purpose === "string" ? payload.purpose.trim() : undefined;

    if (!ALLOWED_NETWORKS.has(network)) {
      sendJson(res, 422, {
        error: { code: "unsupported_network", message: "Network must be solana-devnet or solana-localnet" },
      });
      return;
    }

    let money;
    try {
      money = new Money(payload.amount, asset);
    } catch (err) {
      sendJson(res, 422, {
        error: { code: "invalid_amount", message: err.message },
      });
      return;
    }

    if (money.amount <= 0n) {
      sendJson(res, 422, {
        error: { code: "invalid_amount", message: "amount must be greater than zero" },
      });
      return;
    }

    const amount = money.amount.toString();
    const headerKey = typeof req.headers["idempotency-key"] === "string"
      ? req.headers["idempotency-key"].trim()
      : "";
    const bodyKey = typeof payload.idempotency_key === "string"
      ? payload.idempotency_key.trim()
      : "";
    const idempotencyKey = headerKey || bodyKey || randomUUID();
    const fingerprint = fingerprintOrderRequest({ amount, asset, network, purpose });

    const existingOrderId = orderIdByIdempotencyKey.get(idempotencyKey);
    if (existingOrderId) {
      const existing = ordersById.get(existingOrderId);
      if (existing.request_fingerprint !== fingerprint) {
        sendJson(res, 422, {
          error: {
            code: "idempotency_mismatch",
            message: "Idempotency-Key was already used with different order parameters",
          },
        });
        return;
      }
      sendJson(res, 200, publicOrderView(existing));
      return;
    }

    const expiresAt = new Date(Date.now() + intentTtlSeconds * 1000).toISOString();
    const intentRequest = {
      amount,
      asset,
      network,
      destination,
      expires_at: expiresAt,
      ...(purpose ? { purpose } : {}),
    };

    let upstreamRes;
    try {
      upstreamRes = await fetchImpl(`${baseUrl}/v1/payment_intents`, {
        method: "POST",
        headers: {
          Authorization: `Bearer ${tsixApiKey}`,
          "Content-Type": "application/json",
          "Idempotency-Key": idempotencyKey,
        },
        body: JSON.stringify(intentRequest),
      });
    } catch {
      sendJson(res, 502, {
        error: { code: "upstream_unavailable", message: "Failed to reach TSIX Payments API" },
      });
      return;
    }

    if (!upstreamRes.ok) {
      let upstreamError = { code: "upstream_error", message: "TSIX Payments API rejected the request" };
      try {
        const parsed = await upstreamRes.json();
        if (parsed && typeof parsed.code === "string" && typeof parsed.message === "string") {
          upstreamError = { code: parsed.code, message: parsed.message };
        }
      } catch {
        // Ignore non-JSON upstream error bodies.
      }
      sendJson(res, upstreamRes.status >= 400 && upstreamRes.status < 500 ? upstreamRes.status : 502, {
        error: upstreamError,
      });
      return;
    }

    const intentResponse = await upstreamRes.json();
    const intent = intentResponse?.intent;
    if (!intent || typeof intent.intent_id !== "string") {
      sendJson(res, 502, {
        error: { code: "invalid_upstream_response", message: "Missing intent_id in TSIX response" },
      });
      return;
    }

    const now = new Date().toISOString();
    const orderId = `ord_${randomUUID().replace(/-/g, "").slice(0, 16)}`;
    const reference = typeof intent.reference === "string" ? intent.reference : intent.intent_id;
    const solanaPayUrl = typeof intent.solana_pay_url === "string"
      ? intent.solana_pay_url
      : buildSolanaPayUrl({ destination, amount, asset, reference, purpose });

    const order = {
      order_id: orderId,
      status: intentResponse.status === "succeeded" ? "paid" : "pending",
      payment_status: intentResponse.status ?? "requires_payment",
      intent_id: intent.intent_id,
      amount,
      asset,
      network,
      destination,
      purpose: purpose ?? null,
      expires_at: intent.expires_at ?? expiresAt,
      solana_pay_url: solanaPayUrl,
      reference,
      paid_at: intentResponse.status === "succeeded" ? now : null,
      created_at: now,
      updated_at: now,
      request_fingerprint: fingerprint,
    };

    ordersById.set(orderId, order);
    orderIdByIdempotencyKey.set(idempotencyKey, orderId);
    orderIdByIntentId.set(intent.intent_id, orderId);

    sendJson(res, 201, publicOrderView(order));
  }

  function handleGetOrder(res, orderId) {
    const order = ordersById.get(orderId);
    if (!order) {
      sendJson(res, 404, {
        error: { code: "order_not_found", message: "Order not found" },
      });
      return;
    }
    sendJson(res, 200, publicOrderView(order));
  }

  async function handleWebhook(req, res) {
    let rawBody;
    try {
      rawBody = await readRawBody(req, 64 * 1024);
    } catch (err) {
      sendJson(res, err.statusCode ?? 400, {
        error: { code: "payload_too_large", message: "Webhook body exceeds limit" },
      });
      return;
    }

    const headers = toWebHeaders(req.headers);
    let verified = false;
    try {
      verified = await verifyWebhook(new Uint8Array(rawBody), headers, webhookSecret);
    } catch {
      verified = false;
    }

    if (!verified) {
      sendJson(res, 401, {
        error: { code: "invalid_signature", message: "Webhook signature verification failed" },
      });
      return;
    }

    const webhookId = headers.get("webhook-id") ?? "";
    if (processedWebhookIds.has(webhookId)) {
      sendJson(res, 200, { received: true, duplicate: true });
      return;
    }

    let event;
    try {
      event = JSON.parse(rawBody.toString("utf8"));
    } catch {
      sendJson(res, 400, {
        error: { code: "invalid_json", message: "Webhook payload must be valid JSON" },
      });
      return;
    }

    processedWebhookIds.add(webhookId);

    const intentId = event?.data?.intent_id ?? event?.data?.intent?.intent_id;
    const orderId = typeof intentId === "string" ? orderIdByIntentId.get(intentId) : undefined;
    const order = orderId ? ordersById.get(orderId) : undefined;

    if (order) {
      const now = new Date().toISOString();
      if (event.type === "payment_intent.succeeded") {
        if (order.status !== "paid") {
          order.status = "paid";
          order.payment_status = "succeeded";
          order.paid_at = typeof event.timestamp === "string" ? event.timestamp : now;
          order.updated_at = now;
        }
      } else if (
        order.status === "pending" &&
        (event.type === "payment_intent.expired" ||
          event.type === "payment_intent.canceled" ||
          event.type === "payment_intent.failed")
      ) {
        const terminal = event.type.split(".")[1];
        order.status = terminal;
        order.payment_status = terminal;
        order.updated_at = now;
      }
    }

    sendJson(res, 200, {
      received: true,
      duplicate: false,
      order_id: order?.order_id ?? null,
      status: order?.status ?? null,
    });
  }

  const server = createServer(async (req, res) => {
    const url = new URL(req.url ?? "/", "http://localhost");
    const method = req.method ?? "GET";

    if (method === "GET" && url.pathname === "/healthz") {
      sendJson(res, 200, { status: "ok" });
      return;
    }

    if (method === "POST" && url.pathname === "/orders") {
      await handleCreateOrder(req, res);
      return;
    }

    if (method === "GET" && url.pathname.startsWith("/orders/")) {
      const orderId = decodeURIComponent(url.pathname.slice("/orders/".length));
      if (!orderId || orderId.includes("/")) {
        sendJson(res, 404, { error: { code: "not_found", message: "Not found" } });
        return;
      }
      handleGetOrder(res, orderId);
      return;
    }

    if (method === "POST" && url.pathname === "/webhooks/tsix") {
      await handleWebhook(req, res);
      return;
    }

    sendJson(res, 404, {
      error: { code: "not_found", message: "Route not found" },
    });
  });

  return server;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const port = Number(process.env.PORT ?? "3001");
  const server = createMerchantServer({
    tsixApiBaseUrl: process.env.TSIX_API_BASE_URL ?? "http://localhost:8080",
    tsixApiKey: process.env.TSIX_API_KEY ?? "",
    webhookSecret: process.env.TSIX_WEBHOOK_SECRET ?? "",
    destination: process.env.MERCHANT_DESTINATION ?? "",
    asset: process.env.MERCHANT_ASSET ?? DEVNET_USDC_MINT,
    network: process.env.MERCHANT_NETWORK ?? "solana-devnet",
  });

  server.listen(port, "127.0.0.1", () => {
    const address = server.address();
    const boundPort = typeof address === "object" && address ? address.port : port;
    process.stdout.write(`Reference merchant server listening on http://127.0.0.1:${boundPort}\n`);
  });
}
