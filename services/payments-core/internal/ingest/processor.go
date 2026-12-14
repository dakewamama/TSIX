package ingest

import (
	"context"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"strconv"
	"time"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/intents"
	"github.com/dakewamama/TSIX/services/payments-core/internal/ledger"
	"github.com/dakewamama/TSIX/services/payments-core/internal/outbox"
	"github.com/dakewamama/TSIX/services/payments-core/internal/settlement"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgtype"
)

// Outcome describes how a chain delivery was handled.
type Outcome string

const (
	OutcomeApplied     Outcome = "applied"
	OutcomeDuplicate   Outcome = "duplicate"
	OutcomeBreakOpened Outcome = "break_opened"
	OutcomeUnresolved  Outcome = "unresolved"
)

// Result is returned by Processor after handling a delivery or disappearance.
type Result struct {
	Outcome    Outcome
	Commitment Commitment
	Key        DedupeKey
	Intent     paymentsdb.PaymentsIntentsIntent
	Break      *ReconciliationBreak
}

// DedupeRecord tracks the highest processed commitment and per-commitment
// payload digests for one (signature, instruction_index).
type DedupeRecord struct {
	Key              DedupeKey
	Highest          Commitment
	ConfirmedDigest  *[32]byte
	FinalizedDigest  *[32]byte
	ReversedDigest   *[32]byte
}

// DedupeStore persists commitment-aware deduplication state keyed on
// (signature, instruction_index).
type DedupeStore interface {
	Get(ctx context.Context, key DedupeKey) (DedupeRecord, bool, error)
	Record(ctx context.Context, key DedupeKey, commitment Commitment, digest [32]byte) error
}

// ReconciliationBreak is an append-only exception record opened when a
// previously confirmed signature disappears or an unmatched movement occurs.
type ReconciliationBreak struct {
	BreakID            string    `json:"break_id"`
	Kind               string    `json:"kind"`
	Status             string    `json:"status"`
	IntentID           string    `json:"intent_id"`
	MerchantID         string    `json:"merchant_id"`
	KeyMode            string    `json:"key_mode"`
	Network            string    `json:"network"`
	Mint               string    `json:"mint"`
	ExpectedAmount     string    `json:"expected_amount"`
	Signature          string    `json:"signature"`
	InstructionIndex   uint32    `json:"instruction_index"`
	ObservedSlot       uint64    `json:"observed_slot"`
	ReversalLedgerTxID int64     `json:"reversal_ledger_tx_id,omitempty"`
	Reason             string    `json:"reason"`
	OpenedAt           time.Time `json:"opened_at"`
}

// BreakStore persists reconciliation breaks.
type BreakStore interface {
	OpenBreak(ctx context.Context, brk ReconciliationBreak) (ReconciliationBreak, error)
}

// ResolvedIntent links an on-chain observation to a stored payment intent.
type ResolvedIntent struct {
	Scope             intents.TenantScope
	IntentID          pgtype.UUID
	MerchantAuthority string
}

// IntentResolver maps on-chain settlement anchors to payment intents.
type IntentResolver interface {
	ResolveByReference(ctx context.Context, network, reference string) (ResolvedIntent, error)
	ResolveBySignature(ctx context.Context, network, signature string) (ResolvedIntent, error)
}

// IntentReader reads a stored payment intent by tenant scope and ID.
type IntentReader interface {
	GetStoredPaymentIntent(context.Context, paymentsdb.GetStoredPaymentIntentParams) (paymentsdb.PaymentsIntentsIntent, error)
}

// SettlementObserver abstracts intents.Lifecycle.ObserveDirectSettlement.
type SettlementObserver interface {
	ObserveDirectSettlement(
		ctx context.Context,
		scope intents.TenantScope,
		intentID pgtype.UUID,
		merchantAuthority string,
		ev settlement.ChainEvidence,
	) (paymentsdb.PaymentsIntentsIntent, error)
}

// DisappearedSignature describes a previously confirmed signature that dropped
// out of the canonical chain before reaching finality.
type DisappearedSignature struct {
	Network          string
	Signature        string
	InstructionIndex uint32
	ObservedSlot     uint64
	Reference        string
	Reason           string
	DetectedAt       time.Time
}

// Processor coordinates chain event deduplication, commitment transitions, and
// fork-reversal reconciliation break opening.
type Processor struct {
	cfg       settlement.Config
	observer  SettlementObserver
	intents   IntentReader
	resolver  IntentResolver
	dedupe    DedupeStore
	breaks    BreakStore
	post      intents.LedgerPoster
	appendEvt intents.OutboxAppender
	now       func() time.Time
}

// NewProcessor constructs a chain event ingest Processor.
func NewProcessor(
	cfg settlement.Config,
	observer SettlementObserver,
	intentReader IntentReader,
	resolver IntentResolver,
	dedupe DedupeStore,
	breaks BreakStore,
	post intents.LedgerPoster,
	appendEvt intents.OutboxAppender,
) (*Processor, error) {
	if err := cfg.Validate(); err != nil {
		return nil, fmt.Errorf("invalid settlement config: %w", err)
	}
	if observer == nil || intentReader == nil || resolver == nil || dedupe == nil || breaks == nil {
		return nil, errors.New("ingest processor requires observer, intent reader, resolver, dedupe store, and break store")
	}
	return &Processor{
		cfg:       cfg,
		observer:  observer,
		intents:   intentReader,
		resolver:  resolver,
		dedupe:    dedupe,
		breaks:    breaks,
		post:      post,
		appendEvt: appendEvt,
		now:       time.Now,
	}, nil
}

// ProcessDelivery deduplicates on (signature, instruction_index), delegates
// confirmed/finalized deliveries to intents.Lifecycle.ObserveDirectSettlement,
// and opens a reconciliation break with a reversing ledger entry on fork reversal.
func (p *Processor) ProcessDelivery(ctx context.Context, d Delivery) (Result, error) {
	key := d.Key()
	existing, found, err := p.dedupe.Get(ctx, key)
	if err != nil {
		return Result{}, fmt.Errorf("read dedupe state: %w", err)
	}
	if found {
		if outcome, err := checkExistingDelivery(existing, d.Commitment, d.PayloadDigest); err != nil {
			return Result{Key: key, Commitment: d.Commitment}, err
		} else if outcome == OutcomeDuplicate {
			return Result{Outcome: OutcomeDuplicate, Commitment: d.Commitment, Key: key}, nil
		}
	}

	switch d.Commitment {
	case CommitmentConfirmed, CommitmentFinalized:
		return p.applySettlement(ctx, d)
	case CommitmentReversed:
		detectedAt := d.ExecutedAt
		if detectedAt.IsZero() {
			detectedAt = p.now().UTC()
		}
		return p.reverseConfirmed(ctx, DisappearedSignature{
			Network:          d.Network,
			Signature:        d.Signature,
			InstructionIndex: d.InstructionIndex,
			ObservedSlot:     d.Slot,
			Reference:        d.Reference,
			Reason:           d.Reason,
			DetectedAt:       detectedAt,
		}, d.PayloadDigest)
	default:
		return Result{}, fmt.Errorf("%w: unsupported commitment %q", ErrMalformedPayload, d.Commitment)
	}
}

// HandleDisappearedSignature handles a previously confirmed signature that
// disappeared before reaching finality (for example detected by an RPC status
// poller). It posts an append-only reversing ledger batch, opens a
// missing_on_chain reconciliation break, emits an outbox event, and leaves the
// intent in processing (never silently marking it failed).
func (p *Processor) HandleDisappearedSignature(ctx context.Context, req DisappearedSignature) (Result, error) {
	if req.Network != "solana-devnet" && req.Network != "solana-localnet" {
		return Result{}, fmt.Errorf("%w: unsupported network %q", ErrMalformedPayload, req.Network)
	}
	if _, err := settlement.DecodeSignature(req.Signature); err != nil {
		return Result{}, fmt.Errorf("%w: invalid signature: %v", ErrMalformedPayload, err)
	}
	if req.DetectedAt.IsZero() {
		req.DetectedAt = p.now().UTC()
	}
	key := DedupeKey{Signature: req.Signature, InstructionIndex: req.InstructionIndex}
	digest := reversalDigest(req)

	existing, found, err := p.dedupe.Get(ctx, key)
	if err != nil {
		return Result{}, fmt.Errorf("read dedupe state: %w", err)
	}
	if found {
		if existing.Highest == CommitmentReversed {
			return Result{Outcome: OutcomeDuplicate, Commitment: CommitmentReversed, Key: key}, nil
		}
		if existing.Highest == CommitmentFinalized {
			return Result{Key: key, Commitment: CommitmentReversed}, ErrAlreadyFinalized
		}
	}
	return p.reverseConfirmed(ctx, req, digest)
}

func (p *Processor) applySettlement(ctx context.Context, d Delivery) (Result, error) {
	key := d.Key()
	resolved, err := p.resolver.ResolveByReference(ctx, d.Network, d.Reference)
	if err != nil {
		return Result{}, err
	}

	updated, err := p.observer.ObserveDirectSettlement(
		ctx,
		resolved.Scope,
		resolved.IntentID,
		resolved.MerchantAuthority,
		d.ChainEvidence(),
	)
	if errors.Is(err, intents.ErrUnresolved) {
		amountStr, _ := intents.Amount(updated)
		opened, breakErr := p.breaks.OpenBreak(ctx, ReconciliationBreak{
			BreakID:          fmt.Sprintf("brk:%s:%d:unresolved", d.Signature, d.InstructionIndex),
			Kind:             BreakKindUnexpectedOnChain,
			Status:           BreakStatusOpen,
			IntentID:         updated.IntentID.String(),
			MerchantID:       updated.MerchantID,
			KeyMode:          updated.KeyMode,
			Network:          d.Network,
			Mint:             updated.Asset,
			ExpectedAmount:   amountStr,
			Signature:        d.Signature,
			InstructionIndex: d.InstructionIndex,
			ObservedSlot:     d.Slot,
			Reason:           err.Error(),
			OpenedAt:         p.now().UTC(),
		})
		if breakErr != nil {
			return Result{}, fmt.Errorf("open unresolved break: %w", breakErr)
		}
		if recErr := p.dedupe.Record(ctx, key, d.Commitment, d.PayloadDigest); recErr != nil {
			return Result{}, fmt.Errorf("record unresolved dedupe: %w", recErr)
		}
		return Result{
			Outcome:    OutcomeUnresolved,
			Commitment: d.Commitment,
			Key:        key,
			Intent:     updated,
			Break:      &opened,
		}, err
	}
	if err != nil {
		return Result{}, err
	}

	if err := p.dedupe.Record(ctx, key, d.Commitment, d.PayloadDigest); err != nil {
		return Result{}, fmt.Errorf("record dedupe state: %w", err)
	}
	return Result{
		Outcome:    OutcomeApplied,
		Commitment: d.Commitment,
		Key:        key,
		Intent:     updated,
	}, nil
}

func (p *Processor) reverseConfirmed(ctx context.Context, req DisappearedSignature, digest [32]byte) (Result, error) {
	key := DedupeKey{Signature: req.Signature, InstructionIndex: req.InstructionIndex}

	resolved, err := p.resolver.ResolveBySignature(ctx, req.Network, req.Signature)
	if errors.Is(err, intents.ErrNotFound) && req.Reference != "" {
		resolved, err = p.resolver.ResolveByReference(ctx, req.Network, req.Reference)
	}
	if err != nil {
		return Result{}, err
	}

	current, err := p.intents.GetStoredPaymentIntent(ctx, paymentsdb.GetStoredPaymentIntentParams{
		IntentID:   resolved.IntentID,
		MerchantID: resolved.Scope.MerchantID,
		KeyMode:    resolved.Scope.KeyMode,
	})
	if errors.Is(err, pgx.ErrNoRows) {
		return Result{}, intents.ErrNotFound
	}
	if err != nil {
		return Result{}, fmt.Errorf("read payment intent for reversal: %w", err)
	}
	if current.Status == intents.StatusSucceeded {
		return Result{Key: key, Commitment: CommitmentReversed, Intent: current}, ErrAlreadyFinalized
	}
	if current.Status != intents.StatusProcessing || !current.SettlementSignature.Valid || current.SettlementSignature.String != req.Signature {
		return Result{Key: key, Commitment: CommitmentReversed, Intent: current}, fmt.Errorf(
			"%w: cannot reverse signature %q for intent in status %q",
			intents.ErrInvalidTransition, req.Signature, current.Status,
		)
	}

	amountStr, err := intents.Amount(current)
	if err != nil {
		return Result{}, err
	}
	gross, err := intents.ParseAmount(amountStr)
	if err != nil {
		return Result{}, err
	}
	split, err := settlement.ComputeFeeSplit(gross, p.cfg.FeeBps)
	if err != nil {
		return Result{}, err
	}

	var reversalTxID int64
	if p.post != nil {
		entries := []ledger.Entry{
			{Account: "payer_clearing", Mint: current.Asset, Amount: strconv.FormatUint(split.Gross, 10)},
			{Account: "merchant_pending", Mint: current.Asset, Amount: "-" + strconv.FormatUint(split.Net, 10)},
		}
		if split.Fee > 0 {
			entries = append(entries, ledger.Entry{
				Account: "fees",
				Mint:    current.Asset,
				Amount:  "-" + strconv.FormatUint(split.Fee, 10),
			})
		}
		reversalTxID, err = p.post(ctx, ledger.Reference{
			MerchantID: current.MerchantID,
			Mode:       current.KeyMode,
			Value:      "payment_intent:" + current.IntentID.String() + ":reversal:" + req.Signature,
		}, entries)
		if err != nil {
			return Result{}, fmt.Errorf("post reversal ledger batch: %w", err)
		}
	}

	reason := req.Reason
	if reason == "" {
		reason = "confirmed signature disappeared before finality"
	}
	opened, err := p.breaks.OpenBreak(ctx, ReconciliationBreak{
		BreakID:            fmt.Sprintf("brk:%s:%d:missing_on_chain", req.Signature, req.InstructionIndex),
		Kind:               BreakKindMissingOnChain,
		Status:             BreakStatusOpen,
		IntentID:           current.IntentID.String(),
		MerchantID:         current.MerchantID,
		KeyMode:            current.KeyMode,
		Network:            current.Network,
		Mint:               current.Asset,
		ExpectedAmount:     strconv.FormatUint(split.Gross, 10),
		Signature:          req.Signature,
		InstructionIndex:   req.InstructionIndex,
		ObservedSlot:       req.ObservedSlot,
		ReversalLedgerTxID: reversalTxID,
		Reason:             reason,
		OpenedAt:           req.DetectedAt.UTC(),
	})
	if err != nil {
		return Result{}, fmt.Errorf("open reconciliation break: %w", err)
	}

	if p.appendEvt != nil {
		payload, err := json.Marshal(opened)
		if err != nil {
			return Result{}, fmt.Errorf("encode break event: %w", err)
		}
		if _, err := p.appendEvt(ctx, outbox.Event{
			AggregateType: intents.AggregateType,
			AggregateID:   current.IntentID.String(),
			EventType:     BreakOpenedEvent,
			Payload:       payload,
			MerchantID:    current.MerchantID,
			KeyMode:       current.KeyMode,
		}); err != nil {
			return Result{}, fmt.Errorf("append break event: %w", err)
		}
	}

	if err := p.dedupe.Record(ctx, key, CommitmentReversed, digest); err != nil {
		return Result{}, fmt.Errorf("record reversal dedupe: %w", err)
	}

	return Result{
		Outcome:    OutcomeBreakOpened,
		Commitment: CommitmentReversed,
		Key:        key,
		Intent:     current,
		Break:      &opened,
	}, nil
}

func checkExistingDelivery(existing DedupeRecord, incoming Commitment, digest [32]byte) (Outcome, error) {
	switch incoming {
	case CommitmentConfirmed:
		if existing.ConfirmedDigest != nil {
			if *existing.ConfirmedDigest != digest {
				return "", ErrPayloadConflict
			}
			return OutcomeDuplicate, nil
		}
		if existing.Highest == CommitmentFinalized || existing.Highest == CommitmentReversed {
			return OutcomeDuplicate, nil
		}
	case CommitmentFinalized:
		if existing.FinalizedDigest != nil {
			if *existing.FinalizedDigest != digest {
				return "", ErrPayloadConflict
			}
			return OutcomeDuplicate, nil
		}
		if existing.Highest == CommitmentReversed {
			return "", ErrBreakOpen
		}
	case CommitmentReversed:
		if existing.ReversedDigest != nil {
			if *existing.ReversedDigest != digest {
				return "", ErrPayloadConflict
			}
			return OutcomeDuplicate, nil
		}
		if existing.Highest == CommitmentFinalized {
			return "", ErrAlreadyFinalized
		}
	}
	return "", nil
}

func reversalDigest(req DisappearedSignature) [32]byte {
	raw := fmt.Sprintf("reversed|%s|%s|%d|%d", req.Network, req.Signature, req.InstructionIndex, req.ObservedSlot)
	return sha256.Sum256([]byte(raw))
}
