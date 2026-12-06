# Payments Core

## Provision and revoke merchant keys

Run these commands with `PAYMENTS_CORE_DATABASE_URL` set to the Payments Core database.

```text
payments-core migrate up
payments-core merchant create merchant-a
payments-core key issue merchant-a test intents:read intents:write
payments-core key revoke merchant-a <key-id>
```

Issuance returns JSON with the public `key_id` and the raw `api_key`. Store the API key securely and send it as `Authorization: Bearer <api-key>`. Repeating merchant creation or revocation is safe. Use a single scope when issuing a restricted key.

An instance accepts the mode specified by `PAYMENTS_CORE_KEY_MODE`, which defaults to `test`. Missing, malformed, revoked or wrong-mode credentials return 401. A valid key missing the operation's scope returns 403. PostgreSQL errors return 503.
