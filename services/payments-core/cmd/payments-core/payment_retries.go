package main

import (
	"bytes"
	"context"
	"errors"
	"io"
	"log/slog"
	"net/http"
	"strings"
	"time"
	"unicode/utf8"

	"github.com/dakewamama/TSIX/services/payments-core/internal/idempotency"
	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
	"github.com/go-chi/chi/v5"
	"github.com/jackc/pgx/v5"
)

type paymentTransactionKey struct{}

type runPaymentOnce func(context.Context, idempotency.Scope, []byte, func(pgx.Tx) (idempotency.Response, error)) (idempotency.Response, error)

// idempotentOperations names the idempotency scope of each mutating route.
var idempotentOperations = map[string]string{
	"/v1/payment_intents":                         "create_payment_intent",
	"/v1/webhook_endpoints":                       "create_webhook_endpoint",
	"/v1/webhook_endpoints/{endpoint_id}/disable": "disable_webhook_endpoint",
	"/v1/webhook_deliveries/{delivery_id}/replay": "replay_webhook_delivery",
}

func retryPaymentCreation(run runPaymentOnce) func(http.Handler) http.Handler {
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			operation, ok := idempotentOperations[chi.RouteContext(r.Context()).RoutePattern()]
			if r.Method != http.MethodPost || !ok {
				next.ServeHTTP(w, r)
				return
			}
			key := r.Header.Get("Idempotency-Key")
			if strings.TrimSpace(key) == "" || !utf8.ValidString(key) || utf8.RuneCountInString(key) > 255 {
				writePaymentError(w, http.StatusBadRequest, "invalid_request", "Idempotency-Key must contain 1 to 255 characters.")
				return
			}
			if run == nil {
				next.ServeHTTP(w, r)
				return
			}
			defer r.Body.Close()
			body, err := io.ReadAll(r.Body)
			if err != nil {
				var tooLarge *http.MaxBytesError
				if errors.As(err, &tooLarge) {
					writePaymentError(w, http.StatusRequestEntityTooLarge, "request_too_large", "The request body exceeds 8 KiB.")
					return
				}
				writePaymentError(w, http.StatusBadRequest, "invalid_request", "The request could not be parsed.")
				return
			}
			principal, ok := merchants.FromContext(r.Context())
			if !ok {
				writePaymentError(w, http.StatusUnauthorized, "unauthorized", "A valid merchant API key is required.")
				return
			}
			scope := idempotency.Scope{
				MerchantID: principal.MerchantID, KeyMode: principal.Mode,
				Operation: operation, IdempotencyKey: key,
			}
			fingerprint := body
			if operation != "create_payment_intent" {
				// The path names the endpoint or delivery, so a key reused on another one is a mismatch.
				fingerprint = append([]byte(r.URL.EscapedPath()+"\n"), body...)
			}
			response, err := run(r.Context(), scope, fingerprint, func(tx pgx.Tx) (idempotency.Response, error) {
				request := r.WithContext(context.WithValue(r.Context(), paymentTransactionKey{}, tx))
				request.Body = io.NopCloser(bytes.NewReader(body))
				buffer := &paymentResponseBuffer{headers: make(http.Header)}
				next.ServeHTTP(buffer, request)
				if buffer.status == 0 {
					return idempotency.Response{}, errors.New("payment handler did not write a response")
				}
				return idempotency.Response{Status: buffer.status, Body: buffer.body.Bytes()}, nil
			})
			switch {
			case errors.Is(err, idempotency.ErrInProgress):
				writePaymentError(w, http.StatusConflict, "idempotency_in_progress", "A request with this key is in progress.")
			case errors.Is(err, idempotency.ErrMismatch):
				writePaymentError(w, http.StatusUnprocessableEntity, "idempotency_mismatch", "The key was used with a different request body.")
			case err != nil:
				writePaymentError(w, http.StatusServiceUnavailable, "idempotency_unavailable", "The payment request could not be processed.")
			default:
				w.Header().Set("Content-Type", "application/json")
				w.WriteHeader(response.Status)
				_, _ = w.Write(response.Body)
			}
		})
	}
}

func prunePaymentRetries(ctx context.Context, store *idempotency.Store) {
	ticker := time.NewTicker(time.Minute)
	defer ticker.Stop()
	for {
		pruneCtx, cancel := context.WithTimeout(ctx, 5*time.Second)
		err := store.PruneExpired(pruneCtx)
		cancel()
		if err != nil && ctx.Err() == nil {
			slog.Warn("could not prune expired payment idempotency records", "err", err)
		}
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
	}
}

type paymentResponseBuffer struct {
	headers http.Header
	body    bytes.Buffer
	status  int
}

func (b *paymentResponseBuffer) Header() http.Header { return b.headers }

func (b *paymentResponseBuffer) WriteHeader(status int) {
	if b.status == 0 {
		b.status = status
	}
}

func (b *paymentResponseBuffer) Write(body []byte) (int, error) {
	b.WriteHeader(http.StatusOK)
	return b.body.Write(body)
}
