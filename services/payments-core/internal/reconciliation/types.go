// Package reconciliation implements three-way settlement reconciliation across
// the internal ledger, authoritative on-chain receipts, and external ramp
// provider statements, together with an append-only exception queue.
package reconciliation

import (
	"errors"
	"time"
)

// BreakKind classifies a deterministic reconciliation mismatch.
type BreakKind string

const (
	BreakMissingOnChain        BreakKind = "missing_on_chain"
	BreakMissingInLedger       BreakKind = "missing_in_ledger"
	BreakAmountMismatch        BreakKind = "amount_mismatch"
	BreakMintOrNetworkMismatch BreakKind = "mint_or_network_mismatch"
	BreakDuplicateSettlement   BreakKind = "duplicate_settlement"
	BreakProviderUnmatched     BreakKind = "provider_unmatched"
)

// Valid reports whether k is a recognized reconciliation break kind.
func (k BreakKind) Valid() bool {
	switch k {
	case BreakMissingOnChain,
		BreakMissingInLedger,
		BreakAmountMismatch,
		BreakMintOrNetworkMismatch,
		BreakDuplicateSettlement,
		BreakProviderUnmatched:
		return true
	default:
		return false
	}
}

// BreakStatus tracks the explicit lifecycle of an exception in the queue.
type BreakStatus string

const (
	StatusOpen          BreakStatus = "open"
	StatusInvestigating BreakStatus = "investigating"
	StatusResolved      BreakStatus = "resolved"
)

// Valid reports whether s is a recognized break lifecycle status.
func (s BreakStatus) Valid() bool {
	return s == StatusOpen || s == StatusInvestigating || s == StatusResolved
}

const (
	CommitmentProcessed = "processed"
	CommitmentConfirmed = "confirmed"
	CommitmentFinalized = "finalized"
	CommitmentReversed  = "reversed"

	LedgerStatusSettled    = "settled"
	LedgerStatusSucceeded  = "succeeded"
	LedgerStatusProcessing = "processing"
	LedgerStatusFailed     = "failed"
	LedgerStatusExpired    = "expired"

	ProviderStatusSettled   = "settled"
	ProviderStatusSucceeded = "succeeded"
	ProviderStatusCompleted = "completed"
	ProviderStatusFailed    = "failed"
	ProviderStatusReversed  = "reversed"
	ProviderStatusCancelled = "cancelled"
)

var (
	ErrBreakNotFound      = errors.New("reconciliation break not found")
	ErrInvalidTransition  = errors.New("invalid reconciliation break status transition")
	ErrResolutionRequired = errors.New("operator actor, resolution reason, and evidence reference are required")
	ErrInvalidInput       = errors.New("invalid reconciliation input")
)

// LedgerRecord is an internal ledger settlement record for a payment intent.
// Amount is in integer base units for Mint on Network.
type LedgerRecord struct {
	IntentID  string `json:"intent_id"`
	Signature string `json:"signature"`
	Mint      string `json:"mint"`
	Network   string `json:"network"`
	Amount    uint64 `json:"amount"`
	Status    string `json:"status"`
}

// ChainReceipt is an authoritative on-chain settlement observation.
// Amount is in integer base units for Mint on Network.
type ChainReceipt struct {
	Signature  string `json:"signature"`
	IntentID   string `json:"intent_id"`
	Mint       string `json:"mint"`
	Network    string `json:"network"`
	Amount     uint64 `json:"amount"`
	Commitment string `json:"commitment"`
}

// ProviderRecord is an external ramp or provider settlement statement row.
// Amount is in integer base units for Mint on Network.
type ProviderRecord struct {
	ExternalID string `json:"external_id"`
	IntentID   string `json:"intent_id"`
	Mint       string `json:"mint"`
	Network    string `json:"network"`
	Amount     uint64 `json:"amount"`
	Status     string `json:"status"`
}

// Evidence preserves the original immutable source records observed when a
// break was opened.
type Evidence struct {
	Ledger        *LedgerRecord   `json:"ledger,omitempty"`
	ChainReceipts []ChainReceipt  `json:"chain_receipts,omitempty"`
	Provider      *ProviderRecord `json:"provider,omitempty"`
	Detail        string          `json:"detail,omitempty"`
}

// Resolution records the explicit operator closure of an exception.
type Resolution struct {
	Actor       string    `json:"actor"`
	Reason      string    `json:"reason"`
	EvidenceRef string    `json:"evidence_ref"`
	ResolvedAt  time.Time `json:"resolved_at"`
}

// AuditEntry is an append-only record of a status transition on an exception.
type AuditEntry struct {
	FromStatus  BreakStatus `json:"from_status,omitempty"`
	ToStatus    BreakStatus `json:"to_status"`
	Actor       string      `json:"actor"`
	Reason      string      `json:"reason"`
	EvidenceRef string      `json:"evidence_ref,omitempty"`
	Timestamp   time.Time   `json:"timestamp"`
}

// Exception is an append-only reconciliation break entry.
type Exception struct {
	ID             string       `json:"id"`
	DedupeKey      string       `json:"dedupe_key"`
	Kind           BreakKind    `json:"kind"`
	Status         BreakStatus  `json:"status"`
	IntentID       string       `json:"intent_id,omitempty"`
	Signature      string       `json:"signature,omitempty"`
	ExternalID     string       `json:"external_id,omitempty"`
	Mint           string       `json:"mint,omitempty"`
	Network        string       `json:"network,omitempty"`
	ExpectedAmount uint64       `json:"expected_amount,omitempty"`
	ObservedAmount uint64       `json:"observed_amount,omitempty"`
	Summary        string       `json:"summary"`
	Evidence       Evidence     `json:"evidence"`
	OpenedAt       time.Time    `json:"opened_at"`
	UpdatedAt      time.Time    `json:"updated_at"`
	LastSeenAt     time.Time    `json:"last_seen_at"`
	Occurrences    int          `json:"occurrences"`
	Resolution     *Resolution  `json:"resolution,omitempty"`
	History        []AuditEntry `json:"history"`
}

// QueueFilter scopes ExceptionQueue.List queries.
type QueueFilter struct {
	Status   BreakStatus
	Kind     BreakKind
	IntentID string
}

// QueueSummary aggregates counts across all entries in an ExceptionQueue.
type QueueSummary struct {
	Total          int                 `json:"total"`
	CountsByStatus map[BreakStatus]int `json:"counts_by_status"`
	CountsByKind   map[BreakKind]int   `json:"counts_by_kind"`
	OpenByKind     map[BreakKind]int   `json:"open_by_kind"`
}

// Report summarizes one execution of Engine.Reconcile.
type Report struct {
	RunAt             time.Time           `json:"run_at"`
	LedgerCount       int                 `json:"ledger_count"`
	ChainCount        int                 `json:"chain_count"`
	ProviderCount     int                 `json:"provider_count"`
	MatchedCount      int                 `json:"matched_count"`
	OpenedCount       int                 `json:"opened_count"`
	DeduplicatedCount int                 `json:"deduplicated_count"`
	Breaks            []Exception         `json:"breaks"`
	CountsByKind      map[BreakKind]int   `json:"counts_by_kind"`
	CountsByStatus    map[BreakStatus]int `json:"counts_by_status"`
}
