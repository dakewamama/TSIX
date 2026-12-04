package migrations

import (
	"bytes"
	"context"
	"os"
	"testing"
	"time"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/jackc/pgx/v5/pgxpool"
)

func TestInboxMigrationPreservesExistingDeliveriesAndReapplies(t *testing.T) {
	dsn := os.Getenv("PAYMENTS_MIGRATION_TEST_DATABASE_URL")
	if dsn == "" {
		t.Skip("requires a dedicated payments_migration_test PostgreSQL database")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 15*time.Second)
	defer cancel()
	cfg, err := pgxpool.ParseConfig(dsn)
	if err != nil || cfg.ConnConfig.Database != "payments_migration_test" {
		t.Fatal("expected a dedicated payments_migration_test database")
	}
	pool, err := pgxpool.NewWithConfig(ctx, cfg)
	if err != nil {
		t.Fatal(err)
	}
	defer pool.Close()

	var exists bool
	if err := pool.QueryRow(ctx, "SELECT to_regclass('public.payments_schema_migrations') IS NOT NULL").Scan(&exists); err != nil {
		t.Fatal(err)
	}
	if exists {
		t.Fatal("migration integration test needs a fresh database")
	}
	original, err := files.ReadFile("000001_chain_event_inbox.up.sql")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := pool.Exec(ctx, string(original)); err != nil {
		t.Fatal(err)
	}
	body := []byte("legacy delivery")
	if _, err := pool.Exec(ctx, "INSERT INTO payments_webhooks.chain_event_inbox(delivery_id, body) VALUES ('fixture', $1)", body); err != nil {
		t.Fatal(err)
	}
	for range 2 {
		if err := Up(ctx, pool); err != nil {
			t.Fatal(err)
		}
	}
	var stored []byte
	if err := pool.QueryRow(ctx, "SELECT body FROM payments_webhooks.chain_event_inbox WHERE delivery_id = 'fixture'").Scan(&stored); err != nil || !bytes.Equal(body, stored) {
		t.Fatalf("legacy inbox entry changed: %v", err)
	}
	queries := paymentsdb.New(pool)
	if rows, err := queries.InsertChainDelivery(ctx, paymentsdb.InsertChainDeliveryParams{DeliveryID: "fixture", Body: []byte("conflict")}); err != nil || rows != 0 {
		t.Fatalf("duplicate changed inbox: %d rows, %v", rows, err)
	}
	if matches, err := queries.ChainDeliveryMatches(ctx, paymentsdb.ChainDeliveryMatchesParams{DeliveryID: "fixture", Body: body}); err != nil || !matches {
		t.Fatalf("original delivery did not match: %v", err)
	}

	runner, err := open(ctx, pool)
	if err != nil {
		t.Fatal(err)
	}
	err = runner.Steps(-1)
	sourceErr, databaseErr := runner.Close()
	if err != nil || sourceErr != nil || databaseErr != nil {
		t.Fatalf("rollback: %v, %v, %v", err, sourceErr, databaseErr)
	}
	if err := pool.QueryRow(ctx, "SELECT to_regclass('payments_webhooks.chain_event_inbox') IS NOT NULL").Scan(&exists); err != nil || exists {
		t.Fatalf("rollback left inbox table: %v", err)
	}
	if err := Up(ctx, pool); err != nil {
		t.Fatal(err)
	}
	if err := pool.QueryRow(ctx, "SELECT to_regclass('payments_webhooks.chain_event_inbox') IS NOT NULL").Scan(&exists); err != nil || !exists {
		t.Fatalf("reapply did not recreate inbox table: %v", err)
	}
}
