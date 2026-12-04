package migrations

import (
	"bytes"
	"context"
	"crypto/sha256"
	"errors"
	"os"
	"testing"
	"time"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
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
	verifyMerchantKeys(t, ctx, pool)

	runner, err := open(ctx, pool)
	if err != nil {
		t.Fatal(err)
	}
	err = runner.Down()
	sourceErr, databaseErr := runner.Close()
	if err != nil || sourceErr != nil || databaseErr != nil {
		t.Fatalf("rollback: %v, %v, %v", err, sourceErr, databaseErr)
	}
	if err := pool.QueryRow(ctx, "SELECT to_regclass('payments_webhooks.chain_event_inbox') IS NOT NULL").Scan(&exists); err != nil || exists {
		t.Fatalf("rollback left inbox table: %v", err)
	}
	if err := pool.QueryRow(ctx, "SELECT to_regclass('payments_merchants.api_keys') IS NOT NULL").Scan(&exists); err != nil || exists {
		t.Fatalf("rollback left merchant keys table: %v", err)
	}
	if err := Up(ctx, pool); err != nil {
		t.Fatal(err)
	}
	if err := pool.QueryRow(ctx, "SELECT to_regclass('payments_webhooks.chain_event_inbox') IS NOT NULL").Scan(&exists); err != nil || !exists {
		t.Fatalf("reapply did not recreate inbox table: %v", err)
	}
}

func verifyMerchantKeys(t *testing.T, ctx context.Context, pool *pgxpool.Pool) {
	t.Helper()
	keys := merchants.NewKeys(pool)
	for _, merchant := range []string{"merchant-a", "merchant-b"} {
		if err := keys.CreateMerchant(ctx, merchant); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := keys.Issue(ctx, "missing", "test", []string{merchants.IntentsRead}); err == nil {
		t.Fatal("issued a key for an unknown merchant")
	}
	if _, err := keys.Issue(ctx, "merchant-a", "test", []string{"*"}); err == nil {
		t.Fatal("issued a wildcard key")
	}
	key, err := keys.Issue(ctx, "merchant-a", "test", []string{merchants.IntentsRead})
	if err != nil {
		t.Fatal(err)
	}
	digest := sha256.Sum256([]byte(key.Secret))
	var stored []byte
	if err := pool.QueryRow(ctx, "SELECT key_digest FROM payments_merchants.api_keys WHERE key_id = $1", key.ID).Scan(&stored); err != nil || !bytes.Equal(digest[:], stored) {
		t.Fatalf("credential digest mismatch: %v", err)
	}
	if principal, err := keys.Authorize(ctx, "test", key.Secret, merchants.IntentsRead); err != nil || principal.MerchantID != "merchant-a" || principal.KeyID != key.ID {
		t.Fatalf("wrong authenticated merchant: %v", err)
	}
	if _, err := keys.Authorize(ctx, "test", key.Secret, merchants.IntentsWrite); !errors.Is(err, merchants.ErrForbidden) {
		t.Fatalf("restricted key granted write: %v", err)
	}
	if _, err := keys.Authorize(ctx, "live", key.Secret, merchants.IntentsRead); !errors.Is(err, merchants.ErrUnauthorized) {
		t.Fatalf("test credential accepted in live mode: %v", err)
	}
	if err := keys.Revoke(ctx, "merchant-b", key.ID); err == nil {
		t.Fatal("another merchant revoked the credential")
	}
	for range 2 {
		if err := keys.Revoke(ctx, "merchant-a", key.ID); err != nil {
			t.Fatal(err)
		}
	}
	if _, err := keys.Authorize(ctx, "test", key.Secret, merchants.IntentsRead); !errors.Is(err, merchants.ErrUnauthorized) {
		t.Fatalf("revoked credential accepted: %v", err)
	}
}
