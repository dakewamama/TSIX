// Shared-budget arithmetic for RS-10. Swig TokenLimit is charged when a role
// moves funds out of the wallet and is never credited back when funds flow in,
// such as a Payment Channels withdrawPayer refund. The vault design in the
// formal spending-authority model credits unused session capacity back. These
// helpers keep that distinction explicit for the harness and its unit test.

export const RS10 = Object.freeze({
  limit: 100_000_000n,
  direct: 60_000_000n,
  session: 50_000_000n,
  settled: 30_000_000n,
  refund: 20_000_000n,
});

export function budget(limit = RS10.limit) {
  return { limit, spent: 0n };
}

export function remaining(state) {
  return state.limit - state.spent;
}

export function canSpend(state, amount) {
  return amount <= remaining(state);
}

export function charge(state, amount) {
  if (!canSpend(state, amount)) {
    return { ok: false, state };
  }
  return { ok: true, state: { limit: state.limit, spent: state.spent + amount } };
}

// Swig charges limits on outflow only. An inflow leaves the charged amount
// unchanged, so refunded session capacity is not spendable again.
export function onInflow(state, _amount) {
  return state;
}

export function scenarioDirectThenSession(limit = RS10.limit) {
  const direct = charge(budget(limit), RS10.direct);
  const session = charge(direct.state, RS10.session);
  return { direct, session, remaining: remaining(direct.state) };
}

export function scenarioSessionThenDirect(limit = RS10.limit) {
  const session = charge(budget(limit), RS10.session);
  const direct = charge(session.state, RS10.direct);
  return { session, direct, remaining: remaining(session.state) };
}

export function scenarioPartialSettle(limit = RS10.limit, funding = limit) {
  const session = charge(budget(limit), RS10.session);
  // The wallet is funded above the role limit so the Swig limit, not the token
  // balance, is the binding constraint.
  let balance = funding - RS10.session;
  // settleAndSeal commits 30 and withdrawPayer returns the unused 20.
  balance += RS10.refund;
  const afterRefund = onInflow(session.state, RS10.refund);
  const direct = charge(afterRefund, RS10.direct);
  return { session, direct, balance, remaining: remaining(afterRefund) };
}

// Vault comparison: the formal model releases deposit - settled back to the
// shared budget, so the same 60-unit direct payment fits after a 30 settle.
export function scenarioVaultPartialSettle(limit = RS10.limit) {
  const session = charge(budget(limit), RS10.session);
  const released = { limit: session.state.limit, spent: session.state.spent - RS10.refund };
  const direct = charge(released, RS10.direct);
  return { session, direct, remaining: remaining(direct.state) };
}
