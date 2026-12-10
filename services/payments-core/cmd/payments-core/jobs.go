package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/db/migrations"
	"github.com/dakewamama/TSIX/services/payments-core/internal/outbox"
	"github.com/dakewamama/TSIX/services/payments-core/internal/webhooks"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/riverqueue/river"
	"github.com/riverqueue/river/riverdriver/riverpgxv5"
)

// newJobClient registers the outbox relay and webhook delivery workers. The
// same client inserts jobs from request transactions; startJobs runs them.
func newJobClient(db *pgxpool.Pool, box *webhooks.SecretBox) (*river.Client[pgx.Tx], error) {
	workers := river.NewWorkers()
	river.AddWorker(workers, outbox.NewTxRelay(db, webhooks.Fanout{}))
	river.AddWorker(workers, webhooks.NewDeliverer(db, box, webhooks.NewSafeClient(15*time.Second)))
	return river.NewClient(riverpgxv5.New(db), &river.Config{
		Queues:  map[string]river.QueueConfig{river.QueueDefault: {MaxWorkers: 16}},
		Workers: workers,
	})
}

// startJobs starts the worker and the sweeper when the schema has the webhook
// tables. On an older schema the client stays insert-only and jobs wait in
// river_job until a release with the required schema starts.
func startJobs(ctx context.Context, db *pgxpool.Pool, jobs *river.Client[pgx.Tx]) (func(), error) {
	check, cancel := context.WithTimeout(ctx, 10*time.Second)
	version, dirty, err := migrations.Version(check, db)
	cancel()
	if err != nil {
		slog.Warn("job worker not started: could not read the schema version", "err", err)
		return func() {}, nil
	}
	if dirty || version < migrations.WorkerVersion {
		slog.Warn("job worker not started: the schema predates merchant webhooks",
			"schema_version", version, "required_version", migrations.WorkerVersion, "dirty", dirty)
		return func() {}, nil
	}
	if err := jobs.Start(ctx); err != nil {
		return nil, fmt.Errorf("start job worker: %w", err)
	}
	sweepCtx, cancel := context.WithCancel(ctx)
	done := make(chan struct{})
	go func() {
		defer close(done)
		sweepJobs(sweepCtx, db, jobs, time.Minute)
	}()
	return func() {
		cancel()
		<-done
		stop, cancelStop := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancelStop()
		if err := jobs.Stop(stop); err != nil && !errors.Is(err, context.Canceled) {
			slog.Warn("job worker did not stop cleanly", "err", err)
		}
	}, nil
}

// sweepJobs makes a lost publication visible and recovers it. River discards a
// job after its maximum attempts; the OutboxOrder liveness property holds only
// while attempts remain, so each discarded relay is logged at error level and
// re-armed, and each discarded delivery is marked failed so its endpoint's
// later events proceed.
func sweepJobs(ctx context.Context, db *pgxpool.Pool, jobs outbox.JobInserter, interval time.Duration) {
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	for {
		sweep, cancel := context.WithTimeout(ctx, 30*time.Second)
		rearmed, discarded, err := outbox.Rearm(sweep, db, jobs)
		if err != nil && ctx.Err() == nil {
			slog.Warn("could not sweep outbox relays", "err", err)
		}
		if rearmed > 0 {
			slog.Error("re-armed outbox relays that River discarded", "aggregates", rearmed, "discarded_relay_jobs", discarded)
		}
		failed, requeued, err := webhooks.Recover(sweep, db, jobs)
		cancel()
		if err != nil && ctx.Err() == nil {
			slog.Warn("could not sweep webhook deliveries", "err", err)
		}
		if failed > 0 || requeued > 0 {
			slog.Error("recovered webhook deliveries without a live job", "failed", failed, "requeued", requeued)
		}
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
	}
}
