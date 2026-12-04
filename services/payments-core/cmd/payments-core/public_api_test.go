package main

import (
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/dakewamama/TSIX/services/payments-core/internal/gen"
	"github.com/go-chi/chi/v5"
)

func TestPaymentIntentContractRoutes(t *testing.T) {
	router := chi.NewRouter()
	registerPublicRoutes(router, nil)
	const create = "/v1/payment_intents"
	for _, tc := range []struct {
		name, method, path, key, body, code string
		status                              int
	}{
		{"read unavailable", http.MethodGet, create + "/example", "", "", "payment_intents_unavailable", 501},
		{"create unavailable", http.MethodPost, create, "request-1", `{"amount":"9007199254740993","asset":"So11111111111111111111111111111111111111112","network":"solana-devnet","destination":"11111111111111111111111111111111","expires_at":"2030-01-01T00:00:00Z"}`, "payment_intents_unavailable", 501},
		{"missing idempotency key", http.MethodPost, create, "", "{}", "invalid_request", 400},
		{"malformed JSON", http.MethodPost, create, "request-1", "{", "invalid_request", 400},
		{"oversized body", http.MethodPost, create, "request-1", strings.Repeat(" ", maxPaymentIntentBody+1), "request_too_large", 413},
		{"oversized stream", http.MethodPost, create, "request-1", strings.Repeat(" ", maxPaymentIntentBody+1), "request_too_large", 413},
	} {
		t.Run(tc.name, func(t *testing.T) {
			request := httptest.NewRequest(tc.method, tc.path, strings.NewReader(tc.body))
			if tc.key != "" {
				request.Header.Set("Idempotency-Key", tc.key)
			}
			request.Header.Set("Content-Type", "application/json")
			if tc.name == "oversized stream" {
				request.ContentLength = -1
			}
			response := httptest.NewRecorder()
			router.ServeHTTP(response, request)
			if response.Code != tc.status {
				t.Fatalf("status %d, want %d", response.Code, tc.status)
			}
			var body gen.PaymentError
			if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil || body.Code != tc.code {
				t.Fatalf("response %q did not contain code %s: %v", response.Body.String(), tc.code, err)
			}
		})
	}
}
