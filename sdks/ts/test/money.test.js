import { test } from "node:test";
import assert from "node:assert/strict";
import { parseBaseUnits } from "../src/index.js";

test("accepts digit strings and bigints", () => {
  assert.equal(parseBaseUnits("30"), 30n);
  assert.equal(parseBaseUnits(30n), 30n);
});

test("rejects numbers and decimals", () => {
  assert.throws(() => parseBaseUnits(30));
  assert.throws(() => parseBaseUnits("30.5"));
});
