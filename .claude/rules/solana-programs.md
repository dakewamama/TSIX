---
paths:
  - "programs/**"
  - "crates/**"
  - "Anchor.toml"
---

# Solana programs

- Read `programs/tsix_agent_payments/AGENTS.md` first. The capstone spec (REQ-01 to REQ-18) wins over the platform design.
- Anchor 1.2.2 on Agave 3.1.14. Do not use APIs removed in Anchor 1.0 (program `AccountInfo` in `CpiContext::new`) or 2.0 release candidates.
- Every account constraint is explicit: `seeds`, `bump`, `has_one`, `address`, `token::mint`, `token::authority`, `token::token_program`. Never trust an unchecked account; document any `UncheckedAccount` with a `/// CHECK:` reason.
- Token transfers use `token_interface::transfer_checked`. Keep classic SPL and Token-2022 working.
- No `unwrap`, `expect` or `panic!` in program code. Use `require!` with named errors.
- Checked math everywhere; `overflow-checks = true` stays in the workspace release profile.
- Each new instruction ships LiteSVM tests for its success path and every refusal, named after the requirement (`req_XX_*`).
- After any IDL change run `mise run gen` and commit the regenerated `clients/`.
- Never deploy to mainnet. Devnet deploys go through the `ask` permission and the CP-10 script.
- A new program needs an ADR and the build-versus-buy check (M2 spikes).
