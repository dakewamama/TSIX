import assert from "node:assert/strict";
import { test } from "node:test";
import { address, blockhash, generateKeyPairSigner } from "@solana/kit";
import { findReceiptPda } from "@tsix/agent-payments-client";
import {
  buildPayment,
  buildRegistration,
  parseAmount,
  parsePaymentId,
  previewTransaction,
  programRefusal,
  signWith,
  toHex,
  verifyPaymentOutcome,
  verifySignedMatchesPreview,
} from "../src/payment.mjs";

const lifetime = { blockhash: blockhash("11111111111111111111111111111111"), lastValidBlockHeight: 100n };
const MINT = address("4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU");

async function fixture() {
  const [owner, agent, merchant, source, destination] = await Promise.all(
    Array.from({ length: 5 }, () => generateKeyPairSigner()),
  );
  const terms = {
    merchant: merchant.address,
    mint: MINT,
    source: source.address,
    destination: destination.address,
    amount: 25n,
    paymentId: parsePaymentId("00112233445566778899aabbccddeeff"),
    expiresAt: 1_900_000_000n,
  };
  const unsigned = await buildPayment({ owner, agent, terms, lifetime });
  return { owner, agent, terms, unsigned };
}

test("payment preview is decoded from the message bytes", async () => {
  const { owner, agent, terms, unsigned } = await fixture();
  const preview = previewTransaction(unsigned);
  const [receipt] = await findReceiptPda({ owner: owner.address, paymentId: terms.paymentId });

  assert.equal(preview.kind, "execute_payment");
  assert.equal(preview.feePayer, owner.address);
  assert.equal(preview.owner, owner.address);
  assert.equal(preview.agent, agent.address);
  assert.equal(preview.merchant, terms.merchant);
  assert.equal(preview.mint, MINT);
  assert.equal(preview.receipt, receipt);
  assert.equal(preview.amount, 25n);
  assert.equal(preview.paymentId, "00112233445566778899aabbccddeeff");
  assert.equal(preview.expiresAt, 1_900_000_000n);
});

test("registration preview shows the proposed agent key", async () => {
  const [owner, agent] = await Promise.all([generateKeyPairSigner(), generateKeyPairSigner()]);
  const preview = previewTransaction(await buildRegistration({ owner, agent: agent.address, lifetime }));
  assert.equal(preview.kind, "register_agent");
  assert.equal(preview.owner, owner.address);
  assert.equal(preview.agent, agent.address);
});

test("both co-signatures verify against the previewed bytes", async () => {
  const { owner, agent, unsigned } = await fixture();
  const signed = await signWith(owner, await signWith(agent, unsigned));
  assert.deepEqual(await verifySignedMatchesPreview(signed, unsigned.messageBytes), []);
});

test("a missing co-signature is reported", async () => {
  const { owner, agent, unsigned } = await fixture();
  const signed = await signWith(owner, unsigned);
  assert.deepEqual(await verifySignedMatchesPreview(signed, unsigned.messageBytes), [
    `missing signature from ${agent.address}`,
  ]);
});

test("tampering with the message after the preview is detected", async () => {
  const { owner, agent, unsigned } = await fixture();
  const signed = await signWith(owner, await signWith(agent, unsigned));
  const tampered = Uint8Array.from(signed.messageBytes);
  tampered[tampered.length - 9] ^= 0xff;
  const problems = await verifySignedMatchesPreview({ ...signed, messageBytes: tampered }, unsigned.messageBytes);
  assert.ok(problems.includes("signed message bytes differ from the previewed message"));

  const forged = await verifySignedMatchesPreview(signed, tampered);
  assert.equal(forged.filter((p) => p.includes("does not cover")).length, 2);
});

test("outcome verification requires a matching receipt and exact balance deltas", async () => {
  const { unsigned } = await fixture();
  const preview = previewTransaction(unsigned);
  const receipt = {
    owner: preview.owner,
    agent: preview.agent,
    merchant: preview.merchant,
    mint: preview.mint,
    source: preview.source,
    destination: preview.destination,
    paymentId: parsePaymentId(preview.paymentId),
    amount: preview.amount,
    expiresAt: preview.expiresAt,
  };
  const before = { source: 100n, destination: 0n };
  const after = { source: 75n, destination: 25n };

  assert.deepEqual(verifyPaymentOutcome(preview, receipt, before, after), []);
  assert.deepEqual(verifyPaymentOutcome(preview, null, before, after), ["receipt account not found"]);
  assert.deepEqual(verifyPaymentOutcome(preview, { ...receipt, amount: 24n }, before, after), [
    "receipt amount is 24, expected 25",
  ]);
  assert.equal(verifyPaymentOutcome(preview, receipt, before, { source: 76n, destination: 24n }).length, 2);
});

test("program refusals are named; unknown outcomes are not", () => {
  const nested = new Error("simulation failed", { cause: Object.assign(new Error("ix"), { context: { code: 6003, index: 0 } }) });
  assert.equal(programRefusal(nested).name, "ZeroAmount");
  assert.equal(programRefusal(new Error("custom program error: 0x1775")).name, "PaymentAlreadyCompleted");
  assert.equal(programRefusal(new Error("block height exceeded")), null);
  assert.equal(programRefusal(new Error("custom program error: 0x1")), null);
});

test("input parsing rejects malformed IDs and amounts", () => {
  assert.throws(() => parsePaymentId("abc"));
  assert.throws(() => parseAmount("1.5"));
  assert.throws(() => parseAmount("-1"));
  assert.throws(() => parseAmount("18446744073709551616"));
  assert.equal(parseAmount("18446744073709551615"), 0xffff_ffff_ffff_ffffn);
  assert.equal(toHex(parsePaymentId("ff".repeat(16))), "ff".repeat(16));
});
