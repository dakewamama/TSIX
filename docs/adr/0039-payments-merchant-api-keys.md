# 0039. Merchant API keys for Payments Core

- Status: Proposed
- Date: 2026-12-04
- Issue: #48 (PC-04)
- Deciders: Alex
- Supersedes: none

## Decision

Issue merchant API keys through the Payments Core operator CLI. Each key has a 256-bit random secret, a test or live prefix, and explicit scopes. PostgreSQL stores the key's SHA-256 digest, its merchant, scopes, and revocation time. The CLI exposes the raw key at issuance.

Payments Core defaults to test mode. A service instance accepts keys for its configured mode. Intent creation requires `intents:write`, and intent reads require `intents:read`. Authentication runs before request binding. Authorized handlers receive the merchant ID and key ID from request context.

## Consequences

Use the merchant identity from the authenticated context for later intent and idempotency storage. Authenticated calls still return 501 until the lifecycle is implemented. Revocation takes effect on subsequent requests. Operators can provision a replacement key before revoking its predecessor.
