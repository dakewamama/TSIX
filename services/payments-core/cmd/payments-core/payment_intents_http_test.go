package main

import (
	"bytes"
	"context"
	"crypto/sha256"
	"math/big"
	"net/http"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/internal/gen"
	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/idempotency"
	"github.com/dakewamama/TSIX/services/payments-core/internal/intents"
	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
	"github.com/dakewamama/TSIX/services/payments-core/internal/outbox"
	"github.com/dakewamama/TSIX/services/payments-core/internal/settlement"
	"github.com/go-chi/chi/v5"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgtype"
	"github.com/riverqueue/river"
	"github.com/riverqueue/river/rivertype"
)

type noopJobs struct{}

func (noopJobs) InsertTx(context.Context, pgx.Tx, river.JobArgs, *river.InsertOpts) (*rivertype.JobInsertResult, error) {
	return &rivertype.JobInsertResult{}, nil
}

type inMemIdempotencyRecord struct {
	hash       [32]byte
	inProgress bool
	response   idempotency.Response
}

type inMemPaymentHarness struct {
	mu      sync.Mutex
	idem    map[idempotency.Scope]*inMemIdempotencyRecord
	intents map[string]paymentsdb.PaymentsIntentsIntent
	byKey   map[string]string
	seq     byte
}

func newInMemPaymentHarness() *inMemPaymentHarness {
	return &inMemPaymentHarness{
		idem:    make(map[idempotency.Scope]*inMemIdempotencyRecord),
		intents: make(map[string]paymentsdb.PaymentsIntentsIntent),
		byKey:   make(map[string]string),
	}
}

func (h *inMemPaymentHarness) runOnce(_ context.Context, scope idempotency.Scope, body []byte, fn func(pgx.Tx) (idempotency.Response, error)) (idempotency.Response, error) {
	hash := sha256.Sum256(body)
	h.mu.Lock()
	if rec, ok := h.idem[scope]; ok {
		h.mu.Unlock()
		if !bytes.Equal(rec.hash[:], hash[:]) {
			return idempotency.Response{}, idempotency.ErrMismatch
		}
		if rec.inProgress {
			return idempotency.Response{}, idempotency.ErrInProgress
		}
		return rec.response, nil
	}
	rec := &inMemIdempotencyRecord{hash: hash, inProgress: true}
	h.idem[scope] = rec
	h.mu.Unlock()

	resp, err := fn(testPaymentTx{})
	h.mu.Lock()
	defer h.mu.Unlock()
	if err != nil || resp.Status < 200 || resp.Status > 299 {
		delete(h.idem, scope)
		return resp, err
	}
	rec.inProgress = false
	rec.response = resp
	return resp, nil
}

func (h *inMemPaymentHarness) create(_ context.Context, _ pgx.Tx, _ outbox.JobInserter, scope intents.Scope, terms intents.Terms) (paymentsdb.PaymentsIntentsIntent, error) {
	units, err := intents.ParseAmount(terms.Amount)
	if err != nil {
		return paymentsdb.PaymentsIntentsIntent{}, err
	}
	if _, err := settlement.DecodePubkey(terms.Asset); err != nil {
		return paymentsdb.PaymentsIntentsIntent{}, &intents.InvalidTermsError{Field: "asset", Reason: "must be a Solana mint address"}
	}
	if terms.Network != "solana-devnet" && terms.Network != "solana-localnet" {
		return paymentsdb.PaymentsIntentsIntent{}, &intents.InvalidTermsError{Field: "network", Reason: "must be solana-devnet or solana-localnet"}
	}
	if _, err := settlement.DecodePubkey(terms.Destination); err != nil {
		return paymentsdb.PaymentsIntentsIntent{}, &intents.InvalidTermsError{Field: "destination", Reason: "must be a Solana address"}
	}
	if !terms.ExpiresAt.After(time.Now()) {
		return paymentsdb.PaymentsIntentsIntent{}, &intents.InvalidTermsError{Field: "expires_at", Reason: "must be in the future"}
	}

	h.mu.Lock()
	defer h.mu.Unlock()
	idemKey := scope.MerchantID + "|" + scope.KeyMode + "|" + scope.IdempotencyKey
	if _, exists := h.byKey[idemKey]; exists {
		return paymentsdb.PaymentsIntentsIntent{}, intents.ErrDuplicateKey
	}
	h.seq++
	var raw [16]byte
	raw[0], raw[6], raw[8], raw[15] = 0x01, 0x70, 0x80, h.seq
	id := pgtype.UUID{Bytes: raw, Valid: true}
	var purpose pgtype.Text
	if terms.Purpose != nil {
		purpose = pgtype.Text{String: *terms.Purpose, Valid: true}
	}
	stored := paymentsdb.PaymentsIntentsIntent{
		IntentID:       id,
		MerchantID:     scope.MerchantID,
		KeyMode:        scope.KeyMode,
		Amount:         pgtype.Numeric{Int: new(big.Int).SetUint64(units), Valid: true},
		Asset:          terms.Asset,
		Network:        terms.Network,
		Destination:    terms.Destination,
		Purpose:        purpose,
		IdempotencyKey: scope.IdempotencyKey,
		CreatedAt:      pgtype.Timestamptz{Time: time.Now().UTC(), Valid: true},
		ExpiresAt:      pgtype.Timestamptz{Time: terms.ExpiresAt.UTC(), Valid: true},
		Status:         intents.StatusRequiresPayment,
		Version:        1,
	}
	h.intents[scope.MerchantID+"|"+scope.KeyMode+"|"+id.String()] = stored
	h.byKey[idemKey] = id.String()
	return stored, nil
}

func (h *inMemPaymentHarness) get(_ context.Context, params paymentsdb.GetStoredPaymentIntentParams) (paymentsdb.PaymentsIntentsIntent, error) {
	h.mu.Lock()
	defer h.mu.Unlock()
	stored, ok := h.intents[params.MerchantID+"|"+params.KeyMode+"|"+params.IntentID.String()]
	if !ok {
		return paymentsdb.PaymentsIntentsIntent{}, pgx.ErrNoRows
	}
	return stored, nil
}

func (h *inMemPaymentHarness) router() http.Handler {
	principals := map[string]merchants.Principal{
		"a-test": {MerchantID: "merchant-a", Mode: "test"},
		"b-test": {MerchantID: "merchant-b", Mode: "test"},
		"a-live": {MerchantID: "merchant-a", Mode: "live"},
	}
	authorize := func(_ context.Context, _, token, _ string) (merchants.Principal, error) {
		p, ok := principals[token]
		if !ok {
			return merchants.Principal{}, merchants.ErrUnauthorized
		}
		return p, nil
	}
	r := chi.NewRouter()
	registerPublicRoutes(r, nil, "test", authorize, h.runOnce, paymentIntents{
		get:    h.get,
		create: h.create,
		jobs:   noopJobs{},
	})
	return r
}

func TestPaymentIntentsHTTPHappyPathAndIdempotentReplay(t *testing.T) {
	h := newInMemPaymentHarness()
	router := h.router()
	body := `{"amount":"1000000","asset":"` + settlement.DevnetMint + `","network":"solana-devnet","destination":"9UMvu1QW8Hqb45LFCu1PRvEWNND84goAeiXTuakBpCWZ","purpose":"direct order","expires_at":"2030-01-01T00:00:00Z"}`

	created := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", "order-100", body)
	if created.status != http.StatusCreated {
		t.Fatalf("create = %d %s, want 201", created.status, created.body)
	}
	resp := decodeIntent(t, created)
	if resp.Status != gen.PaymentIntentResponseStatusRequiresPayment || resp.Intent.Amount != "1000000" || resp.Intent.Asset != settlement.DevnetMint || resp.Intent.Revision != 1 {
		t.Fatalf("unexpected created response: %+v", resp)
	}

	// Idempotent replay returns exact response and does not create a second intent.
	replay := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", "order-100", body)
	if replay != created {
		t.Fatalf("replay = %d %s, want %d %s", replay.status, replay.body, created.status, created.body)
	}
	if len(h.intents) != 1 {
		t.Fatalf("intents stored = %d, want 1", len(h.intents))
	}

	// Conflicting body with same idempotency key returns 422.
	conflictBody := strings.Replace(body, `"1000000"`, `"2000000"`, 1)
	conflict := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", "order-100", conflictBody)
	if conflict.status != http.StatusUnprocessableEntity || !strings.Contains(conflict.body, `"idempotency_mismatch"`) {
		t.Fatalf("conflict = %d %s, want 422 idempotency_mismatch", conflict.status, conflict.body)
	}

	// Readback works for owning merchant+mode, 404 for other tenants/modes.
	read := callIntents(t, router, http.MethodGet, "/v1/payment_intents/"+resp.Intent.IntentId, "a-test", "", "")
	if read.status != http.StatusOK || read.body != created.body {
		t.Fatalf("read = %d %s, want 200 matching created", read.status, read.body)
	}
	for _, token := range []string{"b-test", "a-live"} {
		other := callIntents(t, router, http.MethodGet, "/v1/payment_intents/"+resp.Intent.IntentId, token, "", "")
		if other.status != http.StatusNotFound {
			t.Fatalf("%s read = %d %s, want 404", token, other.status, other.body)
		}
	}
}

func TestPaymentIntentsHTTPInProgressAndInvalidInputs(t *testing.T) {
	h := newInMemPaymentHarness()
	router := h.router()
	valid := `{"amount":"1000000","asset":"` + settlement.DevnetMint + `","network":"solana-devnet","destination":"9UMvu1QW8Hqb45LFCu1PRvEWNND84goAeiXTuakBpCWZ","expires_at":"2030-01-01T00:00:00Z"}`

	// Simulate an in-progress idempotency lease -> 409.
	h.idem[idempotency.Scope{
		MerchantID: "merchant-a", KeyMode: "test", Operation: "create_payment_intent", IdempotencyKey: "in-flight",
	}] = &inMemIdempotencyRecord{hash: sha256.Sum256([]byte(valid)), inProgress: true}
	inFlight := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", "in-flight", valid)
	if inFlight.status != http.StatusConflict || !strings.Contains(inFlight.body, `"idempotency_in_progress"`) {
		t.Fatalf("in-flight = %d %s, want 409 idempotency_in_progress", inFlight.status, inFlight.body)
	}

	for _, tc := range []struct {
		name   string
		body   string
		status int
		code   string
	}{
		{"zero amount", strings.Replace(valid, `"1000000"`, `"0"`, 1), 422, "invalid_amount"},
		{"negative amount", strings.Replace(valid, `"1000000"`, `"-5"`, 1), 422, "invalid_amount"},
		{"float string", strings.Replace(valid, `"1000000"`, `"1.5"`, 1), 422, "invalid_amount"},
		{"json float", strings.Replace(valid, `"1000000"`, `1.5`, 1), 400, "invalid_request"},
		{"symbol mint", strings.Replace(valid, settlement.DevnetMint, "USDC", 1), 422, "invalid_asset"},
		{"mainnet rejected", strings.Replace(valid, "solana-devnet", "solana-mainnet", 1), 422, "invalid_network"},
		{"past expiry", strings.Replace(valid, "2030-01-01", "2020-01-01", 1), 422, "invalid_expires_at"},
		{"unknown field", `{"extra":true,` + valid[1:], 400, "invalid_request"},
		{"trailing json", valid + `{}`, 400, "invalid_request"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			got := callIntents(t, router, http.MethodPost, "/v1/payment_intents", "a-test", "bad-"+tc.name, tc.body)
			if got.status != tc.status || !strings.Contains(got.body, `"`+tc.code+`"`) {
				t.Fatalf("got %d %s, want %d %s", got.status, got.body, tc.status, tc.code)
			}
		})
	}
}
