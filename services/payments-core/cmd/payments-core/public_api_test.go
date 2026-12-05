package main

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/dakewamama/TSIX/services/payments-core/internal/gen"
	"github.com/dakewamama/TSIX/services/payments-core/internal/idempotency"
	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
	"github.com/go-chi/chi/v5"
	"github.com/jackc/pgx/v5"
)

func TestPaymentIntentContractRoutes(t *testing.T) {
	router := chi.NewRouter()
	registerPublicRoutes(router, nil, "test", func(context.Context, string, string, string) (merchants.Principal, error) {
		return merchants.Principal{}, nil
	}, nil)
	const create = "/v1/payment_intents"
	for _, tc := range []struct {
		name, method, path, key, body, code string
		status                              int
	}{
		{"read unavailable", http.MethodGet, create + "/example", "", "", "payment_intents_unavailable", 501},
		{"create unavailable", http.MethodPost, create, "request-1", `{"amount":"9007199254740993","asset":"So11111111111111111111111111111111111111112","network":"solana-devnet","destination":"11111111111111111111111111111111","expires_at":"2030-01-01T00:00:00Z"}`, "payment_intents_unavailable", 501},
		{"missing idempotency key", http.MethodPost, create, "", "{}", "invalid_request", 400},
		{"overlong idempotency key", http.MethodPost, create, strings.Repeat("x", 256), "{}", "invalid_request", 400},
		{"malformed JSON", http.MethodPost, create, "request-1", "{", "invalid_request", 400},
		{"oversized body", http.MethodPost, create, "request-1", strings.Repeat(" ", maxPaymentIntentBody+1), "request_too_large", 413},
		{"oversized stream", http.MethodPost, create, "request-1", strings.Repeat(" ", maxPaymentIntentBody+1), "request_too_large", 413},
	} {
		t.Run(tc.name, func(t *testing.T) {
			request := httptest.NewRequest(tc.method, tc.path, strings.NewReader(tc.body))
			request.Header.Set("Authorization", "Bearer test-fixture")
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

func TestPaymentRetryResponsesUseAuthenticatedScopeAndExactBody(t *testing.T) {
	const body = " { \"amount\": \"42\" }\n"
	for _, tc := range []struct {
		name     string
		err      error
		status   int
		response string
	}{
		{"replay", nil, 201, "{\"id\":\"pi_cached\"}"},
		{"pending", idempotency.ErrInProgress, 409, "idempotency_in_progress"},
		{"mismatch", idempotency.ErrMismatch, 422, "idempotency_mismatch"},
		{"unavailable", errors.New("database unavailable"), 503, "idempotency_unavailable"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			router := chi.NewRouter()
			authorize := func(context.Context, string, string, string) (merchants.Principal, error) {
				return merchants.Principal{MerchantID: "merchant-a", Mode: "live"}, nil
			}
			run := func(_ context.Context, scope idempotency.Scope, payload []byte, _ func(pgx.Tx) (idempotency.Response, error)) (idempotency.Response, error) {
				want := idempotency.Scope{MerchantID: "merchant-a", KeyMode: "live", Operation: "create_payment_intent", IdempotencyKey: "payment-1"}
				if scope != want || string(payload) != body {
					t.Fatalf("wrong retry scope or body: %+v %q", scope, payload)
				}
				return idempotency.Response{Status: 201, Body: []byte(tc.response)}, tc.err
			}
			registerPublicRoutes(router, nil, "live", authorize, run)
			request := httptest.NewRequest(http.MethodPost, "/v1/payment_intents", strings.NewReader(body))
			request.Header.Set("Authorization", "Bearer fixture")
			request.Header.Set("Idempotency-Key", "payment-1")
			response := httptest.NewRecorder()
			router.ServeHTTP(response, request)
			if response.Code != tc.status || response.Header().Get("Content-Type") != "application/json" {
				t.Fatalf("wrong response: %d %v", response.Code, response.Header())
			}
			if tc.err == nil {
				if response.Body.String() != tc.response {
					t.Fatalf("replay changed body: %q", response.Body.String())
				}
				return
			}
			var failure gen.PaymentError
			if err := json.Unmarshal(response.Body.Bytes(), &failure); err != nil || failure.Code != tc.response {
				t.Fatalf("wrong payment error: %q (%v)", response.Body.String(), err)
			}
		})
	}
}

type testPaymentTx struct{ pgx.Tx }

func TestPaymentHandlerWithoutResponseCannotCommit(t *testing.T) {
	run := func(_ context.Context, _ idempotency.Scope, _ []byte, handle func(pgx.Tx) (idempotency.Response, error)) (idempotency.Response, error) {
		response, err := handle(testPaymentTx{})
		if err == nil || response.Status != 0 {
			t.Fatalf("empty handler response was accepted: %+v, %v", response, err)
		}
		return response, err
	}
	router := chi.NewRouter()
	authorize := func(context.Context, string, string, string) (merchants.Principal, error) {
		return merchants.Principal{MerchantID: "merchant-a", Mode: "test"}, nil
	}
	router.With(requireMerchant("test", authorize), limitPublicRequestBody, retryPaymentCreation(run)).
		Post("/v1/payment_intents", func(_ http.ResponseWriter, request *http.Request) {
			if _, ok := request.Context().Value(paymentTransactionKey{}).(testPaymentTx); !ok {
				t.Fatal("handler did not receive the transaction that owns the reservation")
			}
		})
	request := httptest.NewRequest(http.MethodPost, "/v1/payment_intents", strings.NewReader("{}"))
	request.Header.Set("Authorization", "Bearer fixture")
	request.Header.Set("Idempotency-Key", "payment-1")
	response := httptest.NewRecorder()
	router.ServeHTTP(response, request)
	if response.Code != http.StatusServiceUnavailable {
		t.Fatalf("status = %d, want 503", response.Code)
	}
}

func TestPaymentIntentAuthenticationRunsBeforeBodyBinding(t *testing.T) {
	router := chi.NewRouter()
	registerPublicRoutes(router, nil, "test", func(_ context.Context, mode, token, scope string) (merchants.Principal, error) {
		if mode != "test" || scope != merchants.IntentsWrite {
			t.Fatalf("unexpected authentication policy: %s %s", mode, scope)
		}
		switch token {
		case "unknown":
			return merchants.Principal{}, merchants.ErrUnauthorized
		case "read-only":
			return merchants.Principal{}, merchants.ErrForbidden
		default:
			return merchants.Principal{}, errors.New("database down")
		}
	}, nil)
	for _, tc := range []struct {
		name    string
		headers []string
		status  int
	}{
		{"missing", nil, 401},
		{"duplicate", []string{"Bearer unknown", "Bearer read-only"}, 401},
		{"wrong scheme", []string{"Basic fixture"}, 401},
		{"unknown", []string{"bearer unknown"}, 401},
		{"restricted", []string{"Bearer read-only"}, 403},
		{"store unavailable", []string{"Bearer fixture"}, 503},
	} {
		t.Run(tc.name, func(t *testing.T) {
			request := httptest.NewRequest(http.MethodPost, "/v1/payment_intents", strings.NewReader("{"))
			for _, header := range tc.headers {
				request.Header.Add("Authorization", header)
			}
			response := httptest.NewRecorder()
			router.ServeHTTP(response, request)
			if response.Code != tc.status {
				t.Fatalf("status %d, want %d", response.Code, tc.status)
			}
			if tc.status == http.StatusUnauthorized && response.Header().Get("WWW-Authenticate") != "Bearer" {
				t.Fatal("missing Bearer challenge")
			}
		})
	}
}

func TestReadIntentRequiresReadScope(t *testing.T) {
	router := chi.NewRouter()
	registerPublicRoutes(router, nil, "test", func(_ context.Context, _, token, scope string) (merchants.Principal, error) {
		if scope != merchants.IntentsRead {
			t.Fatalf("unexpected scope: %s", scope)
		}
		if token == "write-only" {
			return merchants.Principal{}, merchants.ErrForbidden
		}
		return merchants.Principal{MerchantID: "fixture"}, nil
	}, nil)
	for _, tc := range []struct {
		token  string
		status int
	}{
		{"", http.StatusUnauthorized},
		{"write-only", http.StatusForbidden},
		{"read-only", http.StatusNotImplemented},
	} {
		request := httptest.NewRequest(http.MethodGet, "/v1/payment_intents/pi%5Ffixture", nil)
		if tc.token != "" {
			request.Header.Set("Authorization", "Bearer "+tc.token)
		}
		response := httptest.NewRecorder()
		router.ServeHTTP(response, request)
		if response.Code != tc.status {
			t.Fatalf("status %d, want %d for %q", response.Code, tc.status, tc.token)
		}
	}
}
