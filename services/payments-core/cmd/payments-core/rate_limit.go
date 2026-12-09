package main

import (
	"encoding/json"
	"fmt"
	"net/http"
	"os"
	"strconv"

	"github.com/dakewamama/TSIX/services/payments-core/internal/gen"
	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
	"github.com/dakewamama/TSIX/services/payments-core/internal/ratelimit"
)

const (
	defaultRateLimitPerSecond = 10
	defaultRateLimitBurst     = 20
)

func rateLimitConfigFromEnv() (ratelimit.Config, error) {
	config := ratelimit.Config{PerSecond: defaultRateLimitPerSecond, Burst: defaultRateLimitBurst}
	if value := os.Getenv("PAYMENTS_CORE_RATE_LIMIT_PER_SECOND"); value != "" {
		perSecond, err := strconv.ParseFloat(value, 64)
		if err != nil || perSecond <= 0 || perSecond > 100000 {
			return config, fmt.Errorf("PAYMENTS_CORE_RATE_LIMIT_PER_SECOND must be a number above 0 and at most 100000")
		}
		config.PerSecond = perSecond
	}
	if value := os.Getenv("PAYMENTS_CORE_RATE_LIMIT_BURST"); value != "" {
		burst, err := strconv.Atoi(value)
		if err != nil || burst < 1 || burst > 1000000 {
			return config, fmt.Errorf("PAYMENTS_CORE_RATE_LIMIT_BURST must be an integer from 1 to 1000000")
		}
		config.Burst = burst
	}
	return config, nil
}

// limitRequests must run after authentication. Requests without an
// authenticated merchant, such as health probes, are not limited. Idempotent
// replays are limited like any other request because they still cost a
// database round trip.
func limitRequests(limiter *ratelimit.Limiter) func(http.Handler) http.Handler {
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			principal, ok := merchants.FromContext(r.Context())
			if !ok {
				next.ServeHTTP(w, r)
				return
			}
			allowed, retryAfter := limiter.Allow(principal.MerchantID, principal.Mode)
			if allowed {
				next.ServeHTTP(w, r)
				return
			}
			w.Header().Set("Retry-After", strconv.Itoa(retryAfter))
			w.Header().Set("Content-Type", "application/problem+json")
			w.WriteHeader(http.StatusTooManyRequests)
			_ = json.NewEncoder(w).Encode(gen.PaymentError{Code: "rate_limited", Message: "Too many requests. Retry after the number of seconds in the Retry-After header."})
		})
	}
}
