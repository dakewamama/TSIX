# 0026. Codama-generated program clients on @solana/kit

- Status: Accepted
- Date: 2026-12-02
- Deciders: Team
- Owner: Alexander
- Roadmap issue: CP-08, CP-09

## Context

The capstone needs an off-chain client (spec IX-01 and IX-02, Off-chain) that previews the exact transaction, collects the owner and agent co-signatures and verifies the receipt. Later the MCP server, the TS SDK and the Rust `agent-control` service call the same program. Hand-written instruction encoders drift from the program as soon as an account or argument changes, and a drifted encoder that still builds a valid transaction is the failure the preview exists to prevent.

Two IDL facts shape the generator:

- The program creates its PDAs with `create_pda` (to accept prefunded addresses, REQ-02 and REQ-07), so the accounts are `UncheckedAccount`. Anchor then omits `AgentRegistration` and `PaymentReceipt` from the IDL.
- The Rust renderer pins Solana crates with `~`, which conflicts with the versions `anchor-lang` and `litesvm` already select in the shared workspace lockfile.

## Decision

- Generate TS and Rust clients with Codama from the Anchor IDL into `clients/<program>/{js,rust}`, manifests included, through `mise run gen`. `gen:check` fails CI on drift.
- Pin exact root devDependencies: `codama` 1.11.0, `@codama/nodes-from-anchor` 1.5.6, `@codama/renderers-js` 2.9.0, `@codama/renderers-rust` 3.1.3, `typescript` 6.0.3.
- The TS client and the capstone CLI use `@solana/kit` 8.6.0, the Codama JS renderer's target runtime.
- The program's `idl_accounts` test (behind `idl-build`) prints the account types from the Rust structs; `gen.mjs` merges them into the IDL before rendering.
- The Rust renderer gets caret `dependencyVersions` overrides for the Solana crates and `anchorTraits: false`, so the client joins the workspace without a second Solana version.
- The CLI (`apps/capstone-cli`) is plain ESM JavaScript on Node 22 with `node:test`. The preview is decoded from the compiled message bytes, and each signature is verified against those bytes before sending.

## Alternatives considered

- Anchor's TS client (`@coral-xyz/anchor`): depends on legacy `@solana/web3.js` 1.x, and builds from the IDL at runtime, so drift shows up only when a call fails.
- Hand-written encoders: no drift check, duplicates the IDL.
- `anchor codama` built-in: renders JS only and does not let us merge the missing account types or set Rust dependency versions.
- Marking the PDAs `Account<T>` to get them into the IDL: requires `init`, which rejects prefunded addresses and breaks REQ-02 and REQ-07.
- TypeScript for the CLI: adds a build step to a 200-line tool; the typed surface it needs comes from the generated client.

## Consequences

- One source of truth (program structs) for every client language; a program change that is not regenerated fails `gen:check`.
- `apps/*` import the client's compiled `dist`, so `mise run build:clients` runs before `test:ts`.
- Upgrading Codama or kit is a single pinned bump plus `mise run gen`, reviewed as a generated diff.
- The `idl_accounts` test is a small piece of glue to remove once Anchor emits account types for `UncheckedAccount` PDAs.

## References

- `tools/scripts/gen.mjs`, `programs/tsix_agent_payments/tests/idl_accounts.rs`
- `apps/capstone-cli/src/payment.mjs`
- ADR 0009 (Anchor, Agave and testing)
