---
paths:
  - "programs/**"
  - "crates/**"
  - "services/**"
  - "sdks/**"
  - "apps/mcp-server/**"
  - "contracts/**"
---

# Money handling

- Amounts are integer base units. Rust `u64` (or `u128` for intermediate math), Go `int64`/`uint64` or `*big.Int`, SQL `BIGINT` or `NUMERIC(39,0)`, TS `bigint`, Python `int`, JSON decimal digit strings.
- Never use `f32`, `f64`, `float64`, JS `number` or Python `float` for an amount, a fee or a rate applied to an amount. Express rates in basis points as integers.
- Every amount is paired with its mint (on-chain) or asset plus network (off-chain). A function that takes an amount takes the mint too.
- Convert to display units only at the presentation edge, using the mint's decimals read from chain or the registry, never a hard-coded `6`.
- Use checked arithmetic. Overflow returns a named error; it never wraps or saturates silently.
- Rounding on fees and splits is explicit and documented, and favors the payer unless an ADR says otherwise.
- Token-2022 mints can take a transfer fee or have a permanent delegate. Net received amounts come from balance deltas, not from the requested amount.
