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
	"github.com/dakewamama/TSIX/services/payments-core/internal/idempotency"
	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
)

func TestInboxMigrationPreservesExistingDeliveriesAndReapplies(t *testing.T) {
	dsn := os.Getenv("PAYMENTS_MIGRATION_TEST_DATABASE_URL")
	if dsn == "" {
		t.Skip("requires a dedicated payments_migration_test PostgreSQL database")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 2*time.Minute)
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

	if err := PrepareRuntime(ctx, pool, false); err == nil {
		t.Fatal("external migration mode accepted an empty database")
	}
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
	verifyRuntimeCompatibility(t, ctx, pool)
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
	verifyPaymentRetries(t, ctx, pool)
	verifyLedger(t, ctx, pool)
	verifyLedgerProperties(t, ctx, pool)
	verifyRiverSchema(t, ctx, pool)
	verifyJobsCommitWithState(t, ctx, pool)
	verifyOutboxOrder(t, dsn)
	verifyStoredIntents(t, ctx, pool)
	verifyWebhookRollback(t, ctx, pool)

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
	if err := pool.QueryRow(ctx, "SELECT to_regclass('payments_idempotency.requests') IS NOT NULL").Scan(&exists); err != nil || exists {
		t.Fatalf("rollback left idempotency table: %v", err)
	}
	for _, table := range []string{"payments_outbox.events", "river_job", "river_migration"} {
		if err := pool.QueryRow(ctx, "SELECT to_regclass($1) IS NOT NULL", table).Scan(&exists); err != nil || exists {
			t.Fatalf("rollback left %s: %v", table, err)
		}
	}
	if err := pool.QueryRow(ctx, "SELECT to_regclass('payments_ledger.entries') IS NOT NULL").Scan(&exists); err != nil || exists {
		t.Fatalf("rollback left ledger entries table: %v", err)
	}
	if err := pool.QueryRow(ctx, "SELECT to_regclass('payments_intents.intents') IS NOT NULL").Scan(&exists); err != nil || exists {
		t.Fatalf("rollback left payment intents table: %v", err)
	}
	if err := PrepareRuntime(ctx, pool, true); err != nil {
		t.Fatal(err)
	}
	if err := pool.QueryRow(ctx, "SELECT to_regclass('payments_webhooks.chain_event_inbox') IS NOT NULL").Scan(&exists); err != nil || !exists {
		t.Fatalf("reapply did not recreate inbox table: %v", err)
	}
	if err := pool.QueryRow(ctx, "SELECT to_regclass('payments_idempotency.requests') IS NOT NULL").Scan(&exists); err != nil || !exists {
		t.Fatalf("reapply did not recreate idempotency table: %v", err)
	}
	if err := pool.QueryRow(ctx, "SELECT to_regclass('payments_ledger.entries') IS NOT NULL").Scan(&exists); err != nil || !exists {
		t.Fatalf("reapply did not recreate the ledger: %v", err)
	}
	verifyRiverSchema(t, ctx, pool)
	if err := pool.QueryRow(ctx, "SELECT to_regclass('payments_outbox.events') IS NOT NULL").Scan(&exists); err != nil || !exists {
		t.Fatalf("reapply did not recreate the outbox: %v", err)
	}
	if err := pool.QueryRow(ctx, "SELECT to_regclass('payments_intents.intents') IS NOT NULL").Scan(&exists); err != nil || !exists {
		t.Fatalf("reapply did not recreate payment intents: %v", err)
	}
}

func verifyRuntimeCompatibility(t *testing.T, ctx context.Context, pool *pgxpool.Pool) {
	t.Helper()
	var version int64
	if err := pool.QueryRow(ctx, "SELECT version FROM public.payments_schema_migrations").Scan(&version); err != nil {
		t.Fatal(err)
	}
	if err := PrepareRuntime(ctx, pool, false); err != nil {
		t.Fatalf("external migration mode rejected the current schema: %v", err)
	}
	const older = minimumRuntimeVersion - 1
	if _, err := pool.Exec(ctx, "UPDATE public.payments_schema_migrations SET version = $1", older); err != nil {
		t.Fatal(err)
	}
	if err := PrepareRuntime(ctx, pool, false); err == nil {
		t.Fatal("external migration mode accepted an older schema")
	}
	var checked int64
	if err := pool.QueryRow(ctx, "SELECT version FROM public.payments_schema_migrations").Scan(&checked); err != nil || checked != older {
		t.Fatalf("external migration mode changed the older schema version: %d, %v", checked, err)
	}
	const newer = 10000
	if _, err := pool.Exec(ctx, "UPDATE public.payments_schema_migrations SET version = $1", newer); err != nil {
		t.Fatal(err)
	}
	for _, allowMigrations := range []bool{true, false} {
		if err := PrepareRuntime(ctx, pool, allowMigrations); err != nil {
			t.Fatalf("startup rejected a clean additive newer schema: %v", err)
		}
	}
	var stillNewer int64
	if err := pool.QueryRow(ctx, "SELECT version FROM public.payments_schema_migrations").Scan(&stillNewer); err != nil || stillNewer != newer {
		t.Fatalf("startup changed the newer schema version: %d, %v", stillNewer, err)
	}
	if _, err := pool.Exec(ctx, "UPDATE public.payments_schema_migrations SET dirty = true"); err != nil {
		t.Fatal(err)
	}
	for _, allowMigrations := range []bool{true, false} {
		if err := PrepareRuntime(ctx, pool, allowMigrations); err == nil {
			t.Fatalf("startup accepted a dirty schema in migration mode %t", allowMigrations)
		}
	}
	if _, err := pool.Exec(ctx, "UPDATE public.payments_schema_migrations SET version = $1, dirty = false", version); err != nil {
		t.Fatal(err)
	}
}

func verifyPaymentRetries(t *testing.T, ctx context.Context, pool *pgxpool.Pool) {
	t.Helper()
	if _, err := pool.Exec(ctx, "CREATE TABLE fixture_payment_jobs (id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY)"); err != nil {
		t.Fatal(err)
	}
	store := idempotency.NewStore(pool)
	scope := idempotency.Scope{MerchantID: "merchant-a", KeyMode: "test", Operation: "create_payment_intent", IdempotencyKey: "retry"}
	body := []byte(`{"amount":"42"}`)
	conflicting := []byte(`{"amount":"43"}`)
	reply := idempotency.Response{Status: 201, Body: []byte(`{"id":"pi_fixture"}`)}
	job := func(tx pgx.Tx) (idempotency.Response, error) {
		_, err := tx.Exec(ctx, "INSERT INTO fixture_payment_jobs DEFAULT VALUES")
		return reply, err
	}
	writeStarted := make(chan struct{})
	allowCommit := make(chan struct{})
	first := make(chan error, 1)
	go func() {
		_, err := store.Run(ctx, scope, body, func(tx pgx.Tx) (idempotency.Response, error) {
			close(writeStarted)
			select {
			case <-allowCommit:
				return job(tx)
			case <-ctx.Done():
				return idempotency.Response{}, ctx.Err()
			}
		})
		first <- err
	}()
	select {
	case <-writeStarted:
	case err := <-first:
		t.Fatalf("first request did not execute: %v", err)
	case <-ctx.Done():
		t.Fatal(ctx.Err())
	}
	func() {
		defer close(allowCommit)
		assertError := func(body []byte, want error) {
			t.Helper()
			if _, err := store.Run(ctx, scope, body, job); !errors.Is(err, want) {
				t.Fatalf("retry error = %v, want %v", err, want)
			}
		}
		assertError(body, idempotency.ErrInProgress)
		assertError(conflicting, idempotency.ErrMismatch)
	}()
	if err := <-first; err != nil {
		t.Fatal(err)
	}
	if replay, err := store.Run(ctx, scope, body, job); err != nil || replay.Status != reply.Status || !bytes.Equal(replay.Body, reply.Body) {
		t.Fatalf("retry did not replay the original response: %v", err)
	}
	if _, err := store.Run(ctx, scope, conflicting, job); !errors.Is(err, idempotency.ErrMismatch) {
		t.Fatalf("completed request accepted a conflicting body: %v", err)
	}
	other := scope
	other.KeyMode = "live"
	if _, err := store.Run(ctx, other, conflicting, job); err != nil {
		t.Fatalf("live mode did not have a separate key namespace: %v", err)
	}
	other = scope
	other.MerchantID = "merchant-b"
	if _, err := store.Run(ctx, other, conflicting, job); err != nil {
		t.Fatalf("merchant did not have a separate key namespace: %v", err)
	}
	aborted := scope
	aborted.IdempotencyKey = "aborted"
	if response, err := store.Run(ctx, aborted, body, func(tx pgx.Tx) (idempotency.Response, error) {
		_, err := job(tx)
		return idempotency.Response{Status: 501}, err
	}); err != nil || response.Status != 501 {
		t.Fatalf("aborted response changed: %v", err)
	}
	if _, err := store.Run(ctx, aborted, body, job); err != nil {
		t.Fatalf("aborted operation did not release its reservation: %v", err)
	}
	crashed := scope
	crashed.IdempotencyKey = "crashed"
	digest := sha256.Sum256(body)
	if _, err := pool.Exec(ctx, `INSERT INTO payments_idempotency.requests
		(merchant_id, key_mode, operation, idempotency_key, request_hash, lease_id, locked_at, expires_at)
		VALUES ($1, $2, $3, $4, $5, 'expired-worker', now() - interval '31 seconds', now() + interval '23 hours')`,
		crashed.MerchantID, crashed.KeyMode, crashed.Operation, crashed.IdempotencyKey, digest[:]); err != nil {
		t.Fatal(err)
	}
	if _, err := store.Run(ctx, crashed, conflicting, job); !errors.Is(err, idempotency.ErrMismatch) {
		t.Fatalf("crashed worker's fingerprint was lost: %v", err)
	}
	if _, err := store.Run(ctx, crashed, body, job); err != nil {
		t.Fatalf("expired reservation did not recover: %v", err)
	}
	if _, err := store.Run(ctx, crashed, body, job); err != nil {
		t.Fatalf("recovered request did not replay: %v", err)
	}
	if _, err := pool.Exec(ctx, `UPDATE payments_idempotency.requests
		SET expires_at = now() - interval '1 second' WHERE key_mode = 'test' AND merchant_id = 'merchant-a' AND idempotency_key = 'retry'`); err != nil {
		t.Fatal(err)
	}
	if _, err := store.Run(ctx, scope, conflicting, job); err != nil {
		t.Fatalf("expired response was not replaced: %v", err)
	}
	var jobs int
	if err := pool.QueryRow(ctx, "SELECT count(*) FROM fixture_payment_jobs").Scan(&jobs); err != nil || jobs != 6 {
		t.Fatalf("committed jobs = %d, want 6: %v", jobs, err)
	}
	verifyLeaseAndPruning(t, ctx, pool, store, crashed)
}

func verifyLeaseAndPruning(t *testing.T, ctx context.Context, pool *pgxpool.Pool, store *idempotency.Store, scope idempotency.Scope) {
	t.Helper()
	if _, err := pool.Exec(ctx, `UPDATE payments_idempotency.requests
		SET lease_id = 'current-worker', locked_at = now(), status_code = NULL, response_body = NULL
		WHERE merchant_id = $1 AND key_mode = $2 AND operation = $3 AND idempotency_key = $4`,
		scope.MerchantID, scope.KeyMode, scope.Operation, scope.IdempotencyKey); err != nil {
		t.Fatal(err)
	}
	params := paymentsdb.LockOwnedPaymentIdempotencyParams{
		MerchantID: scope.MerchantID, KeyMode: scope.KeyMode, Operation: scope.Operation,
		IdempotencyKey: scope.IdempotencyKey, LeaseID: "expired-worker",
	}
	stale, err := pool.Begin(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer stale.Rollback(ctx)
	if _, err := paymentsdb.New(stale).LockOwnedPaymentIdempotency(ctx, params); !errors.Is(err, pgx.ErrNoRows) {
		t.Fatalf("stale worker could lock the replacement's reservation: %v", err)
	}
	params.LeaseID = "current-worker"
	if _, err := paymentsdb.New(pool).LockOwnedPaymentIdempotency(ctx, params); err != nil {
		t.Fatalf("replacement worker could not acquire its reservation: %v", err)
	}
	if _, err := pool.Exec(ctx, `UPDATE payments_idempotency.requests SET expires_at = now() - interval '1 second'
		WHERE merchant_id = 'merchant-a' AND key_mode = 'test' AND idempotency_key IN ('retry', 'crashed')`); err != nil {
		t.Fatal(err)
	}
	locked, err := pool.Begin(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer locked.Rollback(ctx)
	key := paymentsdb.LockPaymentIdempotencyParams(scope)
	if _, err := paymentsdb.New(locked).LockPaymentIdempotency(ctx, key); err != nil {
		t.Fatal(err)
	}
	if err := store.PruneExpired(ctx); err != nil {
		t.Fatal(err)
	}
	countRows := func(want int) {
		t.Helper()
		var count int
		if err := pool.QueryRow(ctx, "SELECT count(*) FROM payments_idempotency.requests").Scan(&count); err != nil || count != want {
			t.Fatalf("pruning left %d rows, want %d: %v", count, want, err)
		}
	}
	countRows(4)
	if err := locked.Rollback(ctx); err != nil {
		t.Fatal(err)
	}
	if err := store.PruneExpired(ctx); err != nil {
		t.Fatal(err)
	}
	countRows(3)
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
