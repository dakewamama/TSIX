// Pure helpers for the capstone payment flow (spec IX-01 and IX-02, Off-chain):
// build the exact message, decode it back into a preview, check that every
// signature covers exactly the previewed bytes, and verify the receipt.
import {
  appendTransactionMessageInstruction,
  compileTransaction,
  createTransactionMessage,
  decompileTransactionMessage,
  getBase58Decoder,
  getCompiledTransactionMessageDecoder,
  getPublicKeyFromAddress,
  pipe,
  setTransactionMessageFeePayerSigner,
  setTransactionMessageLifetimeUsingBlockhash,
  verifySignature,
} from "@solana/kit";
import * as client from "@tsix/agent-payments-client";
import {
  TSIX_AGENT_PAYMENTS_PROGRAM_ADDRESS,
  getTsixAgentPaymentsErrorMessage,
  findRegistrationPda,
  getExecutePaymentInstructionAsync,
  getRegisterAgentInstructionAsync,
  parseExecutePaymentInstruction,
  parseRegisterAgentInstruction,
} from "@tsix/agent-payments-client";

export const toHex = (bytes) => Buffer.from(bytes).toString("hex");

export function parsePaymentId(hex) {
  if (!/^[0-9a-fA-F]{32}$/.test(hex)) throw new Error("payment ID must be 32 hex characters (16 bytes)");
  return Uint8Array.from(Buffer.from(hex, "hex"));
}

export function parseAmount(value) {
  if (!/^[0-9]+$/.test(String(value))) throw new Error("amount must be a whole number of base units");
  const amount = BigInt(value);
  if (amount > 0xffff_ffff_ffff_ffffn) throw new Error("amount exceeds u64");
  return amount;
}

function compile(feePayer, instruction, lifetime) {
  return compileTransaction(
    pipe(
      createTransactionMessage({ version: 0 }),
      (m) => setTransactionMessageFeePayerSigner(feePayer, m),
      (m) => setTransactionMessageLifetimeUsingBlockhash(lifetime, m),
      (m) => appendTransactionMessageInstruction(instruction, m),
    ),
  );
}

/** Unsigned IX-01 transaction. The owner pays fees and rent. */
export async function buildRegistration({ owner, agent, lifetime }) {
  const instruction = await getRegisterAgentInstructionAsync({ owner, agent });
  return compile(owner, instruction, lifetime);
}

/** Unsigned IX-02 transaction. The owner pays fees and rent; the agent co-signs. */
export async function buildPayment({ owner, agent, terms, lifetime }) {
  const [registration] = await findRegistrationPda({ owner: owner.address, agent: agent.address });
  const instruction = await getExecutePaymentInstructionAsync({
    owner,
    agent,
    registration,
    mint: terms.mint,
    source: terms.source,
    destination: terms.destination,
    paymentId: terms.paymentId,
    merchant: terms.merchant,
    amount: terms.amount,
    expiresAt: terms.expiresAt,
  });
  return compile(owner, instruction, lifetime);
}

/**
 * Decodes the transaction's own message bytes, not the CLI inputs, so the
 * preview shows exactly what the signers are about to sign.
 */
export function previewTransaction(transaction) {
  const compiled = getCompiledTransactionMessageDecoder().decode(transaction.messageBytes);
  const message = decompileTransactionMessage(compiled);
  if (message.instructions.length !== 1) {
    throw new Error(`expected exactly one instruction, found ${message.instructions.length}`);
  }
  const [instruction] = message.instructions;
  if (instruction.programAddress !== TSIX_AGENT_PAYMENTS_PROGRAM_ADDRESS) {
    throw new Error(`unexpected program ${instruction.programAddress}`);
  }
  const feePayer = message.feePayer.address;

  try {
    const { accounts, data } = parseExecutePaymentInstruction(instruction);
    return {
      kind: "execute_payment",
      feePayer,
      owner: accounts.owner.address,
      agent: accounts.agent.address,
      registration: accounts.registration.address,
      receipt: accounts.receipt.address,
      merchant: data.merchant,
      mint: accounts.mint.address,
      source: accounts.source.address,
      destination: accounts.destination.address,
      paymentId: toHex(data.paymentId),
      amount: data.amount,
      expiresAt: data.expiresAt,
    };
  } catch (paymentError) {
    try {
      const { accounts, data } = parseRegisterAgentInstruction(instruction);
      return {
        kind: "register_agent",
        feePayer,
        owner: accounts.owner.address,
        agent: data.agent,
        registration: accounts.registration.address,
      };
    } catch {
      throw paymentError;
    }
  }
}

export function formatPreview(preview) {
  const rows = Object.entries(preview).map(([k, v]) => `  ${k.padEnd(13)} ${typeof v === "bigint" ? v.toString() : v}`);
  if (preview.kind === "execute_payment") {
    rows.push(`  ${"expires (UTC)".padEnd(13)} ${new Date(Number(preview.expiresAt) * 1000).toISOString()}`);
  }
  return rows.join("\n");
}

/** Collects one signer's signature over the exact compiled message. */
export async function signWith(signer, transaction) {
  const [signatures] = await signer.signTransactions([transaction]);
  return { ...transaction, signatures: { ...transaction.signatures, ...signatures } };
}

/**
 * Every required signature must be present and verify against `previewedBytes`.
 * Returns a list of problems; an empty list means the signed message is the preview.
 */
export async function verifySignedMatchesPreview(signed, previewedBytes) {
  const problems = [];
  if (Buffer.compare(Buffer.from(signed.messageBytes), Buffer.from(previewedBytes)) !== 0) {
    problems.push("signed message bytes differ from the previewed message");
  }
  for (const [address, signature] of Object.entries(signed.signatures)) {
    if (!signature) {
      problems.push(`missing signature from ${address}`);
      continue;
    }
    const key = await getPublicKeyFromAddress(address);
    if (!(await verifySignature(key, signature, previewedBytes))) {
      problems.push(`signature from ${address} does not cover the previewed message`);
    }
  }
  return problems;
}

/**
 * Completion is shown only when the receipt matches the previewed terms and the
 * token balances moved by exactly the amount (spec IX-02 Off-chain).
 */
export function verifyPaymentOutcome(preview, receipt, before, after) {
  const problems = [];
  const expect = (field, actual, expected) => {
    if (String(actual) !== String(expected)) problems.push(`receipt ${field} is ${actual}, expected ${expected}`);
  };
  if (!receipt) return ["receipt account not found"];
  expect("owner", receipt.owner, preview.owner);
  expect("agent", receipt.agent, preview.agent);
  expect("merchant", receipt.merchant, preview.merchant);
  expect("mint", receipt.mint, preview.mint);
  expect("source", receipt.source, preview.source);
  expect("destination", receipt.destination, preview.destination);
  expect("paymentId", toHex(receipt.paymentId), preview.paymentId);
  expect("amount", receipt.amount, preview.amount);
  expect("expiresAt", receipt.expiresAt, preview.expiresAt);

  if (before.source - after.source !== preview.amount) {
    problems.push(`source moved by ${before.source - after.source}, expected ${preview.amount}`);
  }
  if (after.destination - before.destination !== preview.amount) {
    problems.push(`destination moved by ${after.destination - before.destination}, expected ${preview.amount}`);
  }
  return problems;
}

const ERROR_PREFIX = "TSIX_AGENT_PAYMENTS_ERROR__";
const ERROR_NAMES = new Map(
  Object.entries(client)
    .filter(([key]) => key.startsWith(ERROR_PREFIX))
    .map(([key, code]) => [code, key.slice(ERROR_PREFIX.length).toLowerCase().replace(/(^|_)(\w)/g, (_, __, c) => c.toUpperCase())]),
);

/**
 * Finds a program error in a failed send. A program error from preflight
 * simulation means the transaction did not land, so it is a definite refusal.
 * Returns null when the outcome is unknown; callers must not call that a failure.
 */
export function programRefusal(error) {
  let code = null;
  for (let e = error, depth = 0; e && depth < 12 && code === null; e = e.cause, depth++) {
    if (typeof e.context?.code === "number" && "index" in e.context) code = e.context.code;
  }
  if (code === null) {
    const m = /custom program error: (0x[0-9a-f]+|\d+)/i.exec(String(error?.message ?? error));
    if (m) code = Number(m[1]);
  }
  if (code === null || !ERROR_NAMES.has(code)) return null;
  return { code, name: ERROR_NAMES.get(code), message: getTsixAgentPaymentsErrorMessage(code) };
}

export const signatureOf =(signed, address) => getBase58Decoder().decode(signed.signatures[address]);
