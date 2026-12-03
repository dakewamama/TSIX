# 0031. Agent identity registration and request format

- Status: Proposed
- Date: 2026-12-03
- Issue: #72 (AC-02)
- Deciders: Dake, Alex, Jeremy
- Supersedes: none

## Context

ADR 0020 specifies Ed25519 request authentication. The API needs a canonical signature format and a way to register request keys before agents can sign. Registrations must keep wallet identity separate from authority over funds.

## Decision

Expose idempotent registry PUT operations behind an operator bearer credential. Store organization-scoped agent IDs, wallets and request keys independently from any payment authority. Identical retries succeed. Reusing an agent ID with different terms returns a conflict.

Sign the method, exact path and query, body hash, Unix timestamp and nonce as UTF-8 lines with the `tsix-agent-request-v1` domain separator. Use strict verification from `ed25519-dalek`, SHA-256 from `sha2`, Base58 from `bs58`, and `subtle` for the registry token comparison. All four crates already appear in the workspace lockfile.

Reserve a nonce once per organization and agent through a PostgreSQL unique key. PostgreSQL checks the allowed clock window and prunes expired nonces when the agent next authenticates.

## Alternatives considered

| Option | Tradeoff |
|---|---|
| Agent self-registration | Requires a separate protocol for proving organization membership and delegating registry access. |
| A process-local replay cache | Loses protection on service restart and allows repeats across replicas. |

## Consequences

- The operator credential provisions identity records. Registration alone grants no spending authority.
- SDK implementations can share the documented signing format.
- AC-03 defines on-chain permissions. Request authentication can protect future API operations without supplying those permissions.
