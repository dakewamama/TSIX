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
