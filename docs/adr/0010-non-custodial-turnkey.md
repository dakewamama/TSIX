# 0010. Non-custodial signing with Turnkey MPC and a local keypair in dev

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Alex
- Roadmap issue: AC-06

## Context

Holding customer keys would make TSIX a custodian, with money-transmitter licensing exposure and catastrophic key-loss risk. Agents still need to sign without a human present for every action.

## Decision

- TSIX never holds raw private keys. Funds sit in customer wallets or program-owned accounts.
- Agent and service signing goes through Turnkey: one sub-organization per customer organization, one non-root user per agent, and Turnkey policies that allow only the expected program IDs and destinations. Root quorum is never used for signing.
- A `Signer` interface in Go and Rust has two implementations: Turnkey and a local keypair for dev and tests.
- In the capstone, owner and agent are plain test wallets (spec: real signers, no production custody).

## Alternatives considered

- Custodial keys in HSM or KMS: best UX, but regulatory and security burden.
- Fully bring-your-own keys: simplest legally, but agents cannot operate unattended.
- Privy or other embedded wallets: viable; Turnkey chosen for its Solana policy engine that inspects program keys and transfers.

## Consequences

- Turnkey policies are a second enforcement layer on top of on-chain rules.
- Vendor dependency for production signing; the interface keeps it replaceable.

## References

- docs/architecture/system-design.md sections 1 and 6
