# 0035. Turnkey Rust client for Agent Control

- Status: Proposed
- Date: 2026-12-03
- Issue: #76 (AC-06)
- Deciders: Alex
- Supersedes: none

## Context

[ADR 0010](0010-non-custodial-turnkey.md) selects Turnkey for non-custodial signing. The signer needs to submit a complete Solana transaction so Turnkey can evaluate its instructions against tenant policy.

## Decision

Pin the official `turnkey_client` Rust SDK at 0.15.0 in Agent Control, which builds with the workspace's Rust 1.89 toolchain. Use its typed transaction activity and API stamp implementation. Bind each signer instance to the provisioned Turnkey sub-organization, wallet address and credential for a non-root user.

## Alternatives considered

| Option | Reason |
| --- | --- |
| Implement the HTTP client and API stamps locally | Adds cryptographic and protocol maintenance to Agent Control. |
| Submit a raw signing payload | Turnkey needs the serialized Solana transaction to evaluate instruction policy. |

## Consequences

Wallet key material stays in Turnkey. Devnet verification requires a dedicated sub-organization with a restricted user and approved policy. The execution flow in #77 applies inspection before requesting any signature.

The SDK depends on `chrono`. [RUSTSEC-2026-0543](https://rustsec.org/advisories/RUSTSEC-2026-0543.html) reports that the crate is unmaintained. The SDK's 0.20.0 release still declares this dependency.
