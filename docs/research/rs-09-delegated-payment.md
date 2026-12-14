# RS-09 delegated payment evidence

The Swig candidate gives an agent a separate signer with a per-mint spending allowance. The root signer paid transaction fees in this experiment. Swig authorized the token transfer from its wallet under the agent's role. The enforcement decision is tracked in [RS-01](https://github.com/dakewamama/TSIX/pull/153).

## Devnet observations

An independent read of the published devnet transactions used `getTransaction` with `finalized` commitment. Both returned without execution errors and invoked the same Swig program and wallet account. The transfer included a distinct agent signer. The revoke transaction carried only the root signature.

| Observation | Evidence |
|---|---|
| Authorized spend | Slot `530349067`. The classic SPL Token inner instruction transferred `40000000` base units of mint `4Nn6vG4AnEYX58afuGxJ5MDvfqUikArj9twUb4TfeaGy`. The source moved from `1000000000` to `960000000`, and the merchant moved from `0` to `40000000`. [Finalized transfer](https://explorer.solana.com/tx/3kaoqxvDFH1CiDS8AwgJRrhvkLrt574i6LJ4xwCWR1qz9wzboR8hD1trbra9xmXsNGvnmdb3N8dRxQWaZGSVAHdR?cluster=devnet) |
| Over-limit spend | RS-01 recorded `0xbc3` in preflight when role 1 attempted `70000000` base units with `60000000` remaining. [RS-01 observations](rs-01-swig.md#observed-test-evidence) |
| Revocation | Slot `530349164`. The published root-signed Swig transaction succeeded. RS-01 recorded `0xc` in preflight for a subsequent transaction signed under role 1. [Finalized revocation](https://explorer.solana.com/tx/4xePGmqmGUbtRgFgH5swWQxHQnkQmKv3iihQd52JpqNbLSsEoWaV9E6aMCWnFWRAW43CMHW6S3p3jvoNWu7jCUWD?cluster=devnet) |

The earlier harness could report a refusal after a successful transaction or an unrelated error. The updated harness requires signed simulation, the expected error at the Swig instruction index, and Swig as the first failed program in the logs. Refusal attempts do not broadcast. [Regression tests](../../tools/scripts/test/swig-refusal.test.mjs)

## Isolated replay

On 2026-12-07, the updated harness passed against Surfpool `1.6.1` on loopback with a read-only devnet datasource. The harness generated an ephemeral payer. The validator ran with automatic deployments disabled. The four RS-01 package pins ran from a temporary directory with TSIX's existing `ws` `8.23.1` peer.

| Check | Result |
|---|---|
| Role 1 authorized spend | The merchant received `40000000` base units. |
| Role 1 over-limit spend | Swig refused the `70000000`-unit attempt with `3011`. The merchant balance stayed at `40000000`. |
| Program and destination limits | Swig refused each with `3006`. |
| Recurring limit | Swig returned `InsufficientFunds` while the wallet held enough tokens. The next window accepted the spend. |
| Session expiry | Swig refused the expired session with `3014`. |
| Role 1 after revocation | The root revocation succeeded. Swig refused the next signed attempt under role 1 with `12`. |

The six refusal cases passed signed simulation. The accepted payment and revocation ran on the isolated validator. A later refusal applies after revocation is processed. A revocation cannot cancel an earlier transfer that already landed.
