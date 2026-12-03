// Command payments-core serves the TSIX Payments API and internal chain event inbox.
package main

import (
	"context"
	"log/slog"
	"net/http"
	"os"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/internal/health"
	"github.com/dakewamama/TSIX/services/payments-core/internal/webhooks"
)

func main() {
	addr := os.Getenv("PAYMENTS_CORE_ADDR")
	if addr == "" {
		addr = ":8080"
	}

	mux := http.NewServeMux()
	mux.HandleFunc("GET /healthz", health.Handler)
	if secret, configured := os.LookupEnv("PAYMENTS_CORE_CHAIN_EVENT_SECRET"); configured {
		ctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		inbox, err := webhooks.OpenInbox(ctx, os.Getenv("PAYMENTS_CORE_DATABASE_URL"), secret)
		cancel()
		if err != nil {
			slog.Error("chain event inbox startup failed", "err", err)
			os.Exit(1)
		}
		defer inbox.Close()
		mux.Handle("POST /internal/chain-events", inbox)
	}

	slog.Info("payments-core listening", "addr", addr)
	if err := http.ListenAndServe(addr, mux); err != nil {
		slog.Error("server stopped", "err", err)
		os.Exit(1)
	}
}
