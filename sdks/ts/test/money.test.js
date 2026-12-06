import { test } from "node:test";
import assert from "node:assert/strict";
import { Money, parseBaseUnits } from "../src/index.js";

test("accepts digit strings and bigints", () => {
  assert.equal(parseBaseUnits("30"), 30n);
  assert.equal(parseBaseUnits(30n), 30n);
});

test("rejects numbers and decimals", () => {
  assert.throws(() => parseBaseUnits(30));
  assert.throws(() => parseBaseUnits("30.5"));
});

const mint = "So11111111111111111111111111111111111111112";

test("keeps the mint with an exact u64 base-unit amount", () => {
  const money = new Money("18446744073709551615", mint);
  assert.equal(money.amount, 18446744073709551615n);
  assert.deepEqual(JSON.parse(JSON.stringify(money)), { amount: "18446744073709551615", mint });
  assert.throws(() => { money.mint = "other"; }, TypeError);
});

test("rejects invalid amounts and Base58 values of the wrong decoded length", () => {
  for (const amount of [1.25, 1, -1n, "18446744073709551616"]) {
    assert.throws(() => new Money(amount, mint));
  }
  for (const address of ["USDC", "1".repeat(33), "z".repeat(44), mint.replace("S", "0")]) {
    assert.throws(() => new Money(1n, address), TypeError);
  }
  assert.equal(new Money(0n, "1".repeat(32)).amount, 0n);
});
