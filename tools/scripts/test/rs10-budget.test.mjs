import assert from "node:assert/strict";
import { test } from "node:test";
import {
  RS10,
  canSpend,
  charge,
  onInflow,
  remaining,
  scenarioDirectThenSession,
  scenarioPartialSettle,
  scenarioSessionThenDirect,
  scenarioVaultPartialSettle,
} from "../../../docs/research/rs-10-budget.mjs";

test("rs10 direct then session: the shared 100-unit budget refuses the 50-unit session", () => {
  const r = scenarioDirectThenSession();
  assert.equal(r.direct.ok, true);
  assert.equal(r.session.ok, false);
  assert.equal(r.remaining, RS10.limit - RS10.direct);
});

test("rs10 session then direct: the reversed order refuses the 60-unit payment", () => {
  const r = scenarioSessionThenDirect();
  assert.equal(r.session.ok, true);
  assert.equal(r.direct.ok, false);
  assert.equal(r.remaining, RS10.limit - RS10.session);
});

test("rs10 partial settle: a refund restores the token balance but not the Swig limit", () => {
  const r = scenarioPartialSettle();
  assert.equal(r.session.ok, true);
  assert.equal(r.balance, RS10.limit - RS10.settled);
  assert.equal(r.remaining, RS10.limit - RS10.session);
  assert.equal(r.direct.ok, false);
});

test("rs10 vault comparison: releasing settled capacity makes the same payment fit", () => {
  const r = scenarioVaultPartialSettle();
  assert.equal(r.session.ok, true);
  assert.equal(r.direct.ok, true);
  assert.equal(r.remaining, RS10.limit - RS10.settled - RS10.direct);
});

test("rs10 inflow keeps the charged amount", () => {
  const charged = charge({ limit: 100n, spent: 50n }, 0n);
  assert.equal(remaining(onInflow(charged.state, 20n)), 50n);
  assert.equal(canSpend(onInflow(charged.state, 20n), 60n), false);
});
