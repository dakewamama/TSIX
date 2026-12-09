package main

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"strings"

	"github.com/dakewamama/TSIX/services/payments-core/internal/gen"
	"github.com/dakewamama/TSIX/services/payments-core/internal/health"
	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
	"github.com/go-chi/chi/v5"
)

type publicAPI struct {
	health.Probes
}

const maxPaymentIntentBody = 8 << 10

var intentsUnavailable = gen.IntentsUnavailableJSONResponse{
	Code:    "payment_intents_unavailable",
	Message: "Payment intent operations are unavailable in this deployment.",
}

func (publicAPI) CreatePaymentIntent(context.Context, gen.CreatePaymentIntentRequestObject) (gen.CreatePaymentIntentResponseObject, error) {
	return gen.CreatePaymentIntent501JSONResponse{IntentsUnavailableJSONResponse: intentsUnavailable}, nil
}

func (publicAPI) GetPaymentIntent(context.Context, gen.GetPaymentIntentRequestObject) (gen.GetPaymentIntentResponseObject, error) {
	return gen.GetPaymentIntent501JSONResponse{IntentsUnavailableJSONResponse: intentsUnavailable}, nil
}

type authorizeMerchant func(context.Context, string, string, string) (merchants.Principal, error)

func registerPublicRoutes(router chi.Router, ping func(context.Context) error, mode string, authorize authorizeMerchant, retries runPaymentOnce, afterAuth ...func(http.Handler) http.Handler) {
	invalidRequest := func(w http.ResponseWriter, _ *http.Request, err error) {
		var tooLarge *http.MaxBytesError
		if errors.As(err, &tooLarge) {
			writePaymentError(w, http.StatusRequestEntityTooLarge, "request_too_large", "The request body exceeds 8 KiB.")
			return
		}
		writePaymentError(w, http.StatusBadRequest, "invalid_request", "The request could not be parsed.")
	}
	unexpectedError := func(w http.ResponseWriter, _ *http.Request, _ error) {
		w.WriteHeader(http.StatusInternalServerError)
	}
	strict := gen.NewStrictHandlerWithOptions(publicAPI{health.Probes{Ping: ping}}, nil, gen.StrictHTTPServerOptions{
		RequestErrorHandlerFunc:  invalidRequest,
		ResponseErrorHandlerFunc: unexpectedError,
	})
	router.Group(func(public chi.Router) {
		public.Use(requireMerchant(mode, authorize))
		for _, middleware := range afterAuth {
			public.Use(middleware)
		}
		gen.HandlerWithOptions(strict, gen.ChiServerOptions{
			BaseRouter:       public,
			Middlewares:      []gen.MiddlewareFunc{retryPaymentCreation(retries), limitPublicRequestBody},
			ErrorHandlerFunc: invalidRequest,
		})
	})
}

func requireMerchant(mode string, authorize authorizeMerchant) func(http.Handler) http.Handler {
	return func(next http.Handler) http.Handler {
		return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
			var scope string
			switch r.Method + " " + chi.RouteContext(r.Context()).RoutePattern() {
			case "POST /v1/payment_intents":
				scope = merchants.IntentsWrite
			case "GET /v1/payment_intents/{intent_id}":
				scope = merchants.IntentsRead
			case "GET /healthz", "GET /readyz":
				next.ServeHTTP(w, r)
				return
			default:
				writePaymentError(w, http.StatusForbidden, "forbidden", "No access policy is configured for this operation.")
				return
			}
			headers := r.Header.Values("Authorization")
			var principal merchants.Principal
			err := merchants.ErrUnauthorized
			if len(headers) == 1 {
				scheme, token, found := strings.Cut(headers[0], " ")
				if found && strings.EqualFold(scheme, "Bearer") && token != "" {
					principal, err = authorize(r.Context(), mode, token, scope)
				}
			}
			switch {
			case err == nil:
				next.ServeHTTP(w, r.WithContext(merchants.WithPrincipal(r.Context(), principal)))
			case errors.Is(err, merchants.ErrUnauthorized):
				w.Header().Set("WWW-Authenticate", "Bearer")
				writePaymentError(w, http.StatusUnauthorized, "unauthorized", "A valid merchant API key is required.")
			case errors.Is(err, merchants.ErrForbidden):
				writePaymentError(w, http.StatusForbidden, "forbidden", "The API key does not permit this operation.")
			default:
				writePaymentError(w, http.StatusServiceUnavailable, "authentication_unavailable", "Merchant authentication is unavailable.")
			}
		})
	}
}

func limitPublicRequestBody(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method == http.MethodPost {
			if r.ContentLength > maxPaymentIntentBody {
				writePaymentError(w, http.StatusRequestEntityTooLarge, "request_too_large", "The request body exceeds 8 KiB.")
				return
			}
			r.Body = http.MaxBytesReader(w, r.Body, maxPaymentIntentBody)
		}
		next.ServeHTTP(w, r)
	})
}

func writePaymentError(w http.ResponseWriter, status int, code, message string) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(gen.PaymentError{Code: code, Message: message})
}
