-- Dropping the inbox discards stored deliveries. Replay them from the indexer if required.
DROP TABLE agent_control.chain_event_inbox;
