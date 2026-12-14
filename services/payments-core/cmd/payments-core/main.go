// Command payments-core serves the TSIX Payments API and internal chain event inbox.
package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"net"
	"net/http"
	"os"
	"os/signal"
	"syscall"
	"time"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/idempotency"
	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
	"github.com/dakewamama/TSIX/services/payments-core/internal/ratelimit"
	"github.com/dakewamama/TSIX/services/payments-core/internal/settlement"
	"github.com/dakewamama/TSIX/services/payments-core/internal/telemetry"
	"github.com/dakewamama/TSIX/services/payments-core/internal/webhooks"
	"github.com/go-chi/chi/v5"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgxpool"
	"github.com/riverqueue/river"
)

func main() {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()
	if err := run(ctx, os.Args[1:]); err != nil {
		slog.Error("payments-core stopped", "err", err)
		os.Exit(1)
	}
}

func run(ctx context.Context, args []string) error {
	addr := os.Getenv("PAYMENTS_CORE_ADDR")
	if addr == "" {
		addr = ":8080"
	}

	var db *pgxpool.Pool
	var ping func(context.Context) error
	if databaseURL := os.Getenv("PAYMENTS_CORE_DATABASE_URL"); databaseURL != "" {
		pool, err := pgxpool.New(ctx, databaseURL)
		if err != nil {
			return errors.New("could not configure the Payments Core database")
		}
		db, ping = pool, pool.Ping
		defer db.Close()
	}

	if len(args) > 0 {
		return runMaintenance(ctx, db, args, os.Stdout)
	}
	mode := os.Getenv("PAYMENTS_CORE_KEY_MODE")
	if mode == "" {
		mode = "test"
	}
	if !merchants.ValidMode(mode) {
		return errors.New("PAYMENTS_CORE_KEY_MODE must be test or live")
	}
	if settlementPath, configured := os.LookupEnv("PAYMENTS_CORE_SETTLEMENT_CONFIG"); configured && settlementPath != "" {
		cfg, err := settlement.LoadConfig(settlementPath)
		if err != nil {
			return fmt.Errorf("load settlement config: %w", err)
		}
		slog.Info("settlement direct rail configured", "cluster", cfg.Cluster, "program_id", cfg.ProgramID, "fee_bps", cfg.FeeBps)
	}
	var keys merchants.Keys
	var retries runPaymentOnce
	var intentStore paymentIntents
	var jobs *river.Client[pgx.Tx]
	if db != nil {
		var box *webhooks.SecretBox
		if encoded, configured := os.LookupEnv("PAYMENTS_CORE_WEBHOOK_ENCRYPTION_KEY"); configured {
			var err error
			if box, err = webhooks.NewSecretBox(encoded); err != nil {
				return err
			}
		}
		var err error
		jobs, err = newJobClient(db, box)
		if err != nil {
			return fmt.Errorf("configure jobs: %w", err)
		}
		intentStore = paymentIntents{get: paymentsdb.New(db).GetStoredPaymentIntent, jobs: jobs, db: db}
		if box != nil {
			intentStore.webhooks = webhooks.NewEndpoints(box, net.DefaultResolver)
		}
		keys = merchants.NewKeys(db)
		store := idempotency.NewStore(db)
		retries = store.Run
		cleanupCtx, cancel := context.WithCancel(ctx)
		cleanupDone := make(chan struct{})
		go func() {
			defer close(cleanupDone)
			prunePaymentRetries(cleanupCtx, store)
		}()
		defer func() {
			cancel()
			<-cleanupDone
		}()
	}

	rateConfig, err := rateLimitConfigFromEnv()
	if err != nil {
		return err
	}
	tracerProvider, shutdownTracing, err := telemetry.Setup(ctx)
	if err != nil {
		return fmt.Errorf("tracing startup failed: %w", err)
	}
	defer func() {
		flush, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		if err := shutdownTracing(flush); err != nil {
			slog.Warn("could not flush traces", "err", err)
		}
	}()

	mux := chi.NewRouter()
	mux.Use(telemetry.Middleware(tracerProvider))
	registerPublicRoutes(mux, ping, mode, keys.Authorize, retries, intentStore, limitRequests(ratelimit.New(rateConfig, nil)))
	if secret, configured := os.LookupEnv("PAYMENTS_CORE_CHAIN_EVENT_SECRET"); configured {
		migrationMode := os.Getenv("PAYMENTS_CORE_MIGRATION_MODE")
		if migrationMode != "" && migrationMode != "auto" && migrationMode != "external" {
			return errors.New("PAYMENTS_CORE_MIGRATION_MODE must be auto or external")
		}
		setup, cancel := context.WithTimeout(ctx, 10*time.Second)
		inbox, err := webhooks.OpenInbox(setup, db, secret, migrationMode != "external")
		cancel()
		if err != nil {
			return fmt.Errorf("chain event inbox startup failed: %w", err)
		}
		mux.Post("/internal/chain-events", inbox.ServeHTTP)
	}
	if jobs != nil {
		stopJobs, err := startJobs(ctx, db, jobs)
		if err != nil {
			return err
		}
		defer stopJobs()
	}

	listener, err := net.Listen("tcp", addr)
	if err != nil {
		return fmt.Errorf("listen: %w", err)
	}
	slog.Info("payments-core listening", "addr", listener.Addr())
	server := &http.Server{
		Handler:           mux,
		ReadHeaderTimeout: 5 * time.Second,
		ReadTimeout:       10 * time.Second,
	}
	return serve(ctx, server, listener)
}

func serve(ctx context.Context, server *http.Server, listener net.Listener) error {
	listening := make(chan error, 1)
	go func() {
		listening <- server.Serve(listener)
	}()
	select {
	case err := <-listening:
		return fmt.Errorf("listen: %w", err)
	case <-ctx.Done():
		shutdown, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancel()
		if err := server.Shutdown(shutdown); err != nil {
			_ = server.Close()
			return fmt.Errorf("shutdown: %w", err)
		}
		if err := <-listening; !errors.Is(err, http.ErrServerClosed) {
			return fmt.Errorf("listen: %w", err)
		}
		return nil
	}
}
