# Direct payment settlement

The upgrade authority initializes a singleton config with one classic SPL mint, a treasury token account, and a fee in basis points. A merchant registers its settlement token account and signs each intent it creates. The intent stores the exact token accounts, fee, expiry, and reference.

`pay_intent` requires the payer's signature and debits a token account owned by that payer. It transfers the merchant credit and treasury fee before it changes the intent to `Paid`. The fee rounds down in token base units. The merchant can cancel an open intent. Both terminal states keep their PDA, so the merchant and intent ID always identify the same record.

Run `mise run test:settlement` to build the local program and test it in LiteSVM. The program ID is a local fixture ID. An operator deploys to devnet with their own wallet through `mise run deploy:settlement` ([runbook](../../docs/runbooks/settlement-devnet.md)). The [rail decision](../../docs/adr/0040-direct-payment-intent-rail.md) covers the integration with Payments Core.

After building the program and installing the workspace dependencies, run `node tools/scripts/e2e-settlement-localnet.mjs` on Linux or WSL. The script starts a disposable Agave validator and checks balances after two independently signed attempts to pay the same intent.
