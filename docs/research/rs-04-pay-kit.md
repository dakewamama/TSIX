# RS-04 Pay Kit and Pay CLI selection gate

- Issue [#36](https://github.com/dakewamama/TSIX/issues/36)
- Decision [ADR 0018](../adr/0018-agent-payment-protocols.md)
- Recorded 2026-12-03

## Provenance

| Component | Version | Pinned source | License |
|---|---|---|---|
| Pay CLI | Rust CLI `0.30.0` | [2e830ecc8661e7cbf779057e8d75396c08447acd](https://github.com/solana-foundation/pay/tree/2e830ecc8661e7cbf779057e8d75396c08447acd) | MIT |
| Pay Kit used by CLI | `solana-pay-kit` Rust crate `0.10.0` | [4878dbb6d94d0f6a5ea8117920823d75f97e3454](https://github.com/solana-foundation/pay-kit/tree/4878dbb6d94d0f6a5ea8117920823d75f97e3454) | MIT |
| Pay Kit client candidate | npm `@solana/pay-kit` `0.15.1` | [a378fde761e59b1756c8371adf448acf8dd7cefd](https://github.com/solana-foundation/pay-kit/tree/a378fde761e59b1756c8371adf448acf8dd7cefd) | MIT |

The CLI pins its Rust SDK separately from the npm release. The sandbox result covers the CLI and its Rust SDK. The npm SDK was reviewed as a reuse candidate.

## Reproduce the exact checkout

Use Linux or WSL with Node 22 and the [Pay CLI 0.30.0 Linux x86-64 release archive](https://github.com/solana-foundation/pay/releases/tag/pay-v0.30.0). The SHA-256 of `pay-x86_64-unknown-linux-gnu.tar.gz` is `1de617b7603337a617f67b428c0fc2ebe4986d44b5050dc79627551a7cceb1c9`.

```sh
node docs/research/rs-04-sandbox.mjs /absolute/path/to/pay
```

The [gateway fixture](rs-04-exact.yaml) uses loopback port `14204`. The test uses a temporary Pay profile and pins the RPC to the hosted Surfpool sandbox, `https://402.surfnet.dev:8899`. Pay calls that network `localnet`. The gateway uses the Solana devnet CAIP-2 identifier in x402 challenge metadata, so the MCP policy allowlists that identifier while the runner forces the sandbox RPC.

The test checks the unpaid x402 v2 `402`, rejects a cap of 500 with no signed retry, then accepts a cap of 1,000 with one signed retry and a `200`. It reads the receipt signature from `PAYMENT-RESPONSE` and verifies the recipient balance change and the `transferChecked` instruction on the sandbox RPC.

## Observed sandbox result

The denied call returned `MCP permission denied: payment amount 1000 exceeds cap 500`. The proxy observed one unsigned request and no retry. The permitted call returned `200` and produced the following confirmed transaction.

| Field | Value |
|---|---|
| Signature | `34GqV3dLv33th2wMNo5DaXcf1B7KxinWGQoxfeZjiXdEu8zWjyEphJdFhmd8VYAcHXXTt1c6bJXRUDSUchWe9BsX` |
| Slot | `461178603` |
| Transfer authority | `G7sGqLVCbg6fgAt4CU3CyRmYmJW8VawDd2jWv14bs49d` |
| Recipient wallet | `Gvnj7nDBFq1XPH8fEh2JQhrfbUVkhDcau5G7nE5R85na` |
| Destination token account | `6UytbgQfDKrgM1PnVczM51QQA992sX4a2Ux24jenmejR` |
| Token program | `TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA` |
| Sandbox USDC mint | `EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v` |
| Recipient balance change | `+1000` base units of the listed mint |

This gateway returned a bare transaction signature in `PAYMENT-RESPONSE`. X-01 should verify its own response against the x402 v2 wire format and treat this gateway output as a fixture for the pinned release. [x402 v2 on Solana](https://solana.com/developers/docs/payments/agentic-payments/x402)

## Coverage of payment modes

| Mode | Result for the pinned tools |
|---|---|
| x402 v2 exact | The CLI and gateway complete the sandbox HTTP exchange. The MCP policy checks the challenge before signing. This path uses a direct SPL transfer. |
| MPP charge | Source inspection shows the policy authorizes the amount and every payment recipient, including fee splits. This spike did not settle an MPP charge. |
| Metered payments | Source inspection shows authorization paths for x402 `upto` and batch settlement, including checks for escrow openings and top-ups. |
| Stateful MPP sessions | The pinned CLI authorizes operator-signed openings by checking the deposit, mint, origin and payout recipients. The per-payment cap does not establish TSIX-wide exposure across direct payments and sessions. Leave that invariant to RS-10. |
| MPP subscriptions | The MCP dispatcher refuses subscriptions when payment permissions are enabled. Recurring delegation remains under RS-02. |
| AP2 | No AP2 mandate or settlement path was exercised. Defer AP2 pending a separately verified mandate, authorization and reconciliation flow. |

The pinned MCP [permission implementation](https://github.com/solana-foundation/pay/blob/2e830ecc8661e7cbf779057e8d75396c08447acd/rust/crates/mcp/src/permissions.rs), [payment dispatcher](https://github.com/solana-foundation/pay/blob/2e830ecc8661e7cbf779057e8d75396c08447acd/rust/crates/mcp/src/tools/curl.rs) and [SDK pin](https://github.com/solana-foundation/pay/blob/2e830ecc8661e7cbf779057e8d75396c08447acd/rust/Cargo.toml) support the source findings. The Pay Kit [x402 exact verifier](https://github.com/solana-foundation/pay-kit/blob/a378fde761e59b1756c8371adf448acf8dd7cefd/typescript/packages/pay-kit/src/adapters/x402-exact-verify.ts) validates a direct transfer. This spike did not submit a TSIX program-mediated payment to an external facilitator.
