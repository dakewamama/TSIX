package main

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/db/migrations"
	"github.com/dakewamama/TSIX/services/payments-core/internal/gen"
	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/idempotency"
	"github.com/dakewamama/TSIX/services/payments-core/internal/intents"
	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
	"github.com/go-chi/chi/v5"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgtype"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/riverqueue/river"
	"github.com/riverqueue/river/riverdriver/riverpgxv5"
)

const (
	intentMint        = "So11111111111111111111111111111111111111112"
	intentDestination = "9UMvu1QW8Hqb45LFCu1PRvEWNND84goAeiXTuakBpCWZ"
	maxU64            = "18446744073709551615"
)

// intentDatabase migrates a database beside the migration test database, so
// it never shares state with the fresh-database migration test.
func intentDatabase(t *testing.T) *pgxpool.Pool {
	t.Helper()
	return migratedDatabase(t, "payments_intent_api_test")
}

func migratedDatabase(t *testing.T, name string) *pgxpool.Pool {
	t.Helper()
	dsn := os.Getenv("PAYMENTS_MIGRATION_TEST_DATABASE_URL")
	if dsn == "" {
		t.Skip("requires PAYMENTS_MIGRATION_TEST_DATABASE_URL")
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Minute)
	defer cancel()
	admin, err := pgx.Connect(ctx, dsn)
	if err != nil {
		t.Fatal(err)
	}
	drop := func() {
		if _, err := admin.Exec(context.Background(), "DROP DATABASE IF EXISTS "+name+" WITH (FORCE)"); err != nil {
			t.Error(err)
		}
	}
	drop()
	if _, err := admin.Exec(ctx, "CREATE DATABASE "+name); err != nil {
		t.Fatal(err)
	}
	cfg, err := pgxpool.ParseConfig(dsn)
	if err != nil {
		t.Fatal(err)
	}
	cfg.ConnConfig.Database = name
	pool, err := pgxpool.NewWithConfig(ctx, cfg)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		pool.Close()
		drop()
		_ = admin.Close(context.Background())
	})
	if err := migrations.Up(ctx, pool); err != nil {
		t.Fatal(err)
	}
	return pool
}

func intentRouter(t *testing.T, pool *pgxpool.Pool) http.Handler {
	t.Helper()
	jobs, err := river.NewClient(riverpgxv5.New(pool), &river.Config{})
	if err != nil {
		t.Fatal(err)
	}
	principals := map[string]merchants.Principal{
		"a-test": {MerchantID: "merchant-a", Mode: "test"},
		"a-live": {MerchantID: "merchant-a", Mode: "live"},
		"b-test": {MerchantID: "merchant-b", Mode: "test"},
	}
	authorize := func(_ context.Context, _, token, _ string) (merchants.Principal, error) {
		principal, ok := principals[token]
		if !ok {
			return merchants.Principal{}, merchants.ErrUnauthorized
		}
		return principal, nil
	}
	router := chi.NewRouter()
	store := idempotency.NewStore(pool)
	registerPublicRoutes(router, pool.Ping, "test", authorize, store.Run,
		paymentIntents{get: paymentsdb.New(pool).GetStoredPaymentIntent, jobs: jobs})
	return router
}

type intentCall struct {
	status int
	body   string
}

func callIntents(t *testing.T, router http.Handler, method, path, token, key, body string) intentCall {
	t.Helper()
	request := httptest.NewRequest(method, path, strings.NewReader(body))
	request.Header.Set("Authorization", "Bearer "+token)
	request.Header.Set("Content-Type", "application/json")
	if key != "" {
		request.Header.Set("Idempotency-Key", key)
	}
	response := httptest.NewRecorder()
	router.ServeHTTP(response, request)
	return intentCall{status: response.Code, body: response.Body.String()}
}

func intentBody(amount string) string {
	return `{"amount":` + amount + `,"asset":"` + intentMint + `","network":"solana-devnet","destination":"` +
		intentDestination + `","purpose":"invoice 42","expires_at":"2030-01-01T00:00:00Z"}`
}

func decodeIntent(t *testing.T, call intentCall) gen.PaymentIntentResponse {
	t.Helper()
	var response gen.PaymentIntentResponse
	if err := json.Unmarshal([]byte(call.body), &response); err != nil {
		t.Fatalf("decode %q: %v", call.body, err)
	}
	return response
}

func TestCreatePaymentIntentPersistsExactTermsAndReplays(t *testing.T) {
	pool := intentDatabase(t)
	router := intentRouter(t, pool)
	ctx := context.Background()
	count := func(query string, args ...any) int {
		t.Helper()
		var n int
		if err := pool.QueryRow(ctx, query, args...).Scan(&n); err != nil {
			t.Fatal(err)
		}
		return n
	}
	body := intentBody(`"` + maxU64 + `"`)

	created := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", "order-1", body)
	if created.status != http.StatusCreated {
		t.Fatalf("create: %d %s", created.status, created.body)
	}
	first := decodeIntent(t, created)
	id := first.Intent.IntentId
	want := `{"intent":{"amount":"18446744073709551615","asset":"` + intentMint + `","destination":"` + intentDestination +
		`","expires_at":"2030-01-01T00:00:00Z","idempotency_key":"order-1","intent_id":"` + id +
		`","network":"solana-devnet","organization_id":"merchant-a","payment_mode":"immediate","purpose":"invoice 42","revision":1},"status":"requires_payment"}` + "\n"
	if created.body != want {
		t.Fatalf("create body:\n%s\nwant:\n%s", created.body, want)
	}
	if len(id) != 36 || id[14] != '7' {
		t.Fatalf("intent ID %q is not a version 7 UUID", id)
	}
	var amount, merchant, mode, key, status string
	if err := pool.QueryRow(ctx, `SELECT amount::text, merchant_id, key_mode, idempotency_key, status
		FROM payments_intents.intents WHERE intent_id = $1`, id).Scan(&amount, &merchant, &mode, &key, &status); err != nil {
		t.Fatal(err)
	}
	if amount != maxU64 || merchant != "merchant-a" || mode != "test" || key != "order-1" || status != "requires_payment" {
		t.Fatalf("stored row = %s %s %s %s %s", amount, merchant, mode, key, status)
	}
	var eventType, eventID, eventAmount, eventOrg, eventMerchant, eventMode string
	var sequence int64
	if err := pool.QueryRow(ctx, `SELECT event_type, sequence, payload->>'id', payload->'data'->>'amount', payload->'data'->>'organization_id',
		merchant_id, key_mode
		FROM payments_outbox.events WHERE aggregate_type = 'payment_intent' AND aggregate_id = $1`, id).
		Scan(&eventType, &sequence, &eventID, &eventAmount, &eventOrg, &eventMerchant, &eventMode); err != nil {
		t.Fatal(err)
	}
	if eventType != "payment_intent.created" || sequence != 1 || eventID != id+":1" || eventAmount != maxU64 || eventOrg != "merchant-a" ||
		eventMerchant != "merchant-a" || eventMode != "test" {
		t.Fatalf("outbox event = %s %d %s %s %s %s %s", eventType, sequence, eventID, eventAmount, eventOrg, eventMerchant, eventMode)
	}
	if n := count(`SELECT count(*) FROM river_job WHERE kind = 'payments_outbox_relay' AND args->>'aggregate_id' = $1`, id); n != 1 {
		t.Fatalf("relay jobs = %d, want 1", n)
	}

	replay := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", "order-1", body)
	if replay != created {
		t.Fatalf("replay = %d %s, want the original response", replay.status, replay.body)
	}
	conflict := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", "order-1", intentBody(`"42"`))
	if conflict != (intentCall{422, `{"code":"idempotency_mismatch","message":"The key was used with a different request body."}` + "\n"}) {
		t.Fatalf("conflicting retry = %d %s", conflict.status, conflict.body)
	}
	if n := count(`SELECT count(*) FROM payments_intents.intents`); n != 1 {
		t.Fatalf("intents after retries = %d, want 1", n)
	}
	if n := count(`SELECT count(*) FROM payments_outbox.events`); n != 1 {
		t.Fatalf("outbox events after retries = %d, want 1", n)
	}

	read := callIntents(t, router, http.MethodGet, "/v1/payment_intents/"+id, "a-test", "", "")
	if read != (intentCall{200, want}) {
		t.Fatalf("read = %d %s", read.status, read.body)
	}
	const notFound = `{"code":"payment_intent_not_found","message":"The payment intent was not found."}` + "\n"
	for _, token := range []string{"b-test", "a-live"} {
		if got := callIntents(t, router, http.MethodGet, "/v1/payment_intents/"+id, token, "", ""); got != (intentCall{404, notFound}) {
			t.Fatalf("%s read another scope's intent: %d %s", token, got.status, got.body)
		}
	}

	other := map[string]string{}
	for _, token := range []string{"b-test", "a-live"} {
		got := callIntents(t, router, http.MethodPost, "/v1/payment_intents", token, "order-1", body)
		if got.status != http.StatusCreated {
			t.Fatalf("%s create with a reused key: %d %s", token, got.status, got.body)
		}
		intent := decodeIntent(t, got).Intent
		if intent.IntentId == id || intent.IdempotencyKey != "order-1" {
			t.Fatalf("%s received %+v", token, intent)
		}
		other[token] = intent.IntentId
	}
	if other["b-test"] == other["a-live"] {
		t.Fatal("separate scopes shared an intent")
	}
	var bMerchant, liveMode string
	if err := pool.QueryRow(ctx, `SELECT
		(SELECT merchant_id FROM payments_intents.intents WHERE intent_id = $1),
		(SELECT key_mode FROM payments_intents.intents WHERE intent_id = $2)`, other["b-test"], other["a-live"]).Scan(&bMerchant, &liveMode); err != nil {
		t.Fatal(err)
	}
	if bMerchant != "merchant-b" || liveMode != "live" {
		t.Fatalf("scoped intents stored as %s and %s", bMerchant, liveMode)
	}

	if _, err := pool.Exec(ctx, `DELETE FROM payments_idempotency.requests WHERE merchant_id = 'merchant-a' AND key_mode = 'test'`); err != nil {
		t.Fatal(err)
	}
	reused := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", "order-1", body)
	if reused != (intentCall{422, `{"code":"idempotency_key_reused","message":"The key already created a payment intent."}` + "\n"}) {
		t.Fatalf("key reused after its retry record expired = %d %s", reused.status, reused.body)
	}
	if n := count(`SELECT count(*) FROM payments_intents.intents`); n != 3 {
		t.Fatalf("intents = %d, want 3", n)
	}
}

func TestCreatePaymentIntentRefusesInvalidTerms(t *testing.T) {
	pool := intentDatabase(t)
	router := intentRouter(t, pool)
	const amountError = `{"code":"invalid_amount","message":"The amount must be a positive integer of token base units without sign, separators or leading zeros."}` + "\n"
	valid := intentBody(`"42"`)
	for _, tc := range []struct {
		name, body string
		want       intentCall
	}{
		{"zero", intentBody(`"0"`), intentCall{422, amountError}},
		{"negative", intentBody(`"-1"`), intentCall{422, amountError}},
		{"explicit plus", intentBody(`"+1"`), intentCall{422, amountError}},
		{"leading zero", intentBody(`"042"`), intentCall{422, amountError}},
		{"decimal", intentBody(`"1.5"`), intentCall{422, amountError}},
		{"exponent", intentBody(`"1e3"`), intentCall{422, amountError}},
		{"letters", intentBody(`"12abc"`), intentCall{422, amountError}},
		{"empty", intentBody(`""`), intentCall{422, amountError}},
		{"above u64", intentBody(`"18446744073709551616"`), intentCall{422, `{"code":"invalid_amount","message":"The amount must not exceed 18446744073709551615 base units."}` + "\n"}},
		{"JSON number", intentBody(`42`), intentCall{400, `{"code":"invalid_request","message":"The request could not be parsed."}` + "\n"}},
		{"JSON float", intentBody(`42.5`), intentCall{400, `{"code":"invalid_request","message":"The request could not be parsed."}` + "\n"}},
		{"mainnet", strings.Replace(valid, "solana-devnet", "solana-mainnet", 1), intentCall{422, `{"code":"invalid_network","message":"The network must be solana-devnet or solana-localnet."}` + "\n"}},
		{"currency symbol", strings.Replace(valid, intentMint, "USDC", 1), intentCall{422, `{"code":"invalid_asset","message":"The asset must be a Solana mint address."}` + "\n"}},
		{"bad destination", strings.Replace(valid, intentDestination, "0OIl", 1), intentCall{422, `{"code":"invalid_destination","message":"The destination must be a Solana address."}` + "\n"}},
		{"past expiry", strings.Replace(valid, "2030-01-01", "2020-01-01", 1), intentCall{422, `{"code":"invalid_expires_at","message":"The expires_at must be in the future."}` + "\n"}},
		{"missing expiry", strings.Replace(valid, `,"expires_at":"2030-01-01T00:00:00Z"`, "", 1), intentCall{422, `{"code":"invalid_expires_at","message":"The expires_at must be in the future."}` + "\n"}},
		{"long purpose", strings.Replace(valid, "invoice 42", strings.Repeat("x", 501), 1), intentCall{422, `{"code":"invalid_purpose","message":"The purpose must be at most 500 characters without NUL."}` + "\n"}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			key := "bad-" + tc.name
			if got := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", key, tc.body); got != tc.want {
				t.Fatalf("got %d %s, want %d %s", got.status, got.body, tc.want.status, tc.want.body)
			}
			if got := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", key, valid); got.status != http.StatusCreated {
				t.Fatalf("refusal kept the key reserved: %d %s", got.status, got.body)
			}
		})
	}
	var intents, events int
	if err := pool.QueryRow(context.Background(), `SELECT
		(SELECT count(*) FROM payments_intents.intents WHERE amount <> 42),
		(SELECT count(*) FROM payments_outbox.events)`).Scan(&intents, &events); err != nil {
		t.Fatal(err)
	}
	if intents != 0 || events != 17 {
		t.Fatalf("refusals stored %d intents with other amounts and %d events, want 0 and 17", intents, events)
	}
}

func TestCreatePaymentIntentUnavailableBeforeMigration9(t *testing.T) {
	pool := intentDatabase(t)
	if _, err := pool.Exec(context.Background(), "DROP TABLE payments_intents.intents"); err != nil {
		t.Fatal(err)
	}
	router := intentRouter(t, pool)
	const unavailable = `{"code":"payment_intents_unavailable","message":"Payment intent operations are unavailable in this deployment."}` + "\n"
	if got := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", "order-1", intentBody(`"42"`)); got != (intentCall{501, unavailable}) {
		t.Fatalf("create without the intent table = %d %s", got.status, got.body)
	}
	var reserved int
	if err := pool.QueryRow(context.Background(), "SELECT count(*) FROM payments_idempotency.requests WHERE status_code IS NOT NULL").Scan(&reserved); err != nil || reserved != 0 {
		t.Fatalf("unavailable create stored a replay: %d, %v", reserved, err)
	}
}

// At schema 9 the outbox has no tenant columns, so creation is unavailable
// until migration 10 while reads keep working.
func TestCreatePaymentIntentUnavailableAtSchema9(t *testing.T) {
	pool := intentDatabase(t)
	ctx := context.Background()
	router := intentRouter(t, pool)
	created := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", "before-rollback", intentBody(`"42"`))
	if created.status != http.StatusCreated {
		t.Fatalf("create at schema 10: %d %s", created.status, created.body)
	}
	down, err := os.ReadFile("../../db/migrations/000010_merchant_webhooks.down.sql")
	if err != nil {
		t.Fatal(err)
	}
	if _, err := pool.Exec(ctx, string(down)); err != nil {
		t.Fatal(err)
	}
	if _, err := pool.Exec(ctx, "UPDATE public.payments_schema_migrations SET version = 9, dirty = false"); err != nil {
		t.Fatal(err)
	}
	const unavailable = `{"code":"payment_intents_unavailable","message":"Payment intent operations are unavailable in this deployment."}` + "\n"
	if got := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", "order-9", intentBody(`"42"`)); got != (intentCall{501, unavailable}) {
		t.Fatalf("create at schema 9 = %d %s, want 501", got.status, got.body)
	}
	if got := callIntents(t, router, http.MethodGet, "/v1/payment_intents/"+decodeIntent(t, created).Intent.IntentId, "a-test", "", ""); got.status != http.StatusOK {
		t.Fatalf("read at schema 9 = %d %s, want 200", got.status, got.body)
	}
	var intentRows, events, reserved int
	if err := pool.QueryRow(ctx, `SELECT
		(SELECT count(*) FROM payments_intents.intents),
		(SELECT count(*) FROM payments_outbox.events),
		(SELECT count(*) FROM payments_idempotency.requests WHERE idempotency_key = 'order-9')`).Scan(&intentRows, &events, &reserved); err != nil {
		t.Fatal(err)
	}
	if intentRows != 1 || events != 1 || reserved != 0 {
		t.Fatalf("unavailable create stored %d intents, %d events and %d retry records, want 1, 1 and 0", intentRows, events, reserved)
	}
}

func TestCreatePaymentIntentRejectsUnknownFieldsAndTrailingJSON(t *testing.T) {
	pool := intentDatabase(t)
	router := intentRouter(t, pool)
	const invalid = `{"code":"invalid_request","message":"The request could not be parsed."}` + "\n"
	valid := intentBody(`"42"`)
	for _, tc := range []struct{ name, body string }{
		{"unknown field", `{"bogus":1,` + valid[1:]},
		{"trailing JSON", valid + `{"x":1}`},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if got := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", "strict-"+tc.name, tc.body); got != (intentCall{400, invalid}) {
				t.Fatalf("got %d %s, want 400 invalid_request", got.status, got.body)
			}
		})
	}
	var intents, events int
	if err := pool.QueryRow(context.Background(), `SELECT
		(SELECT count(*) FROM payments_intents.intents),
		(SELECT count(*) FROM payments_outbox.events)`).Scan(&intents, &events); err != nil {
		t.Fatal(err)
	}
	if intents != 0 || events != 0 {
		t.Fatalf("rejected bodies stored %d intents and %d events, want 0 and 0", intents, events)
	}
}

func TestRecordConfirmationRefusesReusedSignature(t *testing.T) {
	pool := intentDatabase(t)
	router := intentRouter(t, pool)
	ctx := context.Background()
	var ids [2]pgtype.UUID
	for i, key := range []string{"sig-1", "sig-2"} {
		created := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", key, intentBody(`"42"`))
		if created.status != http.StatusCreated {
			t.Fatalf("create %s: %d %s", key, created.status, created.body)
		}
		if err := ids[i].Scan(decodeIntent(t, created).Intent.IntentId); err != nil {
			t.Fatal(err)
		}
	}
	confirm := func(id pgtype.UUID) (paymentsdb.PaymentsIntentsIntent, error) {
		return intents.RecordConfirmation(ctx, pool, paymentsdb.RecordPaymentConfirmationParams{
			IntentID: id, MerchantID: "merchant-a", KeyMode: "test", ExpectedVersion: 1,
			Signature:  pgtype.Text{String: strings.Repeat("A", 88), Valid: true},
			ExecutedAt: pgtype.Timestamptz{Time: time.Now(), Valid: true},
		})
	}
	if first, err := confirm(ids[0]); err != nil || first.Status != "processing" {
		t.Fatalf("first confirmation: %+v, %v", first, err)
	}
	if _, err := confirm(ids[1]); !errors.Is(err, intents.ErrSignatureReused) {
		t.Fatalf("second confirmation with the same signature: %v, want ErrSignatureReused", err)
	}
	second, err := paymentsdb.New(pool).GetStoredPaymentIntent(ctx, paymentsdb.GetStoredPaymentIntentParams{
		IntentID: ids[1], MerchantID: "merchant-a", KeyMode: "test",
	})
	if err != nil || second.Status != "requires_payment" || second.Version != 1 || second.SettlementSignature.Valid {
		t.Fatalf("refused confirmation changed the intent: %+v, %v", second, err)
	}
}

func TestCreatePaymentIntentConcurrentRetriesCreateOnce(t *testing.T) {
	pool := intentDatabase(t)
	router := intentRouter(t, pool)
	const n = 20
	bodies := [2]string{intentBody(`"42"`), intentBody(`"43"`)}
	calls := make([]intentCall, n)
	start := make(chan struct{})
	var wg sync.WaitGroup
	for i := range n {
		wg.Add(1)
		go func() {
			defer wg.Done()
			<-start
			request := httptest.NewRequest(http.MethodPost, "/v1/payment_intents", strings.NewReader(bodies[i%2]))
			request.Header.Set("Authorization", "Bearer a-test")
			request.Header.Set("Content-Type", "application/json")
			request.Header.Set("Idempotency-Key", "race")
			response := httptest.NewRecorder()
			router.ServeHTTP(response, request)
			calls[i] = intentCall{status: response.Code, body: response.Body.String()}
		}()
	}
	close(start)
	wg.Wait()
	created := ""
	for i, call := range calls {
		switch call.status {
		case http.StatusCreated:
			if created == "" {
				created = call.body
			} else if call.body != created {
				t.Fatalf("call %d replayed a different body:\n%s\nfirst:\n%s", i, call.body, created)
			}
		case http.StatusConflict, http.StatusUnprocessableEntity:
			var body gen.PaymentError
			if err := json.Unmarshal([]byte(call.body), &body); err != nil {
				t.Fatalf("call %d: %v", i, err)
			}
			allowed := body.Code == "idempotency_in_progress"
			if call.status == http.StatusUnprocessableEntity {
				allowed = body.Code == "idempotency_mismatch" || body.Code == "idempotency_key_reused"
			}
			if !allowed {
				t.Fatalf("call %d: %d %s", i, call.status, call.body)
			}
		default:
			t.Fatalf("call %d: %d %s", i, call.status, call.body)
		}
	}
	if created == "" {
		t.Fatal("no request created the intent")
	}
	var intentRows, events int
	if err := pool.QueryRow(context.Background(), `SELECT
		(SELECT count(*) FROM payments_intents.intents),
		(SELECT count(*) FROM payments_outbox.events)`).Scan(&intentRows, &events); err != nil {
		t.Fatal(err)
	}
	if intentRows != 1 || events != 1 {
		t.Fatalf("concurrent retries stored %d intents and %d events, want 1 and 1", intentRows, events)
	}
}
