-- Rolling back removes webhook endpoints, their encrypted signing secrets and the
-- delivery history. API keys lose the webhook scopes; a key left with no scope is deleted.
DROP TABLE payments_webhooks.deliveries;
DROP TABLE payments_webhooks.endpoints;

DELETE FROM payments_merchants.api_keys
WHERE NOT scopes && ARRAY['intents:read', 'intents:write']::text[];
UPDATE payments_merchants.api_keys
SET scopes = ARRAY(SELECT scope FROM unnest(scopes) AS scope WHERE scope IN ('intents:read', 'intents:write'))
WHERE NOT scopes <@ ARRAY['intents:read', 'intents:write']::text[];
ALTER TABLE payments_merchants.api_keys
    DROP CONSTRAINT api_keys_scopes_check,
    ADD CONSTRAINT api_keys_scopes_check CHECK (
        cardinality(scopes) > 0 AND scopes <@ ARRAY['intents:read', 'intents:write']::text[]
    );

ALTER TABLE payments_outbox.events
    DROP CONSTRAINT events_tenant,
    DROP COLUMN merchant_id,
    DROP COLUMN key_mode;
