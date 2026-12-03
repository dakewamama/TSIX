/**
 * Parses a base-unit amount. Amounts are decimal digit strings or bigints, never numbers.
 * @param {string | bigint} value
 * @returns {bigint}
 */
export function parseBaseUnits(value) {
  if (typeof value === "bigint") {
    if (value < 0n) throw new RangeError("amount must not be negative");
    return value;
  }
  if (typeof value !== "string" || !/^\d+$/.test(value)) {
    throw new TypeError("amount must be a decimal digit string or bigint");
  }
  return BigInt(value);
}
import { isSolanaAddress } from "./base58.js";

export { signAgentRequest } from "./agent-auth.js";
export { verifyWebhook } from "./webhook.js";


/** Solana token amount in unsigned 64-bit base units. */
export class Money {
  /**
   * @param {string | bigint} amount
   * @param {string} mint
   */
  constructor(amount, mint) {
    const units = parseBaseUnits(amount);
    if (units > (1n << 64n) - 1n) throw new RangeError("amount exceeds u64");
    if (!isSolanaAddress(mint)) throw new TypeError("mint must be a Solana address");
    /** @readonly */
    this.amount = units;
    /** @readonly */
    this.mint = mint;
    Object.freeze(this);
  }

  toJSON() {
    return { amount: this.amount.toString(), mint: this.mint };
  }
}
