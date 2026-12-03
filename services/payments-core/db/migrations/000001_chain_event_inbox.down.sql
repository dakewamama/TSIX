-- Dropping the inbox discards stored deliveries. Replay them from the indexer if required.
DROP TABLE payments_webhooks.chain_event_inbox;
