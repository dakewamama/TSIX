# Agent Control identity

Set `AGENT_CONTROL_REGISTRY_TOKEN` to an operator bearer token to enable provisioning. Send the token as `Authorization: Bearer <token>` when calling either registry endpoint. An unconfigured registry returns HTTP 503.

- `PUT /v1/organizations/{organization_id}` registers an organization and takes an empty body.
- `PUT /v1/organizations/{organization_id}/agents/{agent_id}` registers a wallet and request key. Send the fields `wallet` and `request_key` as Base58-encoded 32-byte public keys. Use distinct keys.

Organization and agent IDs use 1 to 64 lowercase ASCII letters, digits, underscores, or hyphens, starting with a letter or digit. Both PUT operations return HTTP 204 for identical requests. Reusing an agent ID with different registration terms returns HTTP 409. An agent ID is scoped to its organization.

To fetch an agent identity, sign `GET /v1/organizations/{organization_id}/agents/{agent_id}` with the registered Ed25519 request key. Supply these headers.

| Header | Value |
|---|---|
| `X-TSIX-Timestamp` | Unix seconds in decimal, within 300 seconds of the database clock |
| `X-TSIX-Nonce` | A fresh value of 16 to 64 ASCII letters, digits, underscores or hyphens |
| `X-TSIX-Signature` | Base58-encoded Ed25519 signature |

Sign these UTF-8 fields in order, joined by a single LF character, with no trailing LF.

1. `tsix-agent-request-v1`
2. HTTP method in uppercase
3. Exact request path and query as sent on the wire
4. Lowercase hexadecimal SHA-256 digest of the exact request body, including the empty body
5. Timestamp header value
6. Nonce header value

Invalid signatures, stale timestamps and reused nonces return HTTP 401. The identity response includes `registration_grants_transfer: false`. See [ADR 0020](../../docs/adr/0020-agent-request-auth.md) for the authorization boundary and [ADR 0031](../../docs/adr/0031-agent-identity-api.md) for the API decisions.

## Verify an audit chain

With `AGENT_CONTROL_DATABASE_URL` set to the Agent Control database, run `mise run audit:verify -- <organization_id>`. The command exits nonzero on a broken sequence, changed record or head mismatch.

The audit chain records new registrations and successful signed requests. Policy, approval, settlement and allowance handlers can append their version, reason or evidence reference using the same transaction as the recorded change. Store allowance amounts as integer base-unit strings with their asset and network. Keep request signatures, credentials and raw request bodies out of the log. See [ADR 0032](../../docs/adr/0032-agent-control-audit-chain.md).

## Verify a Turnkey policy on devnet

Use a dedicated Turnkey sub-organization and wallet. Provision a non-root test user with permission to sign Solana transactions for the wallet and the allowlisted devnet program. Keep the Memo program outside the allowlist. Store the test user's P-256 API credential in a temporary secret file outside the checkout.

Set `TURNKEY_TEST_SUBORG`, `TURNKEY_TEST_USER`, `TURNKEY_TEST_WALLET` and `TURNKEY_TEST_PROGRAM` to the corresponding test identifiers. Supply a recent blockhash from the Solana devnet RPC in `TURNKEY_TEST_DEVNET_BLOCKHASH` and the temporary credential path in `TURNKEY_TEST_API_KEY_FILE`. Run `mise exec -- cargo run -p agent-control --locked --example turnkey_policy_smoke`. The example requests signatures for two serialized devnet transactions that differ only in program address. It verifies the allowlisted signature and requires an explicit refusal for the foreign program. The example never broadcasts either transaction.
