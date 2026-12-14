package intents

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
	"time"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/ledger"
	"github.com/dakewamama/TSIX/services/payments-core/internal/outbox"
	"github.com/dakewamama/TSIX/services/payments-core/internal/settlement"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgtype"
)

const (
	StatusRequiresPayment = "requires_payment"
	StatusProcessing      = "processing"
	StatusRequiresAction  = "requires_action"
	StatusSucceeded       = "succeeded"
	StatusExpired         = "expired"
	StatusCanceled        = "canceled"
	StatusFailed          = "failed"
	StatusRefundPending   = "refund_pending"
	StatusRefunded        = "refunded"

	ProcessingEvent = "payment_intent.processing"
	SucceededEvent  = "payment_intent.succeeded"
	ExpiredEvent    = "payment_intent.expired"
	UnresolvedEvent = "payment_intent.unresolved"
)

var (
	ErrNotFound          = errors.New("payment intent not found")
	ErrInvalidTransition = errors.New("payment intent state transition refused")
	ErrUnresolved        = errors.New("payment intent has an unresolved on-chain movement")
)

// ValidTransition reports whether moving a payment intent from one lifecycle
// status to another is permitted by the system-design section 5 state machine.
// An in-flight processing intent cannot transition directly to failed; it
// remains unresolved until finalized or reconciled.
func ValidTransition(from, to string) bool {
	switch from {
	case StatusRequiresPayment, StatusRequiresAction:
		switch to {
		case StatusProcessing, StatusRequiresAction, StatusExpired, StatusCanceled, StatusFailed:
			return to != from
		}
	case StatusProcessing:
		return to == StatusSucceeded
	case StatusSucceeded:
		return to == StatusRefundPending
	case StatusRefundPending:
		return to == StatusRefunded
	}
	return false
}

// LifecycleStore abstracts the version-checked intent queries so lifecycle
// transitions can run against a real pgx.Tx or an in-memory test double.
type LifecycleStore interface {
	GetStoredPaymentIntent(context.Context, paymentsdb.GetStoredPaymentIntentParams) (paymentsdb.PaymentsIntentsIntent, error)
	RecordPaymentConfirmation(context.Context, paymentsdb.RecordPaymentConfirmationParams) (paymentsdb.PaymentsIntentsIntent, error)
	RecordPaymentFinality(context.Context, paymentsdb.RecordPaymentFinalityParams) (paymentsdb.PaymentsIntentsIntent, error)
	ExpireStoredPaymentIntent(context.Context, paymentsdb.ExpireStoredPaymentIntentParams) (paymentsdb.PaymentsIntentsIntent, error)
}

// LedgerPoster posts a balanced double-entry batch inside the caller's transaction.
type LedgerPoster func(context.Context, ledger.Reference, []ledger.Entry) (int64, error)

// OutboxAppender appends a domain event inside the caller's transaction.
type OutboxAppender func(context.Context, outbox.Event) (int64, error)

// Lifecycle coordinates verified direct-route settlement transitions,
// double-entry ledger postings, and outbox domain events in one transaction.
type Lifecycle struct {
	cfg    settlement.Config
	store  LifecycleStore
	post   LedgerPoster
	append OutboxAppender
}

// NewLifecycle constructs a Lifecycle service from explicit collaborators.
func NewLifecycle(cfg settlement.Config, store LifecycleStore, post LedgerPoster, appendEvent OutboxAppender) *Lifecycle {
	return &Lifecycle{
		cfg:    cfg,
		store:  store,
		post:   post,
		append: appendEvent,
	}
}

// NewTxLifecycle binds a Lifecycle service to a single PostgreSQL transaction
// using sqlc queries, ledger.Post, and outbox.Append.
func NewTxLifecycle(cfg settlement.Config, tx pgx.Tx, jobs outbox.JobInserter) *Lifecycle {
	return NewLifecycle(
		cfg,
		paymentsdb.New(tx),
		func(ctx context.Context, ref ledger.Reference, entries []ledger.Entry) (int64, error) {
			return ledger.Post(ctx, tx, ref, entries)
		},
		func(ctx context.Context, event outbox.Event) (int64, error) {
			return outbox.Append(ctx, tx, jobs, event)
		},
	)
}

// TenantScope identifies the merchant and key mode owning a payment intent.
type TenantScope struct {
	MerchantID string
	KeyMode    string
}

// ObserveDirectSettlement verifies on-chain direct-route evidence against the
// stored intent terms and advances the intent, ledger, and outbox atomically.
//
// If the observation is an unmatched movement carrying the intent reference
// (such as a bare SPL transfer instead of tsix_payments), the intent stays in
// its current status, no ledger entries are posted, an unresolved outbox event
// is recorded for reconciliation, and ErrUnresolved is returned.
func (l *Lifecycle) ObserveDirectSettlement(
	ctx context.Context,
	scope TenantScope,
	intentID pgtype.UUID,
	merchantAuthority string,
	ev settlement.ChainEvidence,
) (paymentsdb.PaymentsIntentsIntent, error) {
	current, err := l.store.GetStoredPaymentIntent(ctx, paymentsdb.GetStoredPaymentIntentParams{
		IntentID:   intentID,
		MerchantID: scope.MerchantID,
		KeyMode:    scope.KeyMode,
	})
	if errors.Is(err, pgx.ErrNoRows) {
		return paymentsdb.PaymentsIntentsIntent{}, ErrNotFound
	}
	if err != nil {
		return paymentsdb.PaymentsIntentsIntent{}, fmt.Errorf("read payment intent: %w", err)
	}

	amountStr, err := Amount(current)
	if err != nil {
		return paymentsdb.PaymentsIntentsIntent{}, err
	}
	gross, err := ParseAmount(amountStr)
	if err != nil {
		return paymentsdb.PaymentsIntentsIntent{}, err
	}

	expected := settlement.ExpectedSettlement{
		IntentID:          current.IntentID.Bytes,
		MerchantAuthority: merchantAuthority,
		Network:           current.Network,
		Mint:              current.Asset,
		Destination:       current.Destination,
		Gross:             gross,
		ExpiresAt:         current.ExpiresAt.Time,
	}
	verified, err := settlement.VerifyEvidence(l.cfg, expected, ev)
	if errors.Is(err, settlement.ErrUnresolvedMovement) {
		if l.append != nil {
			payload, marshalErr := json.Marshal(unresolvedEventPayload(current, ev, err.Error()))
			if marshalErr != nil {
				return current, fmt.Errorf("encode unresolved event: %w", marshalErr)
			}
			if _, appendErr := l.append(ctx, outbox.Event{
				AggregateType: AggregateType,
				AggregateID:   current.IntentID.String(),
				EventType:     UnresolvedEvent,
				Payload:       payload,
				MerchantID:    scope.MerchantID,
				KeyMode:       scope.KeyMode,
			}); appendErr != nil {
				return current, fmt.Errorf("append unresolved event: %w", appendErr)
			}
		}
		return current, fmt.Errorf("%w: %v", ErrUnresolved, err)
	}
	if err != nil {
		return current, err
	}

	sig := pgtype.Text{String: verified.Signature, Valid: true}

	if verified.Commitment == "confirmed" || current.Status == StatusRequiresPayment {
		if !ValidTransition(current.Status, StatusProcessing) {
			return current, fmt.Errorf("%w: cannot confirm intent in status %q", ErrInvalidTransition, current.Status)
		}
		updated, err := l.store.RecordPaymentConfirmation(ctx, paymentsdb.RecordPaymentConfirmationParams{
			IntentID:        current.IntentID,
			MerchantID:      current.MerchantID,
			KeyMode:         current.KeyMode,
			ExpectedVersion: current.Version,
			Signature:       sig,
			ExecutedAt:      pgtype.Timestamptz{Time: verified.ExecutedAt, Valid: true},
		})
		var pgErr *pgconn.PgError
		if errors.As(err, &pgErr) && pgErr.Code == "23505" && pgErr.ConstraintName == "intents_settlement_signature" {
			return current, ErrSignatureReused
		}
		if errors.Is(err, pgx.ErrNoRows) {
			return current, ErrInvalidTransition
		}
		if err != nil {
			return current, fmt.Errorf("record confirmation: %w", err)
		}
		current = updated

		if err := l.postConfirmationLedger(ctx, current, verified.Split); err != nil {
			return current, err
		}
		if err := l.appendIntentEvent(ctx, current, ProcessingEvent, verified.ExecutedAt); err != nil {
			return current, err
		}
	}

	if verified.Commitment == "finalized" {
		if !ValidTransition(current.Status, StatusSucceeded) {
			return current, fmt.Errorf("%w: cannot finalize intent in status %q", ErrInvalidTransition, current.Status)
		}
		updated, err := l.store.RecordPaymentFinality(ctx, paymentsdb.RecordPaymentFinalityParams{
			IntentID:        current.IntentID,
			MerchantID:      current.MerchantID,
			KeyMode:         current.KeyMode,
			ExpectedVersion: current.Version,
			Signature:       sig,
		})
		if errors.Is(err, pgx.ErrNoRows) {
			return current, ErrInvalidTransition
		}
		if err != nil {
			return current, fmt.Errorf("record finality: %w", err)
		}
		current = updated

		if err := l.postFinalityLedger(ctx, current, verified.Split); err != nil {
			return current, err
		}
		if err := l.appendIntentEvent(ctx, current, SucceededEvent, verified.ExecutedAt); err != nil {
			return current, err
		}
	}

	return current, nil
}

// Expire marks an unpaid intent expired once verifiedUnpaidThrough is at or
// past the intent's expiry timestamp, using optimistic locking.
func (l *Lifecycle) Expire(
	ctx context.Context,
	scope TenantScope,
	intentID pgtype.UUID,
	verifiedUnpaidThrough time.Time,
) (paymentsdb.PaymentsIntentsIntent, error) {
	current, err := l.store.GetStoredPaymentIntent(ctx, paymentsdb.GetStoredPaymentIntentParams{
		IntentID:   intentID,
		MerchantID: scope.MerchantID,
		KeyMode:    scope.KeyMode,
	})
	if errors.Is(err, pgx.ErrNoRows) {
		return paymentsdb.PaymentsIntentsIntent{}, ErrNotFound
	}
	if err != nil {
		return paymentsdb.PaymentsIntentsIntent{}, fmt.Errorf("read payment intent: %w", err)
	}
	if !ValidTransition(current.Status, StatusExpired) {
		return current, fmt.Errorf("%w: cannot expire intent in status %q", ErrInvalidTransition, current.Status)
	}
	if verifiedUnpaidThrough.Before(current.ExpiresAt.Time) {
		return current, fmt.Errorf("%w: verified_unpaid_through precedes expires_at", ErrInvalidTransition)
	}
	updated, err := l.store.ExpireStoredPaymentIntent(ctx, paymentsdb.ExpireStoredPaymentIntentParams{
		IntentID:              current.IntentID,
		MerchantID:            current.MerchantID,
		KeyMode:               current.KeyMode,
		ExpectedVersion:       current.Version,
		VerifiedUnpaidThrough: pgtype.Timestamptz{Time: verifiedUnpaidThrough, Valid: true},
	})
	if errors.Is(err, pgx.ErrNoRows) {
		return current, ErrInvalidTransition
	}
	if err != nil {
		return current, fmt.Errorf("expire payment intent: %w", err)
	}
	if err := l.appendIntentEvent(ctx, updated, ExpiredEvent, verifiedUnpaidThrough); err != nil {
		return updated, err
	}
	return updated, nil
}

func (l *Lifecycle) postConfirmationLedger(ctx context.Context, intent paymentsdb.PaymentsIntentsIntent, split settlement.FeeSplit) error {
	if l.post == nil {
		return nil
	}
	entries := []ledger.Entry{
		{Account: "payer_clearing", Mint: intent.Asset, Amount: "-" + strconv.FormatUint(split.Gross, 10)},
		{Account: "merchant_pending", Mint: intent.Asset, Amount: strconv.FormatUint(split.Net, 10)},
	}
	if split.Fee > 0 {
		entries = append(entries, ledger.Entry{
			Account: "fees",
			Mint:    intent.Asset,
			Amount:  strconv.FormatUint(split.Fee, 10),
		})
	}
	_, err := l.post(ctx, ledger.Reference{
		MerchantID: intent.MerchantID,
		Mode:       intent.KeyMode,
		Value:      "payment_intent:" + intent.IntentID.String() + ":confirmed",
	}, entries)
	if err != nil {
		return fmt.Errorf("post confirmation ledger batch: %w", err)
	}
	return nil
}

func (l *Lifecycle) postFinalityLedger(ctx context.Context, intent paymentsdb.PaymentsIntentsIntent, split settlement.FeeSplit) error {
	if l.post == nil {
		return nil
	}
	netStr := strconv.FormatUint(split.Net, 10)
	entries := []ledger.Entry{
		{Account: "merchant_pending", Mint: intent.Asset, Amount: "-" + netStr},
		{Account: "merchant_available", Mint: intent.Asset, Amount: netStr},
	}
	_, err := l.post(ctx, ledger.Reference{
		MerchantID: intent.MerchantID,
		Mode:       intent.KeyMode,
		Value:      "payment_intent:" + intent.IntentID.String() + ":finalized",
	}, entries)
	if err != nil {
		return fmt.Errorf("post finality ledger batch: %w", err)
	}
	return nil
}

func (l *Lifecycle) appendIntentEvent(ctx context.Context, stored paymentsdb.PaymentsIntentsIntent, eventType string, occurredAt time.Time) error {
	if l.append == nil {
		return nil
	}
	env := createdEvent(stored)
	env.OccurredAt = occurredAt.UTC().Format(time.RFC3339Nano)
	payload, err := json.Marshal(env)
	if err != nil {
		return fmt.Errorf("encode %s event: %w", eventType, err)
	}
	if _, err := l.append(ctx, outbox.Event{
		AggregateType: AggregateType,
		AggregateID:   stored.IntentID.String(),
		EventType:     eventType,
		Payload:       payload,
		MerchantID:    stored.MerchantID,
		KeyMode:       stored.KeyMode,
	}); err != nil {
		return fmt.Errorf("append %s event: %w", eventType, err)
	}
	return nil
}

type unresolvedPayload struct {
	Type       string `json:"type"`
	Version    int    `json:"version"`
	IntentID   string `json:"intent_id"`
	Revision   int64  `json:"revision"`
	Status     string `json:"status"`
	Signature  string `json:"signature"`
	ProgramID  string `json:"program_id"`
	Reference  string `json:"reference"`
	Reason     string `json:"reason"`
	OccurredAt string `json:"occurred_at"`
}

func unresolvedEventPayload(stored paymentsdb.PaymentsIntentsIntent, ev settlement.ChainEvidence, reason string) unresolvedPayload {
	return unresolvedPayload{
		Type:       UnresolvedEvent,
		Version:    1,
		IntentID:   stored.IntentID.String(),
		Revision:   stored.Version,
		Status:     stored.Status,
		Signature:  ev.Signature,
		ProgramID:  ev.ProgramID,
		Reference:  ev.Reference,
		Reason:     reason,
		OccurredAt: ev.ExecutedAt.UTC().Format(time.RFC3339Nano),
	}
}
