// Package intents creates direct payment intents and records their domain events.
package intents

import (
	"context"
	"crypto/rand"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"math/big"
	"regexp"
	"strconv"
	"strings"
	"time"
	"unicode/utf8"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/outbox"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgtype"
)

const (
	AggregateType = "payment_intent"
	CreatedEvent  = "payment_intent.created"
	maxPurpose    = 500
)

var (
	ErrDuplicateKey = errors.New("idempotency key already created a payment intent")
	baseUnits       = regexp.MustCompile(`^[1-9][0-9]{0,19}$`)
	solanaAddress   = regexp.MustCompile(`^[1-9A-HJ-NP-Za-km-z]{32,44}$`)
)

// ErrSignatureReused means the settlement signature already confirmed another intent.
var ErrSignatureReused = errors.New("settlement signature already confirmed a payment intent")

// InvalidTermsError names the request field that failed validation.
type InvalidTermsError struct {
	Field  string
	Reason string
}

func (e *InvalidTermsError) Error() string { return e.Field + " " + e.Reason }

type Scope struct {
	MerchantID     string
	KeyMode        string
	IdempotencyKey string
}

type Terms struct {
	Amount      string
	Asset       string
	Network     string
	Destination string
	Purpose     *string
	ExpiresAt   time.Time
}

// ParseAmount accepts a positive u64 in canonical decimal form.
func ParseAmount(amount string) (uint64, error) {
	if !baseUnits.MatchString(amount) {
		return 0, &InvalidTermsError{Field: "amount", Reason: "must be a positive integer of token base units without sign, separators or leading zeros"}
	}
	units, err := strconv.ParseUint(amount, 10, 64)
	if err != nil {
		return 0, &InvalidTermsError{Field: "amount", Reason: "must not exceed 18446744073709551615 base units"}
	}
	return units, nil
}

func (t Terms) validate(now time.Time) (uint64, error) {
	units, err := ParseAmount(t.Amount)
	if err != nil {
		return 0, err
	}
	if !solanaAddress.MatchString(t.Asset) {
		return 0, &InvalidTermsError{Field: "asset", Reason: "must be a Solana mint address"}
	}
	if t.Network != "solana-devnet" && t.Network != "solana-localnet" {
		return 0, &InvalidTermsError{Field: "network", Reason: "must be solana-devnet or solana-localnet"}
	}
	if !solanaAddress.MatchString(t.Destination) {
		return 0, &InvalidTermsError{Field: "destination", Reason: "must be a Solana address"}
	}
	if t.Purpose != nil && (utf8.RuneCountInString(*t.Purpose) > maxPurpose || strings.ContainsRune(*t.Purpose, 0)) {
		return 0, &InvalidTermsError{Field: "purpose", Reason: "must be at most 500 characters without NUL"}
	}
	if !t.ExpiresAt.After(now) {
		return 0, &InvalidTermsError{Field: "expires_at", Reason: "must be in the future"}
	}
	return units, nil
}

// Create stores the intent and appends its created event in tx. The caller
// owns tx and commits it with the idempotent response.
func Create(ctx context.Context, tx pgx.Tx, jobs outbox.JobInserter, scope Scope, terms Terms) (paymentsdb.PaymentsIntentsIntent, error) {
	units, err := terms.validate(time.Now())
	if err != nil {
		return paymentsdb.PaymentsIntentsIntent{}, err
	}
	id, err := newID(time.Now())
	if err != nil {
		return paymentsdb.PaymentsIntentsIntent{}, err
	}
	var purpose pgtype.Text
	if terms.Purpose != nil {
		purpose = pgtype.Text{String: *terms.Purpose, Valid: true}
	}
	stored, err := paymentsdb.New(tx).CreateStoredPaymentIntent(ctx, paymentsdb.CreateStoredPaymentIntentParams{
		IntentID: id, MerchantID: scope.MerchantID, KeyMode: scope.KeyMode,
		Amount: pgtype.Numeric{Int: new(big.Int).SetUint64(units), Valid: true},
		Asset:  terms.Asset, Network: terms.Network, Destination: terms.Destination,
		Purpose: purpose, IdempotencyKey: scope.IdempotencyKey,
		ExpiresAt: pgtype.Timestamptz{Time: terms.ExpiresAt, Valid: true},
	})
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) && pgErr.Code == "23505" && pgErr.ConstraintName == "intents_idempotency_key" {
		return paymentsdb.PaymentsIntentsIntent{}, ErrDuplicateKey
	}
	if err != nil {
		return paymentsdb.PaymentsIntentsIntent{}, fmt.Errorf("store payment intent: %w", err)
	}
	payload, err := json.Marshal(createdEvent(stored))
	if err != nil {
		return paymentsdb.PaymentsIntentsIntent{}, fmt.Errorf("encode payment intent event: %w", err)
	}
	if _, err := outbox.Append(ctx, tx, jobs, outbox.Event{
		AggregateType: AggregateType, AggregateID: stored.IntentID.String(),
		EventType: CreatedEvent, Payload: payload, MerchantID: scope.MerchantID, KeyMode: scope.KeyMode,
	}); err != nil {
		return paymentsdb.PaymentsIntentsIntent{}, err
	}
	return stored, nil
}

// RecordConfirmation moves an unpaid intent to processing under its settlement
// signature. One signature can confirm at most one intent.
func RecordConfirmation(ctx context.Context, db paymentsdb.DBTX, params paymentsdb.RecordPaymentConfirmationParams) (paymentsdb.PaymentsIntentsIntent, error) {
	stored, err := paymentsdb.New(db).RecordPaymentConfirmation(ctx, params)
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) && pgErr.Code == "23505" && pgErr.ConstraintName == "intents_settlement_signature" {
		return paymentsdb.PaymentsIntentsIntent{}, ErrSignatureReused
	}
	return stored, err
}

// Amount returns the stored base units as a canonical decimal string.
func Amount(stored paymentsdb.PaymentsIntentsIntent) (string, error) {
	value, err := stored.Amount.Value()
	decimal, ok := value.(string)
	if err != nil || !ok {
		return "", errors.New("could not encode stored payment intent amount")
	}
	// The database requires integral amounts but can preserve a fractional scale.
	amount, _, _ := strings.Cut(decimal, ".")
	return amount, nil
}

type eventData struct {
	IntentID       string  `json:"intent_id"`
	Revision       int64   `json:"revision"`
	OrganizationID string  `json:"organization_id"`
	Amount         string  `json:"amount"`
	Asset          string  `json:"asset"`
	Network        string  `json:"network"`
	Destination    string  `json:"destination"`
	Purpose        *string `json:"purpose,omitempty"`
	ExpiresAt      string  `json:"expires_at"`
	IdempotencyKey string  `json:"idempotency_key"`
	PaymentMode    string  `json:"payment_mode"`
}

type eventEnvelope struct {
	Type       string    `json:"type"`
	Version    int       `json:"version"`
	ID         string    `json:"id"`
	OccurredAt string    `json:"occurred_at"`
	Data       eventData `json:"data"`
}

// createdEvent follows contracts/events/payment-intent.schema.json. The event
// ID is the intent ID and revision, so relays and consumers can deduplicate it.
func createdEvent(stored paymentsdb.PaymentsIntentsIntent) eventEnvelope {
	amount, _ := Amount(stored)
	data := eventData{
		IntentID: stored.IntentID.String(), Revision: stored.Version, OrganizationID: stored.MerchantID,
		Amount: amount, Asset: stored.Asset, Network: stored.Network, Destination: stored.Destination,
		ExpiresAt: stored.ExpiresAt.Time.UTC().Format(time.RFC3339Nano), IdempotencyKey: stored.IdempotencyKey,
		PaymentMode: "immediate",
	}
	if stored.Purpose.Valid {
		data.Purpose = &stored.Purpose.String
	}
	return eventEnvelope{
		Type: "payment_intent", Version: 1,
		ID:         fmt.Sprintf("%s:%d", data.IntentID, stored.Version),
		OccurredAt: stored.CreatedAt.Time.UTC().Format(time.RFC3339Nano),
		Data:       data,
	}
}

// newID returns an RFC 9562 version 7 UUID, which the intent table requires.
func newID(now time.Time) (pgtype.UUID, error) {
	var id [16]byte
	if _, err := rand.Read(id[6:]); err != nil {
		return pgtype.UUID{}, fmt.Errorf("generate payment intent ID: %w", err)
	}
	var millis [8]byte
	binary.BigEndian.PutUint64(millis[:], uint64(now.UnixMilli()))
	copy(id[:6], millis[2:])
	id[6] = 0x70 | id[6]&0x0f
	id[8] = 0x80 | id[8]&0x3f
	return pgtype.UUID{Bytes: id, Valid: true}, nil
}
