const TERMINAL_ORDER_STATUSES = new Set(["paid", "expired", "canceled", "failed"]);
const DEFAULT_USDC_DECIMALS = 6;

function escapeHtml(value) {
  return String(value)
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

function sanitizePaymentUrl(url) {
  if (typeof url !== "string") return "#";
  if (url.startsWith("solana:") || url.startsWith("https://")) {
    return url;
  }
  return "#";
}

function formatBaseUnits(amount, decimals = DEFAULT_USDC_DECIMALS) {
  if (typeof amount !== "string" || !/^\d+$/.test(amount)) {
    throw new TypeError("amount must be a decimal digit string in base units");
  }
  const units = BigInt(amount);
  const scale = 10n ** BigInt(decimals);
  const whole = units / scale;
  const fraction = (units % scale).toString().padStart(decimals, "0");
  const trimmed = fraction.slice(0, Math.max(2, fraction.replace(/0+$/, "").length));
  return `${whole}.${trimmed}`;
}

/**
 * Calls the merchant backend to create an order and receive public checkout details.
 * Never sends or handles merchant TSIX API keys in the browser.
 */
export async function createCheckoutSession({
  merchantBaseUrl,
  amount,
  asset,
  network = "solana-devnet",
  purpose,
  idempotencyKey,
  fetchImpl = fetch,
}) {
  if (!merchantBaseUrl) throw new TypeError("merchantBaseUrl is required");
  if (typeof amount !== "string" || !/^\d+$/.test(amount)) {
    throw new TypeError("amount must be a decimal digit string in base units");
  }

  const baseUrl = merchantBaseUrl.replace(/\/+$/, "");
  const headers = {
    "Content-Type": "application/json",
  };
  if (idempotencyKey) {
    headers["Idempotency-Key"] = idempotencyKey;
  }

  const response = await fetchImpl(`${baseUrl}/orders`, {
    method: "POST",
    headers,
    body: JSON.stringify({
      amount,
      ...(asset ? { asset } : {}),
      ...(network ? { network } : {}),
      ...(purpose ? { purpose } : {}),
    }),
  });

  const body = await response.json();
  if (!response.ok) {
    const message = body?.error?.message ?? `Order creation failed (${response.status})`;
    throw new Error(message);
  }

  return {
    order: body,
    solanaPayUrl: body.solana_pay_url,
    reference: body.reference,
    statusUrl: `${baseUrl}/orders/${encodeURIComponent(body.order_id)}`,
  };
}

/**
 * Renders an accessible, XSS-safe HTML checkout snippet for a public checkout session.
 */
export function renderCheckoutMarkup(session, options = {}) {
  const order = session?.order ?? session;
  if (!order || typeof order.order_id !== "string") {
    throw new TypeError("session must contain an order with order_id");
  }

  const decimals = options.decimals ?? DEFAULT_USDC_DECIMALS;
  const currencyLabel = options.currencyLabel ?? "USDC";
  const displayAmount = formatBaseUnits(order.amount, decimals);
  const title = order.purpose ? escapeHtml(order.purpose) : "Solana Stablecoin Checkout";
  const orderId = escapeHtml(order.order_id);
  const status = escapeHtml(order.status ?? "pending");
  const network = escapeHtml(order.network ?? "solana-devnet");
  const mint = escapeHtml(order.asset ?? "");
  const reference = escapeHtml(session.reference ?? order.reference ?? order.intent_id ?? "");
  const payHref = escapeHtml(sanitizePaymentUrl(session.solanaPayUrl ?? order.solana_pay_url));
  const expiresAt = order.expires_at ? escapeHtml(order.expires_at) : "";

  return [
    `<section class="tsix-checkout" role="region" aria-label="Checkout for ${title}" data-order-id="${orderId}" data-amount-base-units="${escapeHtml(order.amount)}" data-mint="${mint}" data-network="${network}">`,
    `  <header class="tsix-checkout__header">`,
    `    <h2 class="tsix-checkout__title">${title}</h2>`,
    `    <p class="tsix-checkout__amount">${escapeHtml(displayAmount)} ${escapeHtml(currencyLabel)}</p>`,
    `  </header>`,
    `  <p class="tsix-checkout__status" aria-live="polite" data-tsix-status="${status}">Status: ${status}</p>`,
    `  <div class="tsix-checkout__actions">`,
    `    <a class="tsix-checkout__pay-link" href="${payHref}" rel="noopener noreferrer">Pay with Solana wallet</a>`,
    `  </div>`,
    `  <dl class="tsix-checkout__meta">`,
    `    <dt>Reference</dt><dd><code>${reference}</code></dd>`,
    `    <dt>Network</dt><dd>${network}</dd>`,
    expiresAt ? `    <dt>Expires</dt><dd><time datetime="${expiresAt}">${expiresAt}</time></dd>` : "",
    `  </dl>`,
    `</section>`,
  ]
    .filter(Boolean)
    .join("\n");
}

function wait(ms, signal) {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(signal.reason ?? new Error("Polling aborted"));
      return;
    }
    const timer = setTimeout(() => {
      signal?.removeEventListener("abort", onAbort);
      resolve();
    }, ms);
    function onAbort() {
      clearTimeout(timer);
      reject(signal.reason ?? new Error("Polling aborted"));
    }
    signal?.addEventListener("abort", onAbort, { once: true });
  });
}

/**
 * Polls GET /orders/:id on the merchant backend until the order reaches a terminal state.
 */
export async function pollOrderStatus({
  merchantBaseUrl,
  orderId,
  intervalMs = 1000,
  maxAttempts = 60,
  onUpdate,
  signal,
  fetchImpl = fetch,
}) {
  if (!merchantBaseUrl) throw new TypeError("merchantBaseUrl is required");
  if (!orderId) throw new TypeError("orderId is required");

  const baseUrl = merchantBaseUrl.replace(/\/+$/, "");
  const statusUrl = `${baseUrl}/orders/${encodeURIComponent(orderId)}`;

  for (let attempt = 1; attempt <= maxAttempts; attempt += 1) {
    if (signal?.aborted) {
      throw signal.reason ?? new Error("Polling aborted");
    }

    const response = await fetchImpl(statusUrl, {
      method: "GET",
      headers: { Accept: "application/json" },
      signal,
    });
    const order = await response.json();
    if (!response.ok) {
      const message = order?.error?.message ?? `Failed to fetch order status (${response.status})`;
      throw new Error(message);
    }

    if (typeof onUpdate === "function") {
      onUpdate(order);
    }

    if (TERMINAL_ORDER_STATUSES.has(order.status)) {
      return order;
    }

    if (attempt < maxAttempts) {
      await wait(intervalMs, signal);
    }
  }

  throw new Error(`Order ${orderId} did not settle within ${maxAttempts} polling attempts`);
}
