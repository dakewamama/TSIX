package webhooks

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"os"
	"strconv"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/db/migrations"
	"github.com/dakewamama/TSIX/services/payments-core/internal/outbox"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/riverqueue/river"
	"github.com/riverqueue/river/riverdriver/riverpgxv5"
)

const testMint = "So11111111111111111111111111111111111111112"

// webhookDatabase migrates a database beside the migration test database.
func webhookDatabase(t *testing.T) *pgxpool.Pool {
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
	const name = "payments_webhooks_test"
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
	cfg.MaxConns = 16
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

// fastRetries shortens the retry schedule for one test.
func fastRetries(t *testing.T, attempts int) {
	t.Helper()
	schedule, maxAttempts := RetrySchedule, MaxAttempts
	RetrySchedule = make([]time.Duration, attempts-1)
	for i := range RetrySchedule {
		RetrySchedule[i] = 20 * time.Millisecond
	}
	MaxAttempts = attempts
	t.Cleanup(func() { RetrySchedule, MaxAttempts = schedule, maxAttempts })
}

func testBox(t *testing.T) *SecretBox {
	t.Helper()
	box, err := NewSecretBox(base64.StdEncoding.EncodeToString([]byte("0123456789abcdef0123456789abcdef")))
	if err != nil {
		t.Fatal(err)
	}
	return box
}

type received struct {
	path, id, timestamp, signature string
	aggregate                      string
	sequence                       int64
	status                         int
	body                           []byte
}

type receiver struct {
	mu       sync.Mutex
	requests []received
	respond  func(path, aggregate string, sequence int64, attempt int) int
}

func (r *receiver) ServeHTTP(w http.ResponseWriter, req *http.Request) {
	body, _ := io.ReadAll(req.Body)
	var event struct {
		Type string `json:"type"`
		Data struct {
			Aggregate string `json:"aggregate"`
			Sequence  int64  `json:"sequence"`
		} `json:"data"`
	}
	_ = json.Unmarshal(body, &event)
	r.mu.Lock()
	attempt := 1
	for _, seen := range r.requests {
		if seen.path == req.URL.Path && seen.id == req.Header.Get("webhook-id") {
			attempt++
		}
	}
	status := r.respond(req.URL.Path, event.Data.Aggregate, event.Data.Sequence, attempt)
	r.requests = append(r.requests, received{
		path: req.URL.Path, id: req.Header.Get("webhook-id"), timestamp: req.Header.Get("webhook-timestamp"),
		signature: req.Header.Get("webhook-signature"), aggregate: event.Data.Aggregate,
		sequence: event.Data.Sequence, status: status, body: body,
	})
	r.mu.Unlock()
	w.WriteHeader(status)
}

func (r *receiver) at(path string) []received {
	r.mu.Lock()
	defer r.mu.Unlock()
	var matched []received
	for _, request := range r.requests {
		if request.path == path {
			matched = append(matched, request)
		}
	}
	return matched
}

func jobClient(t *testing.T, pool *pgxpool.Pool, deliverer *Deliverer) *river.Client[pgx.Tx] {
	t.Helper()
	workers := river.NewWorkers()
	river.AddWorker(workers, outbox.NewTxRelay(pool, Fanout{}))
	river.AddWorker(workers, deliverer)
	client, err := river.NewClient(riverpgxv5.New(pool), &river.Config{
		Queues:            map[string]river.QueueConfig{river.QueueDefault: {MaxWorkers: 8}},
		Workers:           workers,
		FetchCooldown:     10 * time.Millisecond,
		FetchPollInterval: 50 * time.Millisecond,
		Logger:            slog.New(slog.NewTextHandler(io.Discard, nil)),
	})
	if err != nil {
		t.Fatal(err)
	}
	return client
}

func startClient(t *testing.T, client *river.Client[pgx.Tx]) {
	t.Helper()
	if err := client.Start(context.Background()); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		stop, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancel()
		if err := client.Stop(stop); err != nil {
			t.Error(err)
		}
	})
}

// register creates an endpoint through the public path, then points it at the
// local test server, which the registration check would refuse.
func register(t *testing.T, pool *pgxpool.Pool, endpoints *Endpoints, tenant Tenant, server, path string) string {
	t.Helper()
	ctx := context.Background()
	tx, err := pool.Begin(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback(ctx)
	endpoint, err := endpoints.Create(ctx, tx, tenant, "register"+path, "https://hooks.example.com"+path, nil)
	if err != nil {
		t.Fatal(err)
	}
	if err := tx.Commit(ctx); err != nil {
		t.Fatal(err)
	}
	if _, err := pool.Exec(ctx, "UPDATE payments_webhooks.endpoints SET url = $1 WHERE endpoint_id = $2", server+path, endpoint.ID); err != nil {
		t.Fatal(err)
	}
	return endpoint.ID
}

func emit(t *testing.T, pool *pgxpool.Pool, jobs outbox.JobInserter, tenant Tenant, aggregate string, sequence int64) {
	t.Helper()
	ctx := context.Background()
	tx, err := pool.Begin(ctx)
	if err != nil {
		t.Fatal(err)
	}
	defer tx.Rollback(ctx)
	payload := fmt.Sprintf(`{"aggregate":%q,"sequence":%d,"amount":"18446744073709551615","asset":%q}`, aggregate, sequence, testMint)
	if _, err := outbox.Append(ctx, tx, jobs, outbox.Event{
		AggregateType: "payment_intent", AggregateID: aggregate, EventType: "payment_intent.created",
		Payload: json.RawMessage(payload), MerchantID: tenant.MerchantID, KeyMode: tenant.KeyMode,
	}); err != nil {
		t.Fatal(err)
	}
	if err := tx.Commit(ctx); err != nil {
		t.Fatal(err)
	}
}

func waitFor(t *testing.T, what string, done func() bool) {
	t.Helper()
	deadline := time.Now().Add(30 * time.Second)
	for !done() {
		if time.Now().After(deadline) {
			t.Fatalf("timed out waiting for %s", what)
		}
		time.Sleep(25 * time.Millisecond)
	}
}

func count(t *testing.T, pool *pgxpool.Pool, query string, args ...any) int {
	t.Helper()
	var n int
	if err := pool.QueryRow(context.Background(), query, args...).Scan(&n); err != nil {
		t.Fatal(err)
	}
	return n
}

func resolver() stubResolver {
	return stubResolver{"hooks.example.com": {"93.184.215.14"}}
}

func TestDeliveriesAreSignedOrderedPerAggregateAndTenantScoped(t *testing.T) {
	pool := webhookDatabase(t)
	fastRetries(t, 5)
	ctx := context.Background()
	sink := &receiver{respond: func(path, aggregate string, sequence int64, attempt int) int {
		if path == "/a-test" && aggregate == "pi_1" && sequence == 1 && attempt < 3 {
			return http.StatusInternalServerError
		}
		return http.StatusNoContent
	}}
	server := httptest.NewTLSServer(sink)
	defer server.Close()
	box := testBox(t)
	endpoints := NewEndpoints(box, resolver())
	merchantATest := Tenant{MerchantID: "merchant-a", KeyMode: "test"}
	merchantALive := Tenant{MerchantID: "merchant-a", KeyMode: "live"}
	merchantBTest := Tenant{MerchantID: "merchant-b", KeyMode: "test"}
	aTest := register(t, pool, endpoints, merchantATest, server.URL, "/a-test")
	register(t, pool, endpoints, merchantALive, server.URL, "/a-live")
	bTest := register(t, pool, endpoints, merchantBTest, server.URL, "/b-test")
	disabled := register(t, pool, endpoints, merchantATest, server.URL, "/a-disabled")
	if _, err := endpoints.Disable(ctx, pool, merchantBTest, disabled); !errors.Is(err, ErrNotFound) {
		t.Fatalf("another merchant disabled the endpoint: %v", err)
	}
	if _, err := endpoints.Disable(ctx, pool, merchantATest, disabled); err != nil {
		t.Fatal(err)
	}

	client := jobClient(t, pool, NewDeliverer(pool, box, server.Client()))
	startClient(t, client)
	for sequence := int64(1); sequence <= 3; sequence++ {
		emit(t, pool, client, merchantATest, "pi_1", sequence)
		emit(t, pool, client, merchantATest, "pi_2", sequence)
	}
	emit(t, pool, client, merchantALive, "pi_live", 1)
	emit(t, pool, client, merchantBTest, "pi_b", 1)
	emit(t, pool, client, Tenant{}, "internal", 1)

	waitFor(t, "every delivery to finish", func() bool {
		return count(t, pool, "SELECT count(*) FROM payments_webhooks.deliveries WHERE status = 'succeeded'") == 8 &&
			count(t, pool, `SELECT count(*) FROM payments_outbox.streams s JOIN payments_outbox.cursors c USING (aggregate_type, aggregate_id)
				WHERE c.published_sequence = s.last_sequence`) == 5
	})
	if n := count(t, pool, "SELECT count(*) FROM payments_webhooks.deliveries"); n != 8 {
		t.Fatalf("%d deliveries, want 8", n)
	}

	for path, want := range map[string][]string{
		"/a-test":     {"pi_1/1", "pi_1/1", "pi_1/1", "pi_1/2", "pi_1/3", "pi_2/1", "pi_2/2", "pi_2/3"},
		"/a-live":     {"pi_live/1"},
		"/b-test":     {"pi_b/1"},
		"/a-disabled": nil,
	} {
		perAggregate := map[string][]string{}
		for _, request := range sink.at(path) {
			perAggregate[request.aggregate] = append(perAggregate[request.aggregate], fmt.Sprintf("%s/%d", request.aggregate, request.sequence))
		}
		var got []string
		for _, aggregate := range []string{"pi_1", "pi_2", "pi_live", "pi_b"} {
			got = append(got, perAggregate[aggregate]...)
		}
		if strings.Join(got, ",") != strings.Join(want, ",") {
			t.Fatalf("%s received %v, want %v in this order per aggregate", path, got, want)
		}
	}

	secret, err := endpoints.Secret(ctx, pool, merchantATest, aTest)
	if err != nil {
		t.Fatal(err)
	}
	key, err := DecodeSecret(secret)
	if err != nil {
		t.Fatal(err)
	}
	ids := map[string]string{}
	for _, request := range sink.at("/a-test") {
		timestamp, err := strconv.ParseInt(request.timestamp, 10, 64)
		if err != nil || time.Since(time.Unix(timestamp, 0)).Abs() > time.Minute {
			t.Fatalf("webhook-timestamp %q", request.timestamp)
		}
		if request.signature != Sign(key, request.id, timestamp, request.body) {
			t.Fatalf("signature for %s does not verify with the endpoint secret", request.id)
		}
		if !strings.HasPrefix(request.id, "msg_") {
			t.Fatalf("webhook-id %q", request.id)
		}
		key := fmt.Sprintf("%s/%d", request.aggregate, request.sequence)
		if previous, ok := ids[key]; ok && previous != request.id {
			t.Fatalf("retry of %s changed webhook-id from %s to %s", key, previous, request.id)
		}
		ids[key] = request.id
		var body struct {
			Type      string `json:"type"`
			Timestamp string `json:"timestamp"`
			Data      struct {
				Amount any `json:"amount"`
			} `json:"data"`
		}
		if err := json.Unmarshal(request.body, &body); err != nil || body.Type != "payment_intent.created" || body.Timestamp == "" {
			t.Fatalf("body %s: %v", request.body, err)
		}
		if amount, ok := body.Data.Amount.(string); !ok || amount != "18446744073709551615" {
			t.Fatalf("amount travelled as %#v, want the decimal string", body.Data.Amount)
		}
	}
	if len(ids) != 6 {
		t.Fatalf("%d distinct events at /a-test, want 6", len(ids))
	}

	deliveries, err := endpoints.Deliveries(ctx, pool, merchantATest, aTest)
	if err != nil || len(deliveries) != 6 {
		t.Fatalf("listed %d deliveries: %v", len(deliveries), err)
	}
	for _, delivery := range deliveries {
		wantAttempts := int32(1)
		if delivery.AggregateID == "pi_1" && delivery.Sequence == 1 {
			wantAttempts = 3
		}
		if delivery.Status != "succeeded" || delivery.Attempts != wantAttempts || delivery.LastResponseStatus.Int32 != 204 {
			t.Fatalf("delivery %s/%d: %s after %d attempts (%d)", delivery.AggregateID, delivery.Sequence,
				delivery.Status, delivery.Attempts, delivery.LastResponseStatus.Int32)
		}
	}
	if _, err := endpoints.Deliveries(ctx, pool, merchantBTest, aTest); !errors.Is(err, ErrNotFound) {
		t.Fatalf("merchant B listed merchant A's deliveries: %v", err)
	}
	if _, err := endpoints.Deliveries(ctx, pool, merchantALive, aTest); !errors.Is(err, ErrNotFound) {
		t.Fatalf("live mode listed test mode deliveries: %v", err)
	}
	if _, err := endpoints.Secret(ctx, pool, merchantBTest, aTest); !errors.Is(err, ErrNotFound) {
		t.Fatalf("merchant B read merchant A's secret: %v", err)
	}
	listed, err := endpoints.List(ctx, pool, merchantBTest)
	if err != nil || len(listed) != 1 || listed[0].ID != bTest {
		t.Fatalf("merchant B listed %v: %v", listed, err)
	}
	var stored []byte
	if err := pool.QueryRow(ctx, "SELECT secret_ciphertext FROM payments_webhooks.endpoints WHERE endpoint_id = $1", aTest).Scan(&stored); err != nil {
		t.Fatal(err)
	}
	if strings.Contains(string(stored), string(key)) || strings.Contains(string(stored), secret) {
		t.Fatal("the signing secret is stored in plaintext")
	}
}

func TestRetriesExhaustVisiblyAndReplayResends(t *testing.T) {
	pool := webhookDatabase(t)
	fastRetries(t, 3)
	ctx := context.Background()
	var up sync.Map
	sink := &receiver{respond: func(path, _ string, _ int64, _ int) int {
		if _, ok := up.Load(path); ok {
			return http.StatusOK
		}
		return http.StatusServiceUnavailable
	}}
	server := httptest.NewTLSServer(sink)
	defer server.Close()
	box := testBox(t)
	endpoints := NewEndpoints(box, resolver())
	tenant := Tenant{MerchantID: "merchant-a", KeyMode: "test"}
	other := Tenant{MerchantID: "merchant-b", KeyMode: "test"}
	endpoint := register(t, pool, endpoints, tenant, server.URL, "/down")
	client := jobClient(t, pool, NewDeliverer(pool, box, server.Client()))
	startClient(t, client)
	emit(t, pool, client, tenant, "pi_x", 1)
	emit(t, pool, client, tenant, "pi_x", 2)

	waitFor(t, "both deliveries to fail", func() bool {
		return count(t, pool, "SELECT count(*) FROM payments_webhooks.deliveries WHERE status = 'failed'") == 2
	})
	requests := sink.at("/down")
	var order []string
	for _, request := range requests {
		order = append(order, strconv.FormatInt(request.sequence, 10))
	}
	if strings.Join(order, ",") != "1,1,1,2,2,2" {
		t.Fatalf("attempt order %v, want three attempts of 1 before any of 2", order)
	}
	deliveries, err := endpoints.Deliveries(ctx, pool, tenant, endpoint)
	if err != nil {
		t.Fatal(err)
	}
	for _, delivery := range deliveries {
		if delivery.Status != "failed" || delivery.Attempts != 3 || delivery.LastResponseStatus.Int32 != 503 || !delivery.CompletedAt.Valid {
			t.Fatalf("delivery %d: %s, %d attempts, last %d", delivery.DeliveryID, delivery.Status, delivery.Attempts, delivery.LastResponseStatus.Int32)
		}
	}
	waitFor(t, "River to discard the delivery jobs", func() bool {
		return count(t, pool, "SELECT count(*) FROM river_job WHERE kind = 'payments_webhook_delivery' AND state = 'discarded' AND attempt = 3") == 2
	})
	first := deliveries[len(deliveries)-1]
	if first.Sequence != 1 {
		t.Fatalf("oldest delivery has sequence %d", first.Sequence)
	}

	if _, err := endpoints.Replay(ctx, mustBegin(t, pool), client, other, first.DeliveryID); !errors.Is(err, ErrNotFound) {
		t.Fatalf("merchant B replayed merchant A's delivery: %v", err)
	}
	up.Store("/down", true)
	tx := mustBegin(t, pool)
	replay, err := endpoints.Replay(ctx, tx, client, tenant, first.DeliveryID)
	if err != nil {
		t.Fatal(err)
	}
	if err := tx.Commit(ctx); err != nil {
		t.Fatal(err)
	}
	if !replay.ReplayOf.Valid || replay.ReplayOf.Int64 != first.DeliveryID || replay.MessageID != first.MessageID || replay.Status != "pending" {
		t.Fatalf("replay row %+v", replay)
	}
	waitFor(t, "the replay to succeed", func() bool {
		return count(t, pool, "SELECT count(*) FROM payments_webhooks.deliveries WHERE delivery_id = $1 AND status = 'succeeded'", replay.DeliveryID) == 1
	})
	last := sink.at("/down")[len(sink.at("/down"))-1]
	if last.id != first.MessageID || last.status != http.StatusOK || last.sequence != 1 {
		t.Fatalf("replay sent %s (sequence %d, status %d), want %s", last.id, last.sequence, last.status, first.MessageID)
	}
	if n := count(t, pool, "SELECT count(*) FROM payments_webhooks.deliveries WHERE delivery_id = $1 AND status = 'failed'", first.DeliveryID); n != 1 {
		t.Fatal("replay changed the original delivery record")
	}

	if _, err := pool.Exec(ctx, `INSERT INTO payments_webhooks.deliveries (endpoint_id, message_id, aggregate_type, aggregate_id, sequence, event_type, body)
		VALUES ($1, 'msg_999', 'payment_intent', 'pi_pending', 1, 'payment_intent.created', '{}')`, endpoint); err != nil {
		t.Fatal(err)
	}
	var pending int64
	if err := pool.QueryRow(ctx, "SELECT delivery_id FROM payments_webhooks.deliveries WHERE message_id = 'msg_999'").Scan(&pending); err != nil {
		t.Fatal(err)
	}
	if _, err := endpoints.Replay(ctx, mustBegin(t, pool), client, tenant, pending); !errors.Is(err, ErrDeliveryPending) {
		t.Fatalf("replayed a pending delivery: %v", err)
	}
	if _, err := endpoints.Disable(ctx, pool, tenant, endpoint); err != nil {
		t.Fatal(err)
	}
	if _, err := endpoints.Replay(ctx, mustBegin(t, pool), client, tenant, first.DeliveryID); !errors.Is(err, ErrEndpointDisabled) {
		t.Fatalf("replayed to a disabled endpoint: %v", err)
	}
}

func mustBegin(t *testing.T, pool *pgxpool.Pool) pgx.Tx {
	t.Helper()
	tx, err := pool.Begin(context.Background())
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { _ = tx.Rollback(context.Background()) })
	return tx
}

// TestSweeperRecoversDiscardedJobs runs without a worker, so every River state
// change is the test's own.
func TestSweeperRecoversDiscardedJobs(t *testing.T) {
	pool := webhookDatabase(t)
	ctx := context.Background()
	box := testBox(t)
	endpoints := NewEndpoints(box, resolver())
	tenant := Tenant{MerchantID: "merchant-a", KeyMode: "test"}
	endpoint := register(t, pool, endpoints, tenant, "https://hooks.example.com", "/sweep")
	client := jobClient(t, pool, NewDeliverer(pool, box, http.DefaultClient))
	emit(t, pool, client, tenant, "pi_s", 1)
	emit(t, pool, client, tenant, "pi_s", 2)

	if _, err := pool.Exec(ctx, "UPDATE river_job SET state = 'discarded', finalized_at = now() WHERE kind = 'payments_outbox_relay'"); err != nil {
		t.Fatal(err)
	}
	rearmed, discarded, err := outbox.Rearm(ctx, pool, client)
	if err != nil || rearmed != 1 || discarded != 2 {
		t.Fatalf("rearm: %d aggregates, %d discarded, %v; want 1 and 2", rearmed, discarded, err)
	}
	if rearmed, _, err := outbox.Rearm(ctx, pool, client); err != nil || rearmed != 0 {
		t.Fatalf("second rearm re-armed %d aggregates: %v", rearmed, err)
	}
	relay := outbox.NewTxRelay(pool, Fanout{Jobs: client})
	if err := relay.Work(ctx, &river.Job[outbox.RelayArgs]{Args: outbox.RelayArgs{AggregateType: "payment_intent", AggregateID: "pi_s"}}); err != nil {
		t.Fatal(err)
	}
	if rearmed, _, err := outbox.Rearm(ctx, pool, client); err != nil || rearmed != 0 {
		t.Fatalf("rearm after publication re-armed %d aggregates: %v", rearmed, err)
	}
	deliveryJobs := func() []int64 {
		rows, err := pool.Query(ctx, `SELECT (args->>'delivery_id')::bigint FROM river_job
			WHERE kind = 'payments_webhook_delivery' AND state = 'available' ORDER BY id`)
		if err != nil {
			t.Fatal(err)
		}
		ids, err := pgx.CollectRows(rows, pgx.RowTo[int64])
		if err != nil {
			t.Fatal(err)
		}
		return ids
	}
	var first, second int64
	if err := pool.QueryRow(ctx, `SELECT min(delivery_id), max(delivery_id) FROM payments_webhooks.deliveries
		WHERE endpoint_id = $1`, endpoint).Scan(&first, &second); err != nil {
		t.Fatal(err)
	}
	if jobs := deliveryJobs(); len(jobs) != 1 || jobs[0] != first {
		t.Fatalf("delivery jobs %v, want only the chain head %d", jobs, first)
	}
	if failed, requeued, err := Recover(ctx, pool, client); err != nil || failed != 0 || requeued != 0 {
		t.Fatalf("recover with a live head job: %d failed, %d requeued, %v", failed, requeued, err)
	}

	if _, err := pool.Exec(ctx, "UPDATE river_job SET state = 'discarded', finalized_at = now() WHERE kind = 'payments_webhook_delivery'"); err != nil {
		t.Fatal(err)
	}
	if failed, requeued, err := Recover(ctx, pool, client); err != nil || failed != 1 || requeued != 0 {
		t.Fatalf("recover after discard: %d failed, %d requeued, %v; want 1 and 0", failed, requeued, err)
	}
	var status, lastError string
	if err := pool.QueryRow(ctx, "SELECT status, last_error FROM payments_webhooks.deliveries WHERE delivery_id = $1", first).Scan(&status, &lastError); err != nil {
		t.Fatal(err)
	}
	if status != "failed" || lastError != "attempts exhausted" {
		t.Fatalf("discarded delivery is %s (%s)", status, lastError)
	}
	if jobs := deliveryJobs(); len(jobs) != 1 || jobs[0] != second {
		t.Fatalf("delivery jobs %v, want the released head %d", jobs, second)
	}

	if _, err := pool.Exec(ctx, "DELETE FROM river_job WHERE kind = 'payments_webhook_delivery' AND state = 'available'"); err != nil {
		t.Fatal(err)
	}
	if failed, requeued, err := Recover(ctx, pool, client); err != nil || failed != 0 || requeued != 1 {
		t.Fatalf("recover a lost job: %d failed, %d requeued, %v; want 0 and 1", failed, requeued, err)
	}
	if jobs := deliveryJobs(); len(jobs) != 1 || jobs[0] != second {
		t.Fatalf("delivery jobs %v after requeue, want %d", jobs, second)
	}
}

// insertDelivery stores a delivery of one event without a job.
func insertDelivery(t *testing.T, pool *pgxpool.Pool, endpoint, aggregate, status string, attempts int) int64 {
	t.Helper()
	var id int64
	if err := pool.QueryRow(context.Background(), `INSERT INTO payments_webhooks.deliveries
		(endpoint_id, message_id, aggregate_type, aggregate_id, sequence, event_type, body, status, attempts, completed_at)
		VALUES ($1, 'msg_' || (1000 + (SELECT count(*) FROM payments_webhooks.deliveries)), 'payment_intent', $2, 1,
		        'payment_intent.created', '{}', $3, $4, CASE WHEN $3 = 'pending' THEN NULL ELSE now() END)
		RETURNING delivery_id`, endpoint, aggregate, status, attempts).Scan(&id); err != nil {
		t.Fatal(err)
	}
	return id
}

func liveJobs(t *testing.T, pool *pgxpool.Pool, delivery int64) int {
	t.Helper()
	return count(t, pool, `SELECT count(*) FROM river_job WHERE kind = 'payments_webhook_delivery'
		AND state IN ('available', 'pending', 'retryable', 'running', 'scheduled') AND args->>'delivery_id' = $1::bigint::text`, delivery)
}

func TestConcurrentRecoverQueuesOneJobAndDuplicateJobsDoNotSend(t *testing.T) {
	pool := webhookDatabase(t)
	ctx := context.Background()
	sink := &receiver{respond: func(string, string, int64, int) int { return http.StatusOK }}
	server := httptest.NewTLSServer(sink)
	defer server.Close()
	box := testBox(t)
	endpoints := NewEndpoints(box, resolver())
	tenant := Tenant{MerchantID: "merchant-a", KeyMode: "test"}
	endpoint := register(t, pool, endpoints, tenant, server.URL, "/race")
	deliverer := NewDeliverer(pool, box, server.Client())
	client := jobClient(t, pool, deliverer)
	delivery := insertDelivery(t, pool, endpoint, "pi_race", "pending", 0)

	const sweepers = 8
	requeued := make([]int, sweepers)
	errs := make([]error, sweepers)
	start := make(chan struct{})
	var wg sync.WaitGroup
	for i := range sweepers {
		wg.Add(1)
		go func() {
			defer wg.Done()
			<-start
			_, requeued[i], errs[i] = Recover(ctx, pool, client)
		}()
	}
	close(start)
	wg.Wait()
	total := 0
	for i := range sweepers {
		if errs[i] != nil {
			t.Fatal(errs[i])
		}
		total += requeued[i]
	}
	if total != 1 || liveJobs(t, pool, delivery) != 1 {
		t.Fatalf("%d concurrent sweeps requeued %d times and left %d live jobs, want 1 and 1", sweepers, total, liveJobs(t, pool, delivery))
	}

	duplicate, err := client.Insert(ctx, DeliveryArgs{DeliveryID: delivery}, nil)
	if err != nil {
		t.Fatal(err)
	}
	row := *duplicate.Job
	row.Attempt = 1
	if err := deliverer.Work(ctx, &river.Job[DeliveryArgs]{JobRow: &row, Args: DeliveryArgs{DeliveryID: delivery}}); err != nil {
		t.Fatal(err)
	}
	if sent := len(sink.at("/race")); sent != 0 {
		t.Fatalf("a duplicate job sent the delivery %d times", sent)
	}
	var status string
	var attempts int
	if err := pool.QueryRow(ctx, "SELECT status, attempts FROM payments_webhooks.deliveries WHERE delivery_id = $1", delivery).Scan(&status, &attempts); err != nil {
		t.Fatal(err)
	}
	if status != "pending" || attempts != 0 {
		t.Fatalf("a duplicate job changed the delivery to %s with %d attempts", status, attempts)
	}
}

func TestRecoveredDeliveryKeepsTheAttemptCap(t *testing.T) {
	pool := webhookDatabase(t)
	fastRetries(t, 3)
	sink := &receiver{respond: func(string, string, int64, int) int { return http.StatusServiceUnavailable }}
	server := httptest.NewTLSServer(sink)
	defer server.Close()
	box := testBox(t)
	endpoints := NewEndpoints(box, resolver())
	tenant := Tenant{MerchantID: "merchant-a", KeyMode: "test"}
	endpoint := register(t, pool, endpoints, tenant, server.URL, "/cap")
	client := jobClient(t, pool, NewDeliverer(pool, box, server.Client()))
	lastTry := insertDelivery(t, pool, endpoint, "pi_last", "pending", 2)
	exhausted := insertDelivery(t, pool, endpoint, "pi_used", "pending", 3)

	if failed, requeued, err := Recover(context.Background(), pool, client); err != nil || failed != 0 || requeued != 2 {
		t.Fatalf("recover: %d failed, %d requeued, %v; want 0 and 2", failed, requeued, err)
	}
	startClient(t, client)
	waitFor(t, "both recovered deliveries to fail", func() bool {
		return count(t, pool, "SELECT count(*) FROM payments_webhooks.deliveries WHERE status = 'failed'") == 2
	})
	waitFor(t, "the delivery jobs to finish", func() bool {
		return liveJobs(t, pool, lastTry)+liveJobs(t, pool, exhausted) == 0
	})
	if sent := len(sink.at("/cap")); sent != 1 {
		t.Fatalf("recovered deliveries sent %d requests, want 1 (the last allowed attempt)", sent)
	}
	for delivery, want := range map[int64]int{lastTry: 3, exhausted: 3} {
		var attempts int
		if err := pool.QueryRow(context.Background(), "SELECT attempts FROM payments_webhooks.deliveries WHERE delivery_id = $1", delivery).Scan(&attempts); err != nil {
			t.Fatal(err)
		}
		if attempts != want {
			t.Fatalf("delivery %d has %d attempts, want %d", delivery, attempts, want)
		}
	}
}

func TestReplayRefusesWhileAReplayOfTheEventIsPending(t *testing.T) {
	pool := webhookDatabase(t)
	ctx := context.Background()
	box := testBox(t)
	endpoints := NewEndpoints(box, resolver())
	tenant := Tenant{MerchantID: "merchant-a", KeyMode: "test"}
	endpoint := register(t, pool, endpoints, tenant, "https://hooks.example.com", "/replay")
	client := jobClient(t, pool, NewDeliverer(pool, box, http.DefaultClient))
	source := insertDelivery(t, pool, endpoint, "pi_r", "failed", 3)

	const callers = 6
	results := make([]error, callers)
	start := make(chan struct{})
	var wg sync.WaitGroup
	for i := range callers {
		wg.Add(1)
		go func() {
			defer wg.Done()
			<-start
			tx, err := pool.Begin(ctx)
			if err != nil {
				results[i] = err
				return
			}
			defer tx.Rollback(ctx)
			if _, results[i] = endpoints.Replay(ctx, tx, client, tenant, source); results[i] == nil {
				results[i] = tx.Commit(ctx)
			}
		}()
	}
	close(start)
	wg.Wait()
	replayed := 0
	for i, err := range results {
		switch {
		case err == nil:
			replayed++
		case !errors.Is(err, ErrReplayPending):
			t.Fatalf("replay %d: %v", i, err)
		}
	}
	if replayed != 1 || count(t, pool, "SELECT count(*) FROM payments_webhooks.deliveries WHERE replay_of = $1", source) != 1 {
		t.Fatalf("%d concurrent replays created %d, want 1", callers, replayed)
	}
	var replay int64
	if err := pool.QueryRow(ctx, "SELECT delivery_id FROM payments_webhooks.deliveries WHERE replay_of = $1", source).Scan(&replay); err != nil {
		t.Fatal(err)
	}
	pendingTx := mustBegin(t, pool)
	if _, err := endpoints.Replay(ctx, pendingTx, client, tenant, replay); !errors.Is(err, ErrDeliveryPending) {
		t.Fatalf("replayed a pending replay: %v", err)
	}
	if err := pendingTx.Rollback(ctx); err != nil {
		t.Fatal(err)
	}
	if _, err := pool.Exec(ctx, "UPDATE payments_webhooks.deliveries SET status = 'succeeded', completed_at = now() WHERE delivery_id = $1", replay); err != nil {
		t.Fatal(err)
	}
	for _, from := range []int64{source, replay} {
		tx := mustBegin(t, pool)
		again, err := endpoints.Replay(ctx, tx, client, tenant, from)
		if err != nil {
			t.Fatalf("replay from %d after the earlier replay completed: %v", from, err)
		}
		if !again.ReplayOf.Valid || again.ReplayOf.Int64 != source {
			t.Fatalf("replay from %d points at %+v, want %d", from, again.ReplayOf, source)
		}
		if err := tx.Commit(ctx); err != nil {
			t.Fatal(err)
		}
		if _, err := pool.Exec(ctx, "UPDATE payments_webhooks.deliveries SET status = 'succeeded', completed_at = now() WHERE delivery_id = $1", again.DeliveryID); err != nil {
			t.Fatal(err)
		}
	}
}
