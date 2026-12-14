import test from "node:test";
import assert from "node:assert/strict";
import {
  runPlatformDemo,
  USDC_DEVNET_MINT,
  TSIX_PAYMENTS_PROGRAM_ID,
} from "../demo-platform.mjs";

function assertZeroSumLedger(batches) {
  assert.ok(batches.length > 0, "expected at least one ledger batch");
  for (const batch of batches) {
    const totalsByMint = new Map();
    for (const entry of batch.entries) {
      const prev = totalsByMint.get(entry.mint) ?? 0n;
      totalsByMint.set(entry.mint, prev + BigInt(entry.amount));
    }
    assert.ok(totalsByMint.size > 0, `batch ${batch.ref} must contain entries`);
    for (const [mint, sum] of totalsByMint.entries()) {
      assert.equal(sum, 0n, `ledger batch ${batch.ref} for mint ${mint} must balance to zero`);
    }
  }
}

test("L-06 platform demo: Flows A, B and C succeed with matching receipts and zero-sum ledgers", async () => {
  const result = await runPlatformDemo({ silent: true });

  // Flow A: Direct Merchant Stablecoin Payment
  assert.equal(result.flowA.status, "succeeded");
  assert.equal(result.flowA.revision, 3);
  assert.equal(result.flowA.routeRail, "direct");
  assert.equal(result.flowA.programId, TSIX_PAYMENTS_PROGRAM_ID);
  assert.equal(result.flowA.replayedIntentId, result.flowA.intentId);
  assert.ok(result.flowA.signature, "Flow A must produce a settlement signature");
  assert.equal(result.flowA.signature, result.flowA.attemptSignature);
  assert.equal(result.flowA.ledgerBatches.length, 2);
  assert.equal(result.flowA.ledgerBalanced, true);
  assertZeroSumLedger(result.flowA.ledgerBatches);

  // Flow B: Routed Cross-Mint Settlement
  assert.equal(result.flowB.status, "succeeded");
  assert.equal(result.flowB.revision, 3);
  assert.equal(result.flowB.settlementMint, USDC_DEVNET_MINT);
  assert.notEqual(result.flowB.payerMint, result.flowB.settlementMint);
  assert.equal(result.flowB.selectedProvider, "JupiterV2");
  assert.ok(
    BigInt(result.flowB.quote.out_amount) >= 2000000n,
    "JupiterV2 quote out_amount must satisfy required_amount",
  );
  assert.equal(result.flowB.failoverBlockedStatus, 409);
  assert.equal(result.flowB.failoverBlockedCode, "failover_blocked");
  assert.notEqual(result.flowB.reconciledAttemptId, result.flowB.settledAttemptId);
  assert.ok(result.flowB.signature, "Flow B must produce a settlement signature");
  assert.equal(result.flowB.signature, result.flowB.attemptSignature);
  assert.equal(result.flowB.ledgerBatches.length, 2);
  assert.equal(result.flowB.ledgerBalanced, true);
  assertZeroSumLedger(result.flowB.ledgerBatches);

  // Flow C: AI Agent Pays TSIX Merchant with Approval Handoff
  assert.equal(result.flowC.budget.mint, USDC_DEVNET_MINT);
  assert.equal(result.flowC.budget.remaining, "10000000");
  assert.equal(result.flowC.budget.auto_approve_limit, "1000000");
  assert.equal(result.flowC.refusedOutcome, "denied");
  assert.equal(result.flowC.refusedReason, "exceeds_hard_limit");
  assert.equal(result.flowC.challengeOutcome, "requires_approval");
  assert.match(result.flowC.approvalId, /^apr_[a-f0-9]{20}$/);
  assert.ok(result.flowC.magicLinkUrl.includes(result.flowC.approvalId));
  assert.equal(result.flowC.approvalStatus, "approved");
  assert.equal(result.flowC.polledApprovalStatus, "approved");
  assert.equal(result.flowC.signCount, 1);
  assert.equal(result.flowC.replayedExecutionId, result.flowC.executionId);
  assert.equal(result.flowC.replayedSignature, result.flowC.executionSignature);
  assert.equal(result.flowC.status, "succeeded");
  assert.equal(result.flowC.revision, 3);
  assert.equal(result.flowC.settlementSignature, result.flowC.executionSignature);
  assert.equal(result.flowC.ledgerBatches.length, 2);
  assert.equal(result.flowC.ledgerBalanced, true);
  assertZeroSumLedger(result.flowC.ledgerBatches);

  // Public-API-only boundary proof (zero shared database)
  assert.equal(result.flowC.isolatedBoundary.paymentsCoreDb, "payments");
  assert.equal(result.flowC.isolatedBoundary.agentControlDb, "agents");
  assert.equal(result.flowC.isolatedBoundary.sharedDatabase, false);

  // Aggregate ledger summary
  assert.equal(result.ledgerSummary.totalBatches, 6);
  assert.equal(result.ledgerSummary.allBalanced, true);
});
