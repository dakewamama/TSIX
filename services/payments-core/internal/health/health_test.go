package health

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/internal/gen"
)

func TestHandlerReturnsOK(t *testing.T) {
	rec := httptest.NewRecorder()
	handler := gen.Handler(gen.NewStrictHandler(Probes{Ping: func(context.Context) error {
		t.Fatal("liveness must not ping the database")
		return nil
	}}, nil))
	handler.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/healthz", nil))

	if rec.Code != http.StatusOK {
		t.Fatalf("status = %d, want 200", rec.Code)
	}
	if got := strings.TrimSpace(rec.Body.String()); got != `{"status":"ok"}` {
		t.Fatalf("body = %q", got)
	}
}

func TestReadinessHandler(t *testing.T) {
	for _, tc := range []struct {
		name string
		ping func(context.Context) error
		code int
		body string
	}{
		{"standalone", nil, http.StatusOK, `{"status":"ready"}`},
		{"healthy", func(ctx context.Context) error {
			deadline, ok := ctx.Deadline()
			if !ok || time.Until(deadline) > time.Second {
				return errors.New("missing health probe deadline")
			}
			return nil
		}, http.StatusOK, `{"status":"ready"}`},
		{"unavailable", func(context.Context) error {
			return errors.New("fixture database password")
		}, http.StatusServiceUnavailable, `{"status":"unavailable"}`},
	} {
		t.Run(tc.name, func(t *testing.T) {
			rec := httptest.NewRecorder()
			handler := gen.Handler(gen.NewStrictHandler(Probes{Ping: tc.ping}, nil))
			handler.ServeHTTP(rec, httptest.NewRequest(http.MethodGet, "/readyz", nil))
			if rec.Code != tc.code || strings.TrimSpace(rec.Body.String()) != tc.body {
				t.Fatalf("got response %d %q, want %d %q", rec.Code, rec.Body.String(), tc.code, tc.body)
			}
		})
	}
}
