// Command payments-core serves the TSIX Payments API. PC-01 adds chi, config and
// graceful shutdown; this placeholder only exposes the health endpoint.
package main

import (
	"log/slog"
	"net/http"
	"os"

	"github.com/dakewamama/TSIX/services/payments-core/internal/health"
)

func main() {
	addr := os.Getenv("PAYMENTS_CORE_ADDR")
	if addr == "" {
		addr = ":8080"
	}

	mux := http.NewServeMux()
	mux.HandleFunc("GET /healthz", health.Handler)

	slog.Info("payments-core listening", "addr", addr)
	if err := http.ListenAndServe(addr, mux); err != nil {
		slog.Error("server stopped", "err", err)
		os.Exit(1)
	}
}
