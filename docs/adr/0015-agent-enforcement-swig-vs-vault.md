# 0015. Agent spending enforcement: Swig versus custom tsix_agent_vault

- Status: Proposed (decided by RS-01)
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Jeremy
- Roadmap issue: RS-01

## Context

Phase 2 needs on-chain budgets, permissions, delegation and revocation for agents. Swig provides programmable wallets with roles, token spending limits, recurring windows, destination restrictions and program allowlists. The fallback is a custom `tsix_agent_vault` program.

## Decision

Pending RS-01. Custom fallback design:
- Vault, Agent, AllowEntry, SessionKey and PendingApproval PDAs.
- Per-transaction, rolling 24-hour, 30-day and lifetime limits; mint bitmask; merchant allowlist; delegation depth up to 3 with spend charged to ancestors; pinned Token-2022 hook programs; guardian pause; owner withdraw always available.
- Events through `emit_cpi!`; upgrade authority on Squads v4.

RS-01 must test delegated execution and revocation on devnet and record evidence (ADR 0025). Experiment 3 (RS-10) checks whether one budget can cover direct payments and sessions.

## Alternatives considered

- Swig: audited, existing primitives; authority boundaries and shared-allowance semantics must be proven.
- Custom vault: exact fit and full control; a new program to secure and audit.

## Consequences

- AC-03 implements the selected option.
- This ADR moves to Accepted when RS-01 closes.

## References

- docs/architecture/system-design.md sections 0.3 and 4
- Spec: "Stablecoin and Agent Payment Infrastructure" (Team 6, 20 November 2026), Wallet authority and recurring delegation
