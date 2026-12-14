import assert from "node:assert/strict";
import { describe, test } from "node:test";

const BASE58_MINT_RE = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;
const INTEGER_STRING_RE = /^[0-9]+$/;

const NON_RETRYABLE_OUTCOMES = new Set(["unresolved", "provisional"]);
const SETTLED_OUTCOMES = new Set(["confirmed", "finalized"]);

function parseBaseUnits(value, fieldName) {
  if (typeof value !== "string" || !INTEGER_STRING_RE.test(value)) {
    throw new Error(`${fieldName} must be a non-negative integer string`);
  }
  return BigInt(value);
}

function isCanonicalMint(asset) {
  return typeof asset === "string" && BASE58_MINT_RE.test(asset);
}

/**
 * Reference Go routing engine selector contract (ADR 0052 / RS-06).
 *
 * Enforces:
 * 1. Canonical (asset, network) mint matching (no symbol-only identifiers).
 * 2. Fail-closed refusal on unresolved, provisional, confirmed, or finalized prior attempts.
 * 3. Deterministic ranking by integer base-unit total cost (fee + slippage),
 *    circuit-breaker health, and lexical provider tie-breaking.
 * 4. Separation of quote_unavailable from payment failure.
 */
function selectRoute({ intent, quotes, priorAttempts = [], circuitBreakers = {}, now }) {
  if (!isCanonicalMint(intent.asset)) {
    return { ok: false, reason: "invalid_intent_asset", retryable: false };
  }

  const intentAmount = parseBaseUnits(intent.amount, "intent.amount");
  if (intentAmount <= 0n) {
    return { ok: false, reason: "invalid_intent_amount", retryable: false };
  }

  const nowMs = Date.parse(now);
  if (Number.isNaN(nowMs)) {
    throw new Error("now must be a valid ISO-8601 timestamp");
  }

  const intentExpiresMs = Date.parse(intent.expires_at);
  if (Number.isNaN(intentExpiresMs) || intentExpiresMs <= nowMs) {
    return { ok: false, reason: "intent_expired", retryable: false };
  }

  for (const attempt of priorAttempts) {
    if (attempt.intent_id !== intent.intent_id) {
      continue;
    }
    if (SETTLED_OUTCOMES.has(attempt.outcome)) {
      return {
        ok: false,
        reason: "already_settled",
        blockingAttemptId: attempt.receipt_id,
        retryable: false,
      };
    }
    if (NON_RETRYABLE_OUTCOMES.has(attempt.outcome)) {
      return {
        ok: false,
        reason: "ambiguous_prior_attempt",
        blockingAttemptId: attempt.receipt_id,
        blockingOutcome: attempt.outcome,
        retryable: false,
      };
    }
    if (attempt.outcome !== "failed") {
      return {
        ok: false,
        reason: "unknown_prior_attempt_outcome",
        blockingAttemptId: attempt.receipt_id,
        retryable: false,
      };
    }
  }

  const failedProviders = new Set(
    priorAttempts
      .filter((a) => a.intent_id === intent.intent_id && a.outcome === "failed")
      .map((a) => a.provider),
  );

  const rejected = [];
  const eligible = [];

  for (const quote of quotes) {
    if (quote.intent_id !== intent.intent_id || quote.intent_revision !== intent.revision) {
      rejected.push({ quote_id: quote.quote_id, reason: "intent_mismatch" });
      continue;
    }
    if (!isCanonicalMint(quote.asset) || quote.asset !== intent.asset) {
      rejected.push({ quote_id: quote.quote_id, reason: "asset_mismatch" });
      continue;
    }
    if (quote.network !== intent.network) {
      rejected.push({ quote_id: quote.quote_id, reason: "network_mismatch" });
      continue;
    }
    const validUntilMs = Date.parse(quote.valid_until);
    if (Number.isNaN(validUntilMs) || validUntilMs <= nowMs) {
      rejected.push({ quote_id: quote.quote_id, reason: "quote_expired" });
      continue;
    }
    const receiveAmount = parseBaseUnits(quote.receive_amount, "quote.receive_amount");
    if (receiveAmount < intentAmount) {
      rejected.push({ quote_id: quote.quote_id, reason: "insufficient_receive_amount" });
      continue;
    }
    const breakerState = circuitBreakers[quote.provider] ?? "closed";
    if (breakerState === "open") {
      rejected.push({ quote_id: quote.quote_id, reason: "circuit_open" });
      continue;
    }
    if (failedProviders.has(quote.provider)) {
      rejected.push({ quote_id: quote.quote_id, reason: "provider_already_failed" });
      continue;
    }

    const feeAmount = parseBaseUnits(quote.fee_amount, "quote.fee_amount");
    const slippageAmount = parseBaseUnits(
      quote.expected_slippage_amount ?? "0",
      "quote.expected_slippage_amount",
    );

    eligible.push({
      quote,
      totalCost: feeAmount + slippageAmount,
      healthRank: breakerState === "closed" ? 0 : 1,
    });
  }

  if (eligible.length === 0) {
    return {
      ok: false,
      reason: "quote_unavailable",
      intentStatusUnchanged: true,
      rejected,
    };
  }

  eligible.sort((a, b) => {
    if (a.totalCost !== b.totalCost) {
      return a.totalCost < b.totalCost ? -1 : 1;
    }
    if (a.healthRank !== b.healthRank) {
      return a.healthRank - b.healthRank;
    }
    if (a.quote.provider !== b.quote.provider) {
      return a.quote.provider.localeCompare(b.quote.provider);
    }
    return a.quote.quote_id.localeCompare(b.quote.quote_id);
  });

  return {
    ok: true,
    selected: eligible[0].quote,
    ranked: eligible.map((item) => item.quote.quote_id),
    rejected,
  };
}

const DEVNET_USDC_MINT = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU";
const MIRROR_USDG_MINT = "2u1tszSeqZ3qBWF3uNGPFc8TzMk2tdiwknnRMWGWjGWH";
const NOW = "2026-12-14T10:00:00Z";

function makeIntent(overrides = {}) {
  return {
    intent_id: "01950000-0000-7000-8000-000000000001",
    revision: 1,
    organization_id: "org_01",
    amount: "10000000",
    asset: DEVNET_USDC_MINT,
    network: "solana:devnet",
    destination: "5GjsznPLACW5vndJ6cVehm2SDbTZ8b4kYVBas3u9SKTG",
    expires_at: "2026-12-14T10:15:00Z",
    idempotency_key: "idem-rs06-001",
    payment_mode: "immediate",
    ...overrides,
  };
}

function makeQuote(overrides = {}) {
  return {
    quote_id: "qt_01",
    intent_id: "01950000-0000-7000-8000-000000000001",
    intent_revision: 1,
    provider: "solana_direct",
    rail: "solana_program",
    send_amount: "10000000",
    receive_amount: "10000000",
    fee_amount: "5000",
    expected_slippage_amount: "0",
    asset: DEVNET_USDC_MINT,
    network: "solana:devnet",
    valid_until: "2026-12-14T10:00:30Z",
    ...overrides,
  };
}

describe("RS-06 routing selection and failover invariants", () => {
  test("ranks providers deterministically by integer total cost, health, and provider name", () => {
    const intent = makeIntent();
    const quotes = [
      makeQuote({
        quote_id: "qt_circle",
        provider: "circle_mint",
        rail: "provider",
        fee_amount: "25000",
        expected_slippage_amount: "0",
      }),
      makeQuote({
        quote_id: "qt_jup",
        provider: "jupiter_swap",
        rail: "solana_program",
        fee_amount: "3000",
        expected_slippage_amount: "4000",
      }),
      makeQuote({
        quote_id: "qt_direct",
        provider: "solana_direct",
        rail: "solana_program",
        fee_amount: "5000",
        expected_slippage_amount: "0",
      }),
    ];

    const first = selectRoute({ intent, quotes, now: NOW });
    const reversed = selectRoute({ intent, quotes: [...quotes].reverse(), now: NOW });

    assert.equal(first.ok, true);
    assert.equal(first.selected.quote_id, "qt_direct");
    assert.deepEqual(first.ranked, ["qt_direct", "qt_jup", "qt_circle"]);
    assert.deepEqual(reversed.ranked, first.ranked);
  });

  test("prefers closed circuit-breaker provider over half_open on equal cost and excludes open", () => {
    const intent = makeIntent();
    const quotes = [
      makeQuote({ quote_id: "qt_open", provider: "alpha_ramp", fee_amount: "1000" }),
      makeQuote({ quote_id: "qt_half", provider: "beta_ramp", fee_amount: "5000" }),
      makeQuote({ quote_id: "qt_closed", provider: "gamma_ramp", fee_amount: "5000" }),
    ];

    const result = selectRoute({
      intent,
      quotes,
      circuitBreakers: {
        alpha_ramp: "open",
        beta_ramp: "half_open",
        gamma_ramp: "closed",
      },
      now: NOW,
    });

    assert.equal(result.ok, true);
    assert.equal(result.selected.provider, "gamma_ramp");
    assert.deepEqual(result.ranked, ["qt_closed", "qt_half"]);
    assert.deepEqual(result.rejected, [{ quote_id: "qt_open", reason: "circuit_open" }]);
  });

  test("enforces canonical mint address and network matching and rejects symbol-only assets", () => {
    const symbolIntent = makeIntent({ asset: "USDC" });
    const symbolResult = selectRoute({ intent: symbolIntent, quotes: [makeQuote()], now: NOW });
    assert.equal(symbolResult.ok, false);
    assert.equal(symbolResult.reason, "invalid_intent_asset");

    const intent = makeIntent();
    const quotes = [
      makeQuote({ quote_id: "qt_symbol", asset: "USDC" }),
      makeQuote({ quote_id: "qt_wrong_mint", asset: MIRROR_USDG_MINT }),
      makeQuote({ quote_id: "qt_wrong_net", network: "solana:mainnet-beta" }),
      makeQuote({ quote_id: "qt_expired", valid_until: "2026-12-14T10:00:00Z" }),
      makeQuote({ quote_id: "qt_stale_rev", intent_revision: 2 }),
      makeQuote({ quote_id: "qt_short", receive_amount: "9999999" }),
    ];

    const result = selectRoute({ intent, quotes, now: NOW });
    assert.equal(result.ok, false);
    assert.equal(result.reason, "quote_unavailable");
    assert.equal(result.intentStatusUnchanged, true);
    assert.deepEqual(result.rejected, [
      { quote_id: "qt_symbol", reason: "asset_mismatch" },
      { quote_id: "qt_wrong_mint", reason: "asset_mismatch" },
      { quote_id: "qt_wrong_net", reason: "network_mismatch" },
      { quote_id: "qt_expired", reason: "quote_expired" },
      { quote_id: "qt_stale_rev", reason: "intent_mismatch" },
      { quote_id: "qt_short", reason: "insufficient_receive_amount" },
    ]);
  });

  test("fails closed and refuses provider failover on unresolved or provisional prior attempt", () => {
    const intent = makeIntent();
    const quotes = [
      makeQuote({ quote_id: "qt_direct", provider: "solana_direct" }),
      makeQuote({ quote_id: "qt_circle", provider: "circle_mint", rail: "provider" }),
    ];

    for (const outcome of ["unresolved", "provisional"]) {
      const result = selectRoute({
        intent,
        quotes,
        priorAttempts: [
          {
            receipt_id: `rcpt_${outcome}`,
            intent_id: intent.intent_id,
            provider: "solana_direct",
            outcome,
          },
        ],
        now: NOW,
      });

      assert.equal(result.ok, false);
      assert.equal(result.reason, "ambiguous_prior_attempt");
      assert.equal(result.blockingOutcome, outcome);
      assert.equal(result.retryable, false);
    }
  });

  test("refuses routing when intent already has a confirmed or finalized receipt", () => {
    const intent = makeIntent();
    const quotes = [makeQuote()];

    for (const outcome of ["confirmed", "finalized"]) {
      const result = selectRoute({
        intent,
        quotes,
        priorAttempts: [
          {
            receipt_id: `rcpt_${outcome}`,
            intent_id: intent.intent_id,
            provider: "solana_direct",
            outcome,
          },
        ],
        now: NOW,
      });

      assert.equal(result.ok, false);
      assert.equal(result.reason, "already_settled");
      assert.equal(result.retryable, false);
    }
  });

  test("fails over to the next healthy provider only after a verified terminal failed attempt", () => {
    const intent = makeIntent();
    const quotes = [
      makeQuote({ quote_id: "qt_direct", provider: "solana_direct", fee_amount: "5000" }),
      makeQuote({ quote_id: "qt_circle", provider: "circle_mint", rail: "provider", fee_amount: "25000" }),
    ];

    const result = selectRoute({
      intent,
      quotes,
      priorAttempts: [
        {
          receipt_id: "rcpt_failed_1",
          intent_id: intent.intent_id,
          provider: "solana_direct",
          outcome: "failed",
        },
      ],
      now: NOW,
    });

    assert.equal(result.ok, true);
    assert.equal(result.selected.provider, "circle_mint");
    assert.equal(result.selected.asset, intent.asset);
    assert.equal(result.selected.receive_amount, intent.amount);
    assert.deepEqual(result.rejected, [{ quote_id: "qt_direct", reason: "provider_already_failed" }]);
  });
});
