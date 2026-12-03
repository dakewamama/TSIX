package migrations

import _ "embed"

//go:embed 000001_chain_event_inbox.up.sql
var ChainEventInbox string
