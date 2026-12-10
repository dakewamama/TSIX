package main

import (
	"context"
	"encoding/json"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/internal/gen"
	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
	"github.com/dakewamama/TSIX/services/payments-core/internal/ratelimit"
	"github.com/go-chi/chi/v5"
)

func rateLimitedRouter(now func() time.Time) http.Handler {
	router := chi.NewRouter()
	authorize := func(_ context.Context, mode, token, _ string) (merchants.Principal, error) {
		return merchants.Principal{MerchantID: "merchant-" + token, KeyID: "key-" + token, Mode: mode}, nil
	}
	limiter := ratelimit.New(ratelimit.Config{PerSecond: 0.5, Burst: 2}, now)
	registerPublicRoutes(router, nil, "test", authorize, nil, paymentIntents{}, limitRequests(limiter))
	return router
}

func get(router http.Handler, path, token string) *httptest.ResponseRecorder {
	request := httptest.NewRequest(http.MethodGet, path, nil)
	if token != "" {
		request.Header.Set("Authorization", "Bearer "+token)
	}
	response := httptest.NewRecorder()
	router.ServeHTTP(response, request)
	return response
}

func TestBurstBeyondLimitReturns429WithRetryAfter(t *testing.T) {
	now := time.Unix(1_700_000_000, 0)
	router := rateLimitedRouter(func() time.Time { return now })
	for i := range 2 {
		if code := get(router, "/v1/payment_intents/a", "a").Code; code != http.StatusNotImplemented {
			t.Fatalf("request %d status %d, want 501", i+1, code)
		}
	}
	response := get(router, "/v1/payment_intents/a", "a")
	if response.Code != http.StatusTooManyRequests {
		t.Fatalf("status %d, want 429", response.Code)
	}
	if got := response.Header().Get("Retry-After"); got != "2" {
		t.Fatalf("Retry-After %q, want 2", got)
	}
	if got := response.Header().Get("Content-Type"); got != "application/problem+json" {
		t.Fatalf("Content-Type %q", got)
	}
	var body gen.PaymentError
	if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil || body.Code != "rate_limited" || body.Message == "" {
		t.Fatalf("body %q: %v", response.Body.String(), err)
	}

	now = now.Add(2 * time.Second)
	if code := get(router, "/v1/payment_intents/a", "a").Code; code != http.StatusNotImplemented {
		t.Fatalf("status %d after waiting Retry-After, want 501", code)
	}
}

func TestMerchantsDoNotShareABucket(t *testing.T) {
	now := time.Unix(1_700_000_000, 0)
	router := rateLimitedRouter(func() time.Time { return now })
	for range 3 {
		get(router, "/v1/payment_intents/a", "a")
	}
	if code := get(router, "/v1/payment_intents/a", "a").Code; code != http.StatusTooManyRequests {
		t.Fatalf("merchant a status %d, want 429", code)
	}
	if code := get(router, "/v1/payment_intents/b", "b").Code; code != http.StatusNotImplemented {
		t.Fatalf("merchant b status %d, want 501", code)
	}
}

func TestHealthEndpointsAreNotLimited(t *testing.T) {
	now := time.Unix(1_700_000_000, 0)
	router := rateLimitedRouter(func() time.Time { return now })
	for range 50 {
		for _, path := range []string{"/healthz", "/readyz"} {
			if code := get(router, path, "").Code; code == http.StatusTooManyRequests {
				t.Fatalf("%s was rate limited", path)
			}
		}
	}
}

func TestUnauthenticatedRequestsDoNotConsumeMerchantTokens(t *testing.T) {
	now := time.Unix(1_700_000_000, 0)
	router := rateLimitedRouter(func() time.Time { return now })
	for range 5 {
		get(router, "/v1/payment_intents/a", "")
	}
	if code := get(router, "/v1/payment_intents/a", "a").Code; code != http.StatusNotImplemented {
		t.Fatalf("status %d, want 501", code)
	}
}

func TestRateLimitConfigFromEnv(t *testing.T) {
	t.Setenv("PAYMENTS_CORE_RATE_LIMIT_PER_SECOND", "")
	t.Setenv("PAYMENTS_CORE_RATE_LIMIT_BURST", "")
	config, err := rateLimitConfigFromEnv()
	if err != nil || config.PerSecond != defaultRateLimitPerSecond || config.Burst != defaultRateLimitBurst {
		t.Fatalf("defaults: %+v %v", config, err)
	}
	t.Setenv("PAYMENTS_CORE_RATE_LIMIT_PER_SECOND", "2.5")
	t.Setenv("PAYMENTS_CORE_RATE_LIMIT_BURST", "7")
	if config, err = rateLimitConfigFromEnv(); err != nil || config.PerSecond != 2.5 || config.Burst != 7 {
		t.Fatalf("override: %+v %v", config, err)
	}
	for _, bad := range [][2]string{{"0", "7"}, {"-1", "7"}, {"abc", "7"}, {"2", "0"}, {"2", "x"}} {
		t.Setenv("PAYMENTS_CORE_RATE_LIMIT_PER_SECOND", bad[0])
		t.Setenv("PAYMENTS_CORE_RATE_LIMIT_BURST", bad[1])
		if _, err := rateLimitConfigFromEnv(); err == nil {
			t.Fatalf("%v accepted", bad)
		}
	}
}
