package migrations

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/internal/idempotency"
	"github.com/dakewamama/TSIX/services/payments-core/internal/ledger"
	"github.com/dakewamama/TSIX/services/payments-core/internal/outbox"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/riverqueue/river"
	"github.com/riverqueue/river/riverdriver/riverpgxv5"
	"github.com/riverqueue/river/rivermigrate"
	"github.com/riverqueue/river/rivertype"
)

func verifyRiverSchema(t *testing.T, ctx context.Context, pool *pgxpool.Pool) {
	t.Helper()
	migrator, err := rivermigrate.New(riverpgxv5.New(pool), nil)
	if err != nil {
		t.Fatal(err)
	}
	var embedded strings.Builder
	for _, name := range []string{"000006_river_schema.up.sql", "000007_river_schema_v7.up.sql"} {
		contents, err := files.ReadFile(name)
		if err != nil {
			t.Fatal(err)
		}
		embedded.Write(contents)
	}
	for _, version := range migrator.AllVersions() {
		rendered := strings.TrimSpace(strings.ReplaceAll(version.SQLUp, "/* TEMPLATE: schema */", ""))
		if !strings.Contains(strings.ReplaceAll(embedded.String(), "\r\n", "\n"), strings.ReplaceAll(rendered, "\r\n", "\n")) {
			t.Fatalf("River migration %03d differs from the embedded schema", version.Version)
		}
	}
	existing, err := migrator.ExistingVersions(ctx)
	if err != nil || len(existing) != len(migrator.AllVersions()) {
		t.Fatalf("River sees %d applied versions, want %d: %v", len(existing), len(migrator.AllVersions()), err)
	}
	result, err := migrator.Migrate(ctx, rivermigrate.DirectionUp, nil)
	if err != nil || len(result.Versions) != 0 {
		t.Fatalf("River migrator found pending versions: %v", err)
	}
}

func verifyJobsCommitWithState(t *testing.T, ctx context.Context, pool *pgxpool.Pool) {
	t.Helper()
	jobs, err := river.NewClient(riverpgxv5.New(pool), &river.Config{Logger: quietLogger()})
	if err != nil {
		t.Fatal(err)
	}
	store := idempotency.NewStore(pool)
	scope := idempotency.Scope{MerchantID: "merchant-a", KeyMode: "test", Operation: "capture_payment", IdempotencyKey: "outbox"}
	body := []byte(`{"amount":"42"}`)
	ref := ledger.Reference{MerchantID: "merchant-a", Mode: "test", Value: "outbox-capture"}
	operation := func(status int, fail error) func(pgx.Tx) (idempotency.Response, error) {
		return func(tx pgx.Tx) (idempotency.Response, error) {
			if _, err := ledger.Post(ctx, tx, ref, []ledger.Entry{
				{Account: "payer_clearing", Mint: ledgerMint, Amount: "-42"},
				{Account: "merchant_pending", Mint: ledgerMint, Amount: "42"},
			}); err != nil {
				return idempotency.Response{}, err
			}
			if _, err := outbox.Append(ctx, tx, jobs, outbox.Event{
				AggregateType: "payment_intent", AggregateID: "pi_outbox",
				EventType: "payment_intent.captured", Payload: json.RawMessage(`{"amount":"42","mint":"` + ledgerMint + `"}`),
			}); err != nil {
				return idempotency.Response{}, err
			}
			return idempotency.Response{Status: status, Body: []byte(`{}`)}, fail
		}
	}
	counts := func() [4]int {
		t.Helper()
		var c [4]int
		if err := pool.QueryRow(ctx, `SELECT
			(SELECT count(*) FROM payments_ledger.transactions WHERE reference = 'outbox-capture'),
			(SELECT count(*) FROM payments_outbox.events WHERE aggregate_id = 'pi_outbox'),
			(SELECT count(*) FROM payments_outbox.streams WHERE aggregate_id = 'pi_outbox'),
			(SELECT count(*) FROM river_job WHERE kind = 'payments_outbox_relay' AND args->>'aggregate_id' = 'pi_outbox')`,
		).Scan(&c[0], &c[1], &c[2], &c[3]); err != nil {
			t.Fatal(err)
		}
		return c
	}
	if response, err := store.Run(ctx, scope, body, operation(501, nil)); err != nil || response.Status != 501 {
		t.Fatalf("refused operation: %d, %v", response.Status, err)
	}
	if c := counts(); c != [4]int{} {
		t.Fatalf("refused operation left state, outbox, stream and job rows %v", c)
	}
	failure := errors.New("operation failed")
	if _, err := store.Run(ctx, scope, body, operation(201, failure)); !errors.Is(err, failure) {
		t.Fatalf("failed operation error = %v", err)
	}
	if c := counts(); c != [4]int{} {
		t.Fatalf("failed operation left state, outbox, stream and job rows %v", c)
	}
	for range 2 {
		if response, err := store.Run(ctx, scope, body, operation(201, nil)); err != nil || response.Status != 201 {
			t.Fatalf("committed operation: %d, %v", response.Status, err)
		}
	}
	if c := counts(); c != [4]int{1, 1, 1, 1} {
		t.Fatalf("committed operation and replay left rows %v, want one of each", c)
	}
	var sequence int64
	if err := pool.QueryRow(ctx, "SELECT sequence FROM payments_outbox.events WHERE aggregate_id = 'pi_outbox'").Scan(&sequence); err != nil || sequence != 1 {
		t.Fatalf("rolled back appends consumed sequence numbers: %d, %v", sequence, err)
	}
	for _, statement := range []string{
		"UPDATE payments_outbox.events SET event_type = 'changed'",
		"DELETE FROM payments_outbox.events",
		"TRUNCATE payments_outbox.events CASCADE",
	} {
		if _, err := pool.Exec(ctx, statement); err == nil {
			t.Fatalf("outbox accepted %q", statement)
		}
	}
	if _, err := outbox.Append(ctx, nil, jobs, outbox.Event{Payload: json.RawMessage(`{`)}); err == nil {
		t.Fatal("outbox accepted an invalid payload")
	}
}

type outboxSink struct {
	mu        sync.Mutex
	attempts  map[string]map[int64]int
	delivered map[string][]outbox.Published
	failures  func(outbox.Published, int) (deliver, fail bool)
}

func (s *outboxSink) Publish(_ context.Context, event outbox.Published) error {
	s.mu.Lock()
	defer s.mu.Unlock()
	key := event.AggregateType + "/" + event.AggregateID
	if s.attempts[key] == nil {
		s.attempts[key] = map[int64]int{}
	}
	s.attempts[key][event.Sequence]++
	deliver, fail := s.failures(event, s.attempts[key][event.Sequence])
	if deliver {
		s.delivered[key] = append(s.delivered[key], event)
	}
	if fail {
		return errors.New("injected publisher failure")
	}
	return nil
}

type immediateRetry struct{}

func (immediateRetry) NextRetry(*rivertype.JobRow) time.Time { return time.Now() }

func verifyOutboxOrder(t *testing.T, dsn string) {
	t.Helper()
	ctx, cancel := context.WithTimeout(context.Background(), 90*time.Second)
	defer cancel()
	cfg, err := pgxpool.ParseConfig(dsn)
	if err != nil {
		t.Fatal(err)
	}
	cfg.MaxConns = 32
	pool, err := pgxpool.NewWithConfig(ctx, cfg)
	if err != nil {
		t.Fatal(err)
	}
	defer pool.Close()
	if _, err := pool.Exec(ctx, "CREATE TABLE fixture_orders (id text PRIMARY KEY, version bigint NOT NULL DEFAULT 0)"); err != nil {
		t.Fatal(err)
	}
	const aggregates, producers, perProducer = 4, 8, 12
	expected := map[string]int64{"payment_intent/pi_outbox": 1}
	type step struct {
		order    string
		rollback bool
	}
	plans := make([][]step, producers)
	for p := range producers {
		for n := range perProducer {
			order := fmt.Sprintf("order-%d", (p+n)%aggregates)
			rollback := (p*perProducer+n)%5 == 0
			plans[p] = append(plans[p], step{order, rollback})
			if !rollback {
				expected["fixture_order/"+order]++
			}
		}
	}
	for a := range aggregates {
		if _, err := pool.Exec(ctx, "INSERT INTO fixture_orders (id) VALUES ($1)", fmt.Sprintf("order-%d", a)); err != nil {
			t.Fatal(err)
		}
	}

	// Each aggregate fails three publish attempts: the first offer of its first
	// event before delivery, then its last event once after delivery (a lost
	// acknowledgement) and once before delivery. The tail failures can only
	// clear through River retries because no later event exists.
	sink := &outboxSink{
		attempts:  map[string]map[int64]int{},
		delivered: map[string][]outbox.Published{},
		failures: func(event outbox.Published, attempt int) (bool, bool) {
			last := expected[event.AggregateType+"/"+event.AggregateID]
			switch {
			case event.Sequence == 1 && attempt == 1:
				return false, true
			case event.Sequence == last && attempt == 1:
				return true, true
			case event.Sequence == last && attempt == 2:
				return false, true
			}
			return true, false
		},
	}
	workers := river.NewWorkers()
	river.AddWorker(workers, outbox.NewRelay(pool, sink))
	client, err := river.NewClient(riverpgxv5.New(pool), &river.Config{
		Queues:            map[string]river.QueueConfig{river.QueueDefault: {MaxWorkers: 8}},
		Workers:           workers,
		RetryPolicy:       immediateRetry{},
		FetchCooldown:     10 * time.Millisecond,
		FetchPollInterval: 50 * time.Millisecond,
		Logger:            quietLogger(),
	})
	if err != nil {
		t.Fatal(err)
	}
	if err := client.Start(ctx); err != nil {
		t.Fatal(err)
	}
	defer func() {
		stop, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancel()
		if err := client.Stop(stop); err != nil {
			t.Error(err)
		}
	}()

	var wg sync.WaitGroup
	errs := make(chan error, producers)
	for p, plan := range plans {
		wg.Add(1)
		go func() {
			defer wg.Done()
			for n, s := range plan {
				if err := produce(ctx, pool, client, s.order, p, n, s.rollback); err != nil {
					errs <- err
					return
				}
			}
		}()
	}
	wg.Wait()
	close(errs)
	for err := range errs {
		t.Fatal(err)
	}

	for {
		var pending int
		if err := pool.QueryRow(ctx, `SELECT count(*) FROM payments_outbox.streams s
			LEFT JOIN payments_outbox.cursors c USING (aggregate_type, aggregate_id)
			WHERE coalesce(c.published_sequence, 0) <> s.last_sequence`).Scan(&pending); err != nil {
			t.Fatal(err)
		}
		if pending == 0 {
			break
		}
		select {
		case <-ctx.Done():
			t.Fatalf("%d aggregates still have unpublished events", pending)
		case <-time.After(50 * time.Millisecond):
		}
	}

	sink.mu.Lock()
	defer sink.mu.Unlock()
	for key, last := range expected {
		var accepted []outbox.Published
		for _, event := range sink.delivered[key] {
			switch {
			case len(accepted) > 0 && event.Sequence == accepted[len(accepted)-1].Sequence:
				if event.Sequence != last || event.ID != accepted[len(accepted)-1].ID {
					t.Fatalf("%s: unexpected redelivery of sequence %d", key, event.Sequence)
				}
			case event.Sequence == int64(len(accepted))+1:
				accepted = append(accepted, event)
			default:
				t.Fatalf("%s: delivered sequence %d after %d", key, event.Sequence, len(accepted))
			}
		}
		if int64(len(accepted)) != last {
			t.Fatalf("%s: published %d events, want %d", key, len(accepted), last)
		}
		if sink.attempts[key][1] < 2 || sink.attempts[key][last] < 3 {
			t.Fatalf("%s: injected failures were not retried: %v", key, sink.attempts[key])
		}
		if strings.HasPrefix(key, "fixture_order/") {
			for i, event := range accepted {
				var payload struct{ Version int64 }
				if err := json.Unmarshal(event.Payload, &payload); err != nil || payload.Version != int64(i)+1 {
					t.Fatalf("%s: event %d carries state version %d: %v", key, i+1, payload.Version, err)
				}
			}
		}
	}
	if len(sink.delivered) != len(expected) {
		t.Fatalf("published %d aggregates, want %d", len(sink.delivered), len(expected))
	}
	var retried int
	if err := pool.QueryRow(ctx, "SELECT count(*) FROM river_job WHERE kind = 'payments_outbox_relay' AND attempt > 1").Scan(&retried); err != nil || retried == 0 {
		t.Fatalf("no relay job was retried by River: %v", err)
	}
	t.Logf("outbox: %d aggregates, %d relay jobs retried by River", len(expected), retried)
}

func produce(ctx context.Context, pool *pgxpool.Pool, jobs outbox.JobInserter, order string, producer, n int, rollback bool) error {
	tx, err := pool.Begin(ctx)
	if err != nil {
		return err
	}
	defer tx.Rollback(ctx)
	var version int64
	if err := tx.QueryRow(ctx, "UPDATE fixture_orders SET version = version + 1 WHERE id = $1 RETURNING version", order).Scan(&version); err != nil {
		return err
	}
	payload, err := json.Marshal(map[string]int64{"version": version, "producer": int64(producer), "step": int64(n)})
	if err != nil {
		return err
	}
	if _, err := outbox.Append(ctx, tx, jobs, outbox.Event{
		AggregateType: "fixture_order", AggregateID: order, EventType: "fixture_order.updated", Payload: payload,
	}); err != nil {
		return err
	}
	if rollback {
		return tx.Rollback(ctx)
	}
	return tx.Commit(ctx)
}

func quietLogger() *slog.Logger {
	return slog.New(slog.NewTextHandler(io.Discard, nil))
}
