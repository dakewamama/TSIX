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

	"github.com/dakewamama/TSIX/services/payments-core/db/migrations"
	"github.com/dakewamama/TSIX/services/payments-core/internal/gen"
	"github.com/dakewamama/TSIX/services/payments-core/internal/health"
	"github.com/dakewamama/TSIX/services/payments-core/internal/webhooks"
	"github.com/go-chi/chi/v5"
	"github.com/jackc/pgx/v5/pgxpool"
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
	migrateOnly := len(args) == 2 && args[0] == "migrate" && args[1] == "up"
	if len(args) > 0 && !migrateOnly {
		return errors.New("usage: payments-core [migrate up]")
	}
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

	if migrateOnly {
		if db == nil {
			return errors.New("PAYMENTS_CORE_DATABASE_URL is required for migrations")
		}
		setup, cancel := context.WithTimeout(ctx, 10*time.Second)
		defer cancel()
		if err := migrations.Up(setup, db); err != nil {
			return errors.New("could not apply the Payments Core migrations")
		}
		return nil
	}

	mux := chi.NewRouter()
	gen.HandlerFromMux(gen.NewStrictHandler(health.Probes{Ping: ping}, nil), mux)
	if secret, configured := os.LookupEnv("PAYMENTS_CORE_CHAIN_EVENT_SECRET"); configured {
		setup, cancel := context.WithTimeout(ctx, 10*time.Second)
		inbox, err := webhooks.OpenInbox(setup, db, secret)
		cancel()
		if err != nil {
			return fmt.Errorf("chain event inbox startup failed: %w", err)
		}
		mux.Post("/internal/chain-events", inbox.ServeHTTP)
	}

	listener, err := net.Listen("tcp", addr)
	if err != nil {
		return fmt.Errorf("listen: %w", err)
	}
	slog.Info("payments-core listening", "addr", listener.Addr())
	server := &http.Server{Handler: mux, ReadHeaderTimeout: 5 * time.Second}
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
