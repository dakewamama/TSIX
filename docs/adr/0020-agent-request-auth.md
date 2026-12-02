# 0020. Agent request authentication with Ed25519 signatures and nonces

- Status: Accepted
- Date: 2026-12-02
- Deciders: Dake, Alex, Jeremy
- Owner: Alex
- Roadmap issue: AC-02

## Context

Agents call agent-control unattended. Bearer tokens alone can be replayed or leaked from logs. The spec separates agent identity from the funding party and says registration alone grants no transfer permission.

## Decision

- Each agent has an Ed25519 request key registered with its organization.
- Every request carries a signature over method, path, body hash, timestamp and nonce.
- Requests older than 5 minutes or with a reused nonce are rejected with 401.
- Request keys are distinct from on-chain signing authority; the signing key lives in Turnkey (ADR 0010).

## Alternatives considered

- API keys only: no replay protection or binding to the request body.
- mTLS: heavy for agent runtimes and serverless hosts.

## Consequences

- SDKs ship signing helpers so agent developers never build signatures by hand.
- A nonce store is needed (Postgres table with expiry).

## References

- docs/architecture/system-design.md section 6
