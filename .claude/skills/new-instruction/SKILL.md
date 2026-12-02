---
name: new-instruction
description: Add or change an Anchor instruction with its requirement tests and regenerated clients. Use for any change to program instructions, accounts or errors.
---

# New Anchor instruction

1. **Spec check.** For `tsix_agent_payments`, find the instruction card and REQ IDs in `docs/architecture/system-design.md` section 0.1. The capstone has exactly `register_agent` and `execute_payment`; anything else is platform work and needs an issue and the build-versus-buy check.
2. **Layout.** One file per instruction under `src/instructions/`, accounts struct next to its handler, state in `src/state.rs`, errors in `src/error.rs`, events in `src/events.rs`.
3. **Accounts.** Explicit `seeds`, `bump`, `has_one`, token `mint`, `authority` and `token_program` constraints. Document PDA seeds in a doc comment. `/// CHECK:` on any unchecked account.
4. **Handler.** Validate in the order the spec lists, return the named error for each refusal, use checked math, `transfer_checked` via `token_interface`, and emit an event on success.
5. **Tests.** In LiteSVM, reuse the shared fixture. One test per REQ ID named `req_XX_<behavior>`, asserting the error code and the balances. Add a success test.
6. **Build and regenerate.** `mise run build:program`, `mise run test:program`, then `mise run gen` to refresh `clients/` from the IDL.
7. **Fuzz.** If the change touches transfers or receipts, run `mise run fuzz` (REQ-18).
8. Update the traceability table in the PR description: REQ ID, test name, instruction.
