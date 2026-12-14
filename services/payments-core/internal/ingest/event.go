// Package ingest handles signed chain-indexer deliveries, commitment-aware
// deduplication on (signature, instruction_index), settlement progression, and
// fork-reversal reconciliation breaks.
package ingest

import (
	"bytes"
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"regexp"
	"strconv"
	"strings"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/internal/settlement"
)

const (
	CommitmentConfirmed Commitment = "confirmed"
	CommitmentFinalized Commitment = "finalized"
	CommitmentReversed  Commitment = "reversed"

	EventTypePaymentExecuted   = "payment_executed"
	EventTypeSignatureReversed = "signature_reversed"

	BreakKindMissingOnChain    = "missing_on_chain"
	BreakKindUnexpectedOnChain = "unexpected_on_chain"
	BreakStatusOpen            = "open"
	BreakOpenedEvent           = "reconciliation.break_opened"
)

var (
	ErrMalformedPayload = errors.New("malformed chain event payload")
	ErrPayloadConflict  = errors.New("conflicting payload for previously ingested chain event")
	ErrBreakOpen        = errors.New("reconciliation break is open for this signature")
	ErrAlreadyFinalized = errors.New("signature is already finalized and cannot be reversed")

	deliveryIDPattern = regexp.MustCompile(`^[a-f0-9]{64}-(confirmed|finalized|reversed)$`)
	uint64Pattern     = regexp.MustCompile(`^(0|[1-9][0-9]{0,19})$`)
)

// Commitment is the Solana finality stage reported by chain-indexer.
type Commitment string

// Valid reports whether c is a recognized ingest commitment state.
func (c Commitment) Valid() bool {
	return c == CommitmentConfirmed || c == CommitmentFinalized || c == CommitmentReversed
}

// DedupeKey uniquely identifies an observed on-chain instruction occurrence.
type DedupeKey struct {
	Signature        string
	InstructionIndex uint32
}

// Source identifies where inside a Solana transaction an event originated.
type Source struct {
	Kind             string  `json:"kind"`
	InstructionIndex *uint32 `json:"instruction_index,omitempty"`
	InnerIndex       *uint32 `json:"inner_index,omitempty"`
	LogIndex         *uint32 `json:"log_index,omitempty"`
}

// EventData carries the payload fields for a direct settlement or fork reversal.
type EventData struct {
	IntentPDA      string `json:"intent_pda,omitempty"`
	MerchantPDA    string `json:"merchant_pda,omitempty"`
	Mint           string `json:"mint,omitempty"`
	Destination    string `json:"destination,omitempty"`
	Treasury       string `json:"treasury,omitempty"`
	Reference      string `json:"reference,omitempty"`
	MerchantAmount string `json:"merchant_amount,omitempty"`
	TreasuryAmount string `json:"treasury_amount,omitempty"`
	ExecutedAt     string `json:"executed_at,omitempty"`
	Reason         string `json:"reason,omitempty"`
}

// WireEvent is the JSON representation of the inner event object.
type WireEvent struct {
	Type      string    `json:"type"`
	Version   int       `json:"version"`
	Network   string    `json:"network"`
	Program   string    `json:"program,omitempty"`
	Signature string    `json:"signature"`
	Slot      string    `json:"slot"`
	Source    Source    `json:"source"`
	Data      EventData `json:"data"`
}

// WireDelivery is the IX-02 signed webhook envelope sent by chain-indexer.
type WireDelivery struct {
	Commitment Commitment `json:"commitment"`
	Event      WireEvent  `json:"event"`
}

// Delivery is a validated, parsed chain-indexer delivery ready for ingestion.
type Delivery struct {
	WebhookID        string
	Commitment       Commitment
	EventType        string
	Network          string
	ProgramID        string
	Signature        string
	Slot             uint64
	InstructionIndex uint32
	InnerIndex       uint32
	IntentPDA        string
	MerchantPDA      string
	Mint             string
	Destination      string
	Treasury         string
	Reference        string
	MerchantAmount   uint64
	TreasuryAmount   uint64
	ExecutedAt       time.Time
	Reason           string
	PayloadDigest    [32]byte
}

// Key returns the (signature, instruction_index) deduplication key.
func (d Delivery) Key() DedupeKey {
	return DedupeKey{
		Signature:        d.Signature,
		InstructionIndex: d.InstructionIndex,
	}
}

// ChainEvidence converts a confirmed or finalized delivery into direct-rail
// settlement evidence for intents.Lifecycle.ObserveDirectSettlement.
func (d Delivery) ChainEvidence() settlement.ChainEvidence {
	return settlement.ChainEvidence{
		Network:        d.Network,
		Commitment:     string(d.Commitment),
		Signature:      d.Signature,
		ProgramID:      d.ProgramID,
		IntentPDA:      d.IntentPDA,
		MerchantPDA:    d.MerchantPDA,
		Mint:           d.Mint,
		Destination:    d.Destination,
		Treasury:       d.Treasury,
		Reference:      d.Reference,
		MerchantAmount: d.MerchantAmount,
		TreasuryAmount: d.TreasuryAmount,
		ExecutedAt:     d.ExecutedAt,
	}
}

// ParseDelivery strictly decodes and validates an IX-02 chain event delivery.
// Unknown JSON fields, trailing tokens, float amounts, mainnet networks, or
// mismatched webhook IDs are rejected fail-closed.
func ParseDelivery(webhookID string, body []byte) (Delivery, error) {
	if webhookID != "" && !deliveryIDPattern.MatchString(webhookID) {
		return Delivery{}, fmt.Errorf("%w: invalid webhook id", ErrMalformedPayload)
	}
	var wire WireDelivery
	dec := json.NewDecoder(bytes.NewReader(body))
	dec.DisallowUnknownFields()
	if err := dec.Decode(&wire); err != nil {
		return Delivery{}, fmt.Errorf("%w: %v", ErrMalformedPayload, err)
	}
	if err := dec.Decode(&struct{}{}); !errors.Is(err, io.EOF) {
		return Delivery{}, fmt.Errorf("%w: trailing data after JSON body", ErrMalformedPayload)
	}

	if !wire.Commitment.Valid() {
		return Delivery{}, fmt.Errorf("%w: unsupported commitment %q", ErrMalformedPayload, wire.Commitment)
	}
	if webhookID != "" && !strings.HasSuffix(webhookID, "-"+string(wire.Commitment)) {
		return Delivery{}, fmt.Errorf("%w: webhook id commitment suffix mismatch", ErrMalformedPayload)
	}
	if wire.Event.Version != 1 {
		return Delivery{}, fmt.Errorf("%w: unsupported event version %d", ErrMalformedPayload, wire.Event.Version)
	}
	if wire.Event.Network != "solana-devnet" && wire.Event.Network != "solana-localnet" {
		return Delivery{}, fmt.Errorf("%w: unsupported network %q", ErrMalformedPayload, wire.Event.Network)
	}
	if _, err := settlement.DecodeSignature(wire.Event.Signature); err != nil {
		return Delivery{}, fmt.Errorf("%w: invalid signature: %v", ErrMalformedPayload, err)
	}
	slot, err := parseUint64String(wire.Event.Slot)
	if err != nil {
		return Delivery{}, fmt.Errorf("%w: invalid slot: %v", ErrMalformedPayload, err)
	}
	ixIndex, innerIndex, err := parseSource(wire.Event.Source)
	if err != nil {
		return Delivery{}, fmt.Errorf("%w: %v", ErrMalformedPayload, err)
	}

	out := Delivery{
		WebhookID:        webhookID,
		Commitment:       wire.Commitment,
		EventType:        wire.Event.Type,
		Network:          wire.Event.Network,
		ProgramID:        wire.Event.Program,
		Signature:        wire.Event.Signature,
		Slot:             slot,
		InstructionIndex: ixIndex,
		InnerIndex:       innerIndex,
		IntentPDA:        wire.Event.Data.IntentPDA,
		MerchantPDA:      wire.Event.Data.MerchantPDA,
		Mint:             wire.Event.Data.Mint,
		Destination:      wire.Event.Data.Destination,
		Treasury:         wire.Event.Data.Treasury,
		Reference:        wire.Event.Data.Reference,
		Reason:           wire.Event.Data.Reason,
		PayloadDigest:    sha256.Sum256(body),
	}

	switch wire.Commitment {
	case CommitmentConfirmed, CommitmentFinalized:
		if wire.Event.Type != EventTypePaymentExecuted {
			return Delivery{}, fmt.Errorf("%w: unsupported event type %q for commitment %q", ErrMalformedPayload, wire.Event.Type, wire.Commitment)
		}
		if _, err := settlement.DecodePubkey(wire.Event.Program); err != nil {
			return Delivery{}, fmt.Errorf("%w: invalid program: %v", ErrMalformedPayload, err)
		}
		if _, err := settlement.DecodePubkey(wire.Event.Data.Reference); err != nil {
			return Delivery{}, fmt.Errorf("%w: invalid reference: %v", ErrMalformedPayload, err)
		}
		merchantAmt, err := parseUint64String(wire.Event.Data.MerchantAmount)
		if err != nil {
			return Delivery{}, fmt.Errorf("%w: invalid merchant_amount: %v", ErrMalformedPayload, err)
		}
		treasuryAmt, err := parseUint64String(wire.Event.Data.TreasuryAmount)
		if err != nil {
			return Delivery{}, fmt.Errorf("%w: invalid treasury_amount: %v", ErrMalformedPayload, err)
		}
		executedAt, err := time.Parse(time.RFC3339Nano, wire.Event.Data.ExecutedAt)
		if err != nil {
			return Delivery{}, fmt.Errorf("%w: invalid executed_at: %v", ErrMalformedPayload, err)
		}
		out.MerchantAmount = merchantAmt
		out.TreasuryAmount = treasuryAmt
		out.ExecutedAt = executedAt.UTC()
	case CommitmentReversed:
		if wire.Event.Type != EventTypeSignatureReversed && wire.Event.Type != EventTypePaymentExecuted {
			return Delivery{}, fmt.Errorf("%w: unsupported event type %q for reversal", ErrMalformedPayload, wire.Event.Type)
		}
		if wire.Event.Data.ExecutedAt != "" {
			t, err := time.Parse(time.RFC3339Nano, wire.Event.Data.ExecutedAt)
			if err != nil {
				return Delivery{}, fmt.Errorf("%w: invalid executed_at: %v", ErrMalformedPayload, err)
			}
			out.ExecutedAt = t.UTC()
		}
	}

	return out, nil
}

func parseSource(src Source) (uint32, uint32, error) {
	switch src.Kind {
	case "inner_instruction":
		if src.InstructionIndex == nil || src.InnerIndex == nil || src.LogIndex != nil {
			return 0, 0, errors.New("inner_instruction source requires instruction_index and inner_index")
		}
		return *src.InstructionIndex, *src.InnerIndex, nil
	case "log":
		if src.LogIndex == nil || src.InstructionIndex != nil || src.InnerIndex != nil {
			return 0, 0, errors.New("log source requires log_index only")
		}
		return *src.LogIndex, 0, nil
	default:
		return 0, 0, fmt.Errorf("unsupported source kind %q", src.Kind)
	}
}

func parseUint64String(raw string) (uint64, error) {
	if !uint64Pattern.MatchString(raw) {
		return 0, fmt.Errorf("expected canonical unsigned integer string, got %q", raw)
	}
	return strconv.ParseUint(raw, 10, 64)
}
