package main

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"strings"

	"github.com/dakewamama/TSIX/services/payments-core/internal/gen"
	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/health"
	"github.com/dakewamama/TSIX/services/payments-core/internal/intents"
	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
	"github.com/dakewamama/TSIX/services/payments-core/internal/outbox"
	"github.com/dakewamama/TSIX/services/payments-core/internal/webhooks"
	"github.com/go-chi/chi/v5"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgtype"
)

type getStoredPaymentIntent func(context.Context, paymentsdb.GetStoredPaymentIntentParams) (paymentsdb.PaymentsIntentsIntent, error)
type createStoredPaymentIntent func(context.Context, pgx.Tx, outbox.JobInserter, intents.Scope, intents.Terms) (paymentsdb.PaymentsIntentsIntent, error)

// paymentIntents enables intent and webhook routes. Reads need get. Creation
// needs jobs and the idempotency transaction that retryPaymentCreation places
// in the context. Webhook routes need webhooks and db; replay also needs jobs.
type paymentIntents struct {
	get      getStoredPaymentIntent
	create   createStoredPaymentIntent
	jobs     outbox.JobInserter
	webhooks *webhooks.Endpoints
	db       paymentsdb.DBTX
}

type publicAPI struct {
	health.Probes
	intents paymentIntents
}

const maxPaymentIntentBody = 8 << 10

var intentsUnavailable = gen.IntentsUnavailableJSONResponse{
	Code:    "payment_intents_unavailable",
	Message: "Payment intent operations are unavailable in this deployment.",
}

func (api publicAPI) CreatePaymentIntent(ctx context.Context, request gen.CreatePaymentIntentRequestObject) (gen.CreatePaymentIntentResponseObject, error) {
	unavailable := gen.CreatePaymentIntent501JSONResponse{IntentsUnavailableJSONResponse: intentsUnavailable}
	tx, ok := ctx.Value(paymentTransactionKey{}).(pgx.Tx)
	if !ok || api.intents.jobs == nil {
		return unavailable, nil
	}
	principal, ok := merchants.FromContext(ctx)
	if !ok {
		return nil, errors.New("missing merchant principal")
	}
	body := request.Body
	createFn := api.intents.create
	if createFn == nil {
		createFn = intents.Create
	}
	stored, err := createFn(ctx, tx, api.intents.jobs, intents.Scope{
		MerchantID: principal.MerchantID, KeyMode: principal.Mode, IdempotencyKey: request.Params.IdempotencyKey,
	}, intents.Terms{
		Amount: body.Amount, Asset: body.Asset, Network: string(body.Network), Destination: body.Destination,
		Purpose: body.Purpose, ExpiresAt: body.ExpiresAt,
	})
	var invalid *intents.InvalidTermsError
	switch {
	case errors.As(err, &invalid):
		return gen.CreatePaymentIntent422JSONResponse{Code: "invalid_" + invalid.Field, Message: "The " + invalid.Error() + "."}, nil
	case errors.Is(err, intents.ErrDuplicateKey):
		return gen.CreatePaymentIntent422JSONResponse{Code: "idempotency_key_reused", Message: "The key already created a payment intent."}, nil
	case missingRelation(err), missingOutboxTenant(err):
		return unavailable, nil
	case err != nil:
		return nil, err
	}
	response, err := intentResponse(stored)
	if err != nil {
		return nil, err
	}
	return gen.CreatePaymentIntent201JSONResponse(response), nil
}

func (api publicAPI) GetPaymentIntent(ctx context.Context, request gen.GetPaymentIntentRequestObject) (gen.GetPaymentIntentResponseObject, error) {
	unavailable := gen.GetPaymentIntent501JSONResponse{IntentsUnavailableJSONResponse: intentsUnavailable}
	if api.intents.get == nil {
		return unavailable, nil
	}

	principal, ok := merchants.FromContext(ctx)
	if !ok {
		return nil, errors.New("missing merchant principal")
	}
	notFound := gen.GetPaymentIntent404JSONResponse{
		Code:    "payment_intent_not_found",
		Message: "The payment intent was not found.",
	}
	var id pgtype.UUID
	if err := id.Scan(request.IntentId); err != nil || !strings.EqualFold(id.String(), request.IntentId) {
		return notFound, nil
	}

	stored, err := api.intents.get(ctx, paymentsdb.GetStoredPaymentIntentParams{
		IntentID:   id,
		MerchantID: principal.MerchantID,
		KeyMode:    principal.Mode,
	})
	switch {
	case errors.Is(err, pgx.ErrNoRows):
		return notFound, nil
	case missingRelation(err):
		return unavailable, nil
	case err != nil:
		return nil, err
	}
	response, err := intentResponse(stored)
	if err != nil {
		return nil, err
	}
	return gen.GetPaymentIntent200JSONResponse(response), nil
}

// missingRelation reports a schema older than the intent, outbox or River tables.
func missingRelation(err error) bool {
	var pgErr *pgconn.PgError
	return errors.As(err, &pgErr) && (pgErr.Code == "42P01" || pgErr.Code == "3F000")
}

// missingOutboxTenant reports a schema before migration 10, whose outbox has
// no tenant columns for intent creation to write. Any other missing column is
// a bug and stays a 500, as it does for reads.
func missingOutboxTenant(err error) bool {
	var pgErr *pgconn.PgError
	if !errors.As(err, &pgErr) || pgErr.Code != "42703" {
		return false
	}
	return strings.Contains(pgErr.Message, `column "merchant_id"`) ||
		strings.Contains(pgErr.Message, `column "key_mode"`)
}

func intentResponse(stored paymentsdb.PaymentsIntentsIntent) (gen.PaymentIntentResponse, error) {
	amount, err := intents.Amount(stored)
	if err != nil {
		return gen.PaymentIntentResponse{}, err
	}
	intent := gen.PaymentIntent{
		Amount:         amount,
		Asset:          stored.Asset,
		Destination:    stored.Destination,
		ExpiresAt:      stored.ExpiresAt.Time.UTC(),
		IdempotencyKey: stored.IdempotencyKey,
		IntentId:       stored.IntentID.String(),
		Network:        gen.SolanaNetwork(stored.Network),
		OrganizationId: stored.MerchantID,
		PaymentMode:    gen.Immediate,
		Revision:       int(stored.Version),
	}
	if stored.Purpose.Valid {
		intent.Purpose = &stored.Purpose.String
	}
	return gen.PaymentIntentResponse{
		Intent: intent,
		Status: gen.PaymentIntentResponseStatus(stored.Status),
	}, nil
}

type authorizeMerchant func(context.Context, string, string, string) (merchants.Principal, error)

func registerPublicRoutes(router chi.Router, ping func(context.Context) error, mode string, authorize authorizeMerchant, retries runPaymentOnce, intentStore paymentIntents, afterAuth ...func(http.Handler) http.Handler) {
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
	api := publicAPI{Probes: health.Probes{Ping: ping}, intents: intentStore}
	strict := gen.NewStrictHandlerWithOptions(api, nil, gen.StrictHTTPServerOptions{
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
			Middlewares:      []gen.MiddlewareFunc{retryPaymentCreation(retries), strictPaymentIntentBody, limitPublicRequestBody},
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
			case "GET /v1/webhook_endpoints", "GET /v1/webhook_endpoints/{endpoint_id}/deliveries":
				scope = merchants.WebhooksRead
			case "POST /v1/webhook_endpoints", "GET /v1/webhook_endpoints/{endpoint_id}/secret",
				"POST /v1/webhook_endpoints/{endpoint_id}/disable", "POST /v1/webhook_deliveries/{delivery_id}/replay":
				scope = merchants.WebhooksWrite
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

// strictPaymentIntentBody enforces additionalProperties: false and a single
// JSON value, which the generated decoder does not check.
func strictPaymentIntentBody(next http.Handler) http.Handler {
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		var target any
		switch {
		case r.Method != http.MethodPost:
		case chi.RouteContext(r.Context()).RoutePattern() == "/v1/payment_intents":
			target = &gen.CreatePaymentIntentJSONRequestBody{}
		case chi.RouteContext(r.Context()).RoutePattern() == "/v1/webhook_endpoints":
			target = &gen.CreateWebhookEndpointJSONRequestBody{}
		}
		if target == nil {
			next.ServeHTTP(w, r)
			return
		}
		body, err := io.ReadAll(r.Body)
		_ = r.Body.Close()
		if err != nil {
			var tooLarge *http.MaxBytesError
			if errors.As(err, &tooLarge) {
				writePaymentError(w, http.StatusRequestEntityTooLarge, "request_too_large", "The request body exceeds 8 KiB.")
				return
			}
			writePaymentError(w, http.StatusBadRequest, "invalid_request", "The request could not be parsed.")
			return
		}
		decoder := json.NewDecoder(bytes.NewReader(body))
		decoder.DisallowUnknownFields()
		var trailing json.RawMessage
		if decoder.Decode(target) != nil || decoder.Decode(&trailing) != io.EOF {
			writePaymentError(w, http.StatusBadRequest, "invalid_request", "The request could not be parsed.")
			return
		}
		r.Body = io.NopCloser(bytes.NewReader(body))
		next.ServeHTTP(w, r)
	})
}

func writePaymentError(w http.ResponseWriter, status int, code, message string) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(gen.PaymentError{Code: code, Message: message})
}
