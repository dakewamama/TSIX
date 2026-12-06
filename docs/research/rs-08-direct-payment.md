# RS-08 direct payment baseline

- Issue [#40](https://github.com/dakewamama/TSIX/issues/40)
- Downstream decision [#64](https://github.com/dakewamama/TSIX/issues/64)
- Network: disposable local validator with test tokens
- Tooling: Node 22.14.0, Agave 3.1.14 and the workspace pin of `@solana/kit` 8.6.0

Run `node tools/scripts/e2e-localnet.mjs --direct-baseline` on Linux or WSL from the repository root with the workspace dependencies and Agave tools installed. The runner starts a local validator, creates the fixture accounts and prints the request and settled records. Each run uses new fixture addresses and signatures.

## Recorded run

The request represented 25 test tokens, or 25,000,000 base units with six decimals, using the merchant wallet as the recipient. The runner derived the payer's source and the merchant's destination associated token accounts, following the [official SPL example](https://solana.com/developers/docs/tools/commerce-kit/quickstart/solana-pay#example-usdc-payment). It submitted one `TransferChecked` with the request reference as a read-only, non-signer account, then submitted a fresh transaction with the same transfer terms and reference. This matches the account placement in the [Solana Pay transfer request specification](https://docs.solanapay.com/spec).

| Term | Observed value |
|---|---|
| Reference | `7SxALmSLBAGpbwxijs6zLKu8ggRELxCnfCUQPR2oxJMW` |
| Mint | `7vCfh4uS6pr8G5GmoMJ7XXFAhk2KdebGtuJ17pEPSpJ3` |
| Merchant wallet | `2upCTVwwxeXKV33mUqj7ey3MrKnf1WwxaHkBBv5TtmjA` |
| Merchant destination | `4pWLPY3nBGSFrX9KmN9jHawgVCyajKb8Ljtpu9ZXLGdR` |
| Source account | `6RhfWGrHDV6KWU1xXSR8NuM4H3qAeVYUhzNsFCn4uzbh` |

| Transfer | Slot | Outcome | Source delta | Destination delta | Signature |
|---|---|---|---:|---:|---|
| First | 4 | Finalized | -25,000,000 | +25,000,000 | `5iCf4MNcaBcg9MzV1aNPkFwcDsA7Qk2Q8GDnzumc37u1LBBbZQKL18UrrxXaoCs99VYwZ2YiLfbiYJqprt6QBWCN` |
| Same reference, fresh transaction | 36 | Finalized | -25,000,000 | +25,000,000 | `2u2wkMD4sbBP6swb6JrvgUKRkQxsaFDUCGySbDc99wbvP7zafu1A3e5Ckgq6Kj8Mmg9XrDd7KYuH3tGkeRWVPGmW` |

For each finalized transaction, the runner checked the SPL Token program, transfer instruction bytes, account order, mint, source owner, destination owner and exact debit and credit. A finalized lookup by reference returned both signatures. The local ledger was removed after the run.

## Comparison and implication

The [Pay Kit and Pay CLI spike](rs-04-pay-kit.md) also verified a direct SPL transfer using `TransferChecked` and an exact recipient credit. Its x402 gateway returned the signature in the HTTP payment response. This experiment used the Solana Pay reference to recover signatures through RPC. It exercised the transaction on a local validator without a wallet UI or facilitator.

The same reference can identify two successful transfers. Deduplicating application records by reference can reconcile one intent once, but both transfers still move funds. The #64 design needs an on-chain uniqueness check if a second transfer for the same intent must be refused. The [capstone program demo](../capstone/demo-localnet.md) provides the comparison case. Its second attempt with the same payment ID was refused with `PaymentAlreadyCompleted` and no further token movement.
