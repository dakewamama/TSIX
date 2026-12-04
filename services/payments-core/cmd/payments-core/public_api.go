package main

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"

	"github.com/dakewamama/TSIX/services/payments-core/internal/gen"
	"github.com/dakewamama/TSIX/services/payments-core/internal/health"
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

func registerPublicRoutes(router chi.Router, ping func(context.Context) error) {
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
	gen.HandlerWithOptions(strict, gen.ChiServerOptions{
		BaseRouter:       router,
		Middlewares:      []gen.MiddlewareFunc{limitPublicRequestBody},
		ErrorHandlerFunc: invalidRequest,
	})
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
