package migrations

import (
	"context"
	"slices"
	"testing"

	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
	"github.com/jackc/pgx/v5/pgxpool"
)

// verifyWebhookRollback steps migration 10 down and up again. Rolling back
// strips the webhook scopes from API keys and deletes keys left with none.
func verifyWebhookRollback(t *testing.T, ctx context.Context, pool *pgxpool.Pool) {
	t.Helper()
	keys := merchants.NewKeys(pool)
	webhookOnly, err := keys.Issue(ctx, "merchant-b", "test", []string{merchants.WebhooksRead, merchants.WebhooksWrite})
	if err != nil {
		t.Fatal(err)
	}
	mixed, err := keys.Issue(ctx, "merchant-b", "test", []string{merchants.IntentsRead, merchants.WebhooksWrite})
	if err != nil {
		t.Fatal(err)
	}
	if _, err := keys.Issue(ctx, "merchant-b", "test", []string{"webhooks:admin"}); err == nil {
		t.Fatal("issued an unknown webhook scope")
	}
	if _, err := pool.Exec(ctx, `INSERT INTO payments_merchants.api_keys (key_id, merchant_id, key_digest, key_mode, scopes)
		VALUES (repeat('e', 32), 'merchant-b', decode(repeat('ee', 32), 'hex'), 'test', ARRAY['webhooks:admin'])`); err == nil {
		t.Fatal("the schema accepted an unknown scope")
	}

	runner, err := open(ctx, pool)
	if err != nil {
		t.Fatal(err)
	}
	err = runner.Steps(-1)
	sourceErr, databaseErr := runner.Close()
	if err != nil || sourceErr != nil || databaseErr != nil {
		t.Fatalf("roll back migration 10: %v, %v, %v", err, sourceErr, databaseErr)
	}
	var remaining int
	if err := pool.QueryRow(ctx, "SELECT count(*) FROM payments_merchants.api_keys WHERE key_id = $1", webhookOnly.ID).Scan(&remaining); err != nil || remaining != 0 {
		t.Fatalf("rollback kept a key with only webhook scopes: %d, %v", remaining, err)
	}
	var scopes []string
	if err := pool.QueryRow(ctx, "SELECT scopes FROM payments_merchants.api_keys WHERE key_id = $1", mixed.ID).Scan(&scopes); err != nil ||
		!slices.Equal(scopes, []string{merchants.IntentsRead}) {
		t.Fatalf("rollback left scopes %v: %v", scopes, err)
	}
	var exists bool
	if err := pool.QueryRow(ctx, `SELECT to_regclass('payments_webhooks.endpoints') IS NOT NULL OR EXISTS (
		SELECT 1 FROM information_schema.columns WHERE table_schema = 'payments_outbox' AND table_name = 'events' AND column_name = 'merchant_id')`).Scan(&exists); err != nil || exists {
		t.Fatalf("rollback left webhook tables or outbox tenant columns: %v", err)
	}
	if err := pool.QueryRow(ctx, "SELECT to_regclass('payments_webhooks.chain_event_inbox') IS NOT NULL").Scan(&exists); err != nil || !exists {
		t.Fatalf("rollback removed the chain event inbox: %v", err)
	}
	if err := Up(ctx, pool); err != nil {
		t.Fatal(err)
	}
	version, dirty, err := Version(ctx, pool)
	if err != nil || dirty || version != WorkerVersion {
		t.Fatalf("schema version %d (dirty %t) after reapply, want %d: %v", version, dirty, WorkerVersion, err)
	}
}
