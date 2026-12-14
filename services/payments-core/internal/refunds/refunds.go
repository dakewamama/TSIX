// Package refunds implements full and partial payment intent refunds with
// idempotency enforcement, append-only double-entry ledger batches, and
// policy-restricted transaction signing and submission.
package refunds

import (
	"context"
	"crypto/rand"
	"errors"
	"fmt"
	"math/big"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/internal/intents"
	"github.com/dakewamama/TSIX/services/payments-core/internal/ledger"
	"github.com/dakewamama/TSIX/services/payments-core/internal/signer"
)

const (
	StatusPending    = "pending"
	StatusSubmitted  = "submitted"
	StatusSucceeded  = "succeeded"
	StatusFailed     = "failed"
	StatusUnresolved = "unresolved"

	AccountMerchantAvailable = "merchant_available"
	AccountRefundClearing    = "refund_clearing"
	AccountPayerClearing     = "payer_clearing"
)

var (
	ErrInvalidConfig       = errors.New("refunds: invalid service configuration")
	ErrIntentNotFound      = errors.New("refunds: payment intent not found")
	ErrIntentNotRefundable = errors.New("refunds: payment intent is not in succeeded status")
	ErrInvalidRequest      = errors.New("refunds: invalid refund request")
	ErrInvalidAmount       = errors.New("refunds: refund amount must be positive")
	ErrExceedsRefundable   = errors.New("refunds: refund amount exceeds remaining refundable amount")
	ErrIdempotencyRequired = errors.New("refunds: idempotency key is required")
	ErrIdempotencyConflict = errors.New("refunds: idempotency key reused with different parameters")
	ErrRefundNotFound      = errors.New("refunds: refund not found")
	ErrInvalidTransition   = errors.New("refunds: invalid refund state transition")
	ErrUnresolved          = errors.New("refunds: refund outcome is unresolved; retry blocked until reconciled")
	ErrSubmitRejected      = errors.New("refunds: refund submission rejected before landing")
	ErrUnbalancedLedger    = errors.New("refunds: ledger entries do not balance to zero per mint")
)

// ValidTransition reports whether a refund may move from one lifecycle state
// to another. An unresolved refund may only be resolved via explicit finality
// or verified failure reconciliation, never re-entered into pending or submitted.
func ValidTransition(from, to string) bool {
	switch from {
	case StatusPending:
		return to == StatusSubmitted || to == StatusSucceeded || to == StatusFailed || to == StatusUnresolved
	case StatusSubmitted:
		return to == StatusSucceeded || to == StatusFailed || to == StatusUnresolved
	case StatusUnresolved:
		return to == StatusSucceeded || to == StatusFailed
	}
	return false
}

// PaymentIntent is the read-only snapshot of a payment intent needed to
// validate and execute a refund across bounded contexts.
type PaymentIntent struct {
	ID          string
	MerchantID  string
	KeyMode     string
	Status      string
	Amount      uint64
	Mint        string
	Network     string
	PayerWallet string
}

// Refund represents a single full or partial refund against a succeeded
// payment intent. Amounts are integer token base units bound to Mint.
type Refund struct {
	ID             string
	IntentID       string
	MerchantID     string
	KeyMode        string
	IdempotencyKey string
	Amount         uint64
	Mint           string
	Network        string
	Destination    string
	Reason         string
	Status         string
	Signature      string
	ActivityID     string
	FailureReason  string
	Version        int64
	CreatedAt      time.Time
	UpdatedAt      time.Time
}

// CreateRequest captures the caller-supplied parameters to initiate a refund.
type CreateRequest struct {
	MerchantID     string
	KeyMode        string
	IntentID       string
	IdempotencyKey string
	Amount         uint64
	Destination    string
	Reason         string
}

// SubmitResult describes the outcome of broadcasting a signed refund
// transaction to the network.
type SubmitResult struct {
	Signature string
	Finalized bool
}

// IntentReader loads payment intent snapshots scoped by tenant.
type IntentReader interface {
	GetIntent(ctx context.Context, merchantID, keyMode, intentID string) (PaymentIntent, error)
}

// Store persists refunds with idempotency lookup, cumulative active-refund
// aggregation, and optimistic version checks.
type Store interface {
	GetByID(ctx context.Context, refundID string) (Refund, error)
	GetByIdempotencyKey(ctx context.Context, merchantID, keyMode, idempotencyKey string) (Refund, error)
	SumActiveRefunded(ctx context.Context, merchantID, keyMode, intentID string) (uint64, error)
	ListByIntent(ctx context.Context, merchantID, keyMode, intentID string) ([]Refund, error)
	Create(ctx context.Context, refund Refund) error
	Update(ctx context.Context, refund Refund, expectedVersion int64) (Refund, error)
}

// LedgerPoster posts an append-only balanced double-entry ledger batch.
type LedgerPoster func(ctx context.Context, ref ledger.Reference, entries []ledger.Entry) (int64, error)

// TxBuilder constructs an unsigned Solana wire transaction for a refund.
type TxBuilder interface {
	BuildRefundTransaction(ctx context.Context, refund Refund) ([]byte, error)
}

// Submitter broadcasts a signed refund transaction to Solana.
type Submitter interface {
	Submit(ctx context.Context, refund Refund, signed signer.SignedTransaction) (SubmitResult, error)
}

// Config configures a refund Service.
type Config struct {
	Intents   IntentReader
	Store     Store
	Post      LedgerPoster
	TxBuilder TxBuilder
	Signer    signer.Signer
	Submitter Submitter
	Now       func() time.Time
	NewID     func() (string, error)
}

// Service coordinates refund validation, idempotency, double-entry ledger
// postings, policy-restricted signing, submission, and reconciliation.
type Service struct {
	intents   IntentReader
	store     Store
	post      LedgerPoster
	txBuilder TxBuilder
	signer    signer.Signer
	submitter Submitter
	now       func() time.Time
	newID     func() (string, error)
	initMu    sync.Mutex
}

// NewService constructs a refund Service from explicit collaborators.
func NewService(cfg Config) (*Service, error) {
	if cfg.Intents == nil {
		return nil, fmt.Errorf("%w: intent reader is required", ErrInvalidConfig)
	}
	if cfg.Store == nil {
		return nil, fmt.Errorf("%w: refund store is required", ErrInvalidConfig)
	}
	nowFn := cfg.Now
	if nowFn == nil {
		nowFn = func() time.Time { return time.Now().UTC() }
	}
	idFn := cfg.NewID
	if idFn == nil {
		idFn = newUUIDv4
	}
	return &Service{
		intents:   cfg.Intents,
		store:     cfg.Store,
		post:      cfg.Post,
		txBuilder: cfg.TxBuilder,
		signer:    cfg.Signer,
		submitter: cfg.Submitter,
		now:       nowFn,
		newID:     idFn,
	}, nil
}

// Initiate validates a refund request, enforces idempotency and cumulative
// refundable bounds on a succeeded intent, persists the pending refund, and
// posts the initiation double-entry ledger batch.
func (s *Service) Initiate(ctx context.Context, req CreateRequest) (Refund, error) {
	req.MerchantID = strings.TrimSpace(req.MerchantID)
	req.KeyMode = strings.TrimSpace(req.KeyMode)
	req.IntentID = strings.TrimSpace(req.IntentID)
	req.IdempotencyKey = strings.TrimSpace(req.IdempotencyKey)
	req.Destination = strings.TrimSpace(req.Destination)
	req.Reason = strings.TrimSpace(req.Reason)

	if req.IdempotencyKey == "" {
		return Refund{}, ErrIdempotencyRequired
	}
	if req.MerchantID == "" || req.KeyMode == "" || req.IntentID == "" {
		return Refund{}, fmt.Errorf("%w: merchant_id, key_mode, and intent_id are required", ErrInvalidRequest)
	}
	if req.Amount == 0 {
		return Refund{}, ErrInvalidAmount
	}

	s.initMu.Lock()
	defer s.initMu.Unlock()

	existing, err := s.store.GetByIdempotencyKey(ctx, req.MerchantID, req.KeyMode, req.IdempotencyKey)
	if err == nil {
		dest := req.Destination
		if dest == "" {
			if intent, intentErr := s.intents.GetIntent(ctx, req.MerchantID, req.KeyMode, req.IntentID); intentErr == nil {
				dest = strings.TrimSpace(intent.PayerWallet)
			}
		}
		if !sameRequestTerms(existing, req.IntentID, req.Amount, dest, req.Reason) {
			return Refund{}, ErrIdempotencyConflict
		}
		return existing, nil
	}
	if !errors.Is(err, ErrRefundNotFound) {
		return Refund{}, fmt.Errorf("lookup idempotency key: %w", err)
	}

	intent, err := s.intents.GetIntent(ctx, req.MerchantID, req.KeyMode, req.IntentID)
	if err != nil {
		if errors.Is(err, ErrIntentNotFound) {
			return Refund{}, ErrIntentNotFound
		}
		return Refund{}, fmt.Errorf("read payment intent: %w", err)
	}
	if intent.Status != intents.StatusSucceeded {
		return Refund{}, fmt.Errorf("%w: intent %s has status %q", ErrIntentNotRefundable, intent.ID, intent.Status)
	}
	if strings.TrimSpace(intent.Mint) == "" {
		return Refund{}, fmt.Errorf("%w: intent %s has empty mint", ErrInvalidRequest, intent.ID)
	}

	destination := req.Destination
	if destination == "" {
		destination = strings.TrimSpace(intent.PayerWallet)
	}
	if destination == "" {
		return Refund{}, fmt.Errorf("%w: refund destination is required", ErrInvalidRequest)
	}

	cumulative, err := s.store.SumActiveRefunded(ctx, req.MerchantID, req.KeyMode, req.IntentID)
	if err != nil {
		return Refund{}, fmt.Errorf("sum active refunds: %w", err)
	}
	if req.Amount > intent.Amount || cumulative > intent.Amount-req.Amount {
		return Refund{}, fmt.Errorf("%w: requested %d, cumulative %d, intent amount %d",
			ErrExceedsRefundable, req.Amount, cumulative, intent.Amount)
	}

	id, err := s.newID()
	if err != nil {
		return Refund{}, fmt.Errorf("generate refund id: %w", err)
	}
	now := s.now().UTC()
	refund := Refund{
		ID:             id,
		IntentID:       intent.ID,
		MerchantID:     req.MerchantID,
		KeyMode:        req.KeyMode,
		IdempotencyKey: req.IdempotencyKey,
		Amount:         req.Amount,
		Mint:           intent.Mint,
		Network:        intent.Network,
		Destination:    destination,
		Reason:         req.Reason,
		Status:         StatusPending,
		Version:        1,
		CreatedAt:      now,
		UpdatedAt:      now,
	}

	if err := s.store.Create(ctx, refund); err != nil {
		return Refund{}, fmt.Errorf("create refund: %w", err)
	}
	if err := s.postBatch(ctx, refund, "initiated", InitiationEntries(refund.Mint, refund.Amount)); err != nil {
		return Refund{}, fmt.Errorf("post initiation ledger batch: %w", err)
	}
	return refund, nil
}

// Execute signs and submits a pending refund. Any timed-out or ambiguous signer
// or submitter outcome marks the refund unresolved (never failed) and blocks
// subsequent retries until reconciled.
func (s *Service) Execute(ctx context.Context, refundID string) (Refund, error) {
	if s.txBuilder == nil || s.signer == nil || s.submitter == nil {
		return Refund{}, fmt.Errorf("%w: txBuilder, signer, and submitter are required to execute refunds", ErrInvalidConfig)
	}

	current, err := s.store.GetByID(ctx, refundID)
	if err != nil {
		if errors.Is(err, ErrRefundNotFound) {
			return Refund{}, ErrRefundNotFound
		}
		return Refund{}, fmt.Errorf("read refund: %w", err)
	}

	switch current.Status {
	case StatusSucceeded:
		return current, nil
	case StatusUnresolved, StatusSubmitted:
		return current, fmt.Errorf("%w: refund %s is %s", ErrUnresolved, current.ID, current.Status)
	case StatusFailed:
		return current, fmt.Errorf("%w: refund %s already failed", ErrInvalidTransition, current.ID)
	case StatusPending:
		// proceed
	default:
		return current, fmt.Errorf("%w: unknown status %q", ErrInvalidTransition, current.Status)
	}

	rawTx, err := s.txBuilder.BuildRefundTransaction(ctx, current)
	if err != nil {
		return current, fmt.Errorf("build refund transaction: %w", err)
	}

	signed, err := s.signer.SignTransaction(ctx, rawTx)
	if err != nil {
		if isTerminalSignerRejection(err) {
			failed, failErr := s.transitionToFailed(ctx, current, err.Error())
			if failErr != nil {
				return current, failErr
			}
			return failed, err
		}
		unresolved, unresErr := s.transitionToUnresolved(ctx, current, err.Error())
		if unresErr != nil {
			return current, unresErr
		}
		return unresolved, fmt.Errorf("%w: %v", ErrUnresolved, err)
	}

	// Persist signature before broadcasting so an ambiguous submit outcome can
	// always be reconciled on-chain.
	current.Signature = signed.SignatureBase58
	current.ActivityID = signed.ActivityID
	current.UpdatedAt = s.now().UTC()
	current, err = s.store.Update(ctx, current, current.Version)
	if err != nil {
		return current, fmt.Errorf("persist refund signature before broadcast: %w", err)
	}

	res, err := s.submitter.Submit(ctx, current, signed)
	if err != nil {
		if errors.Is(err, ErrSubmitRejected) {
			failed, failErr := s.transitionToFailed(ctx, current, err.Error())
			if failErr != nil {
				return current, failErr
			}
			return failed, err
		}
		unresolved, unresErr := s.transitionToUnresolved(ctx, current, err.Error())
		if unresErr != nil {
			return current, unresErr
		}
		return unresolved, fmt.Errorf("%w: %v", ErrUnresolved, err)
	}

	if res.Signature != "" {
		current.Signature = res.Signature
	}
	if res.Finalized {
		return s.transitionToSucceeded(ctx, current)
	}

	if !ValidTransition(current.Status, StatusSubmitted) {
		return current, fmt.Errorf("%w: %s -> %s", ErrInvalidTransition, current.Status, StatusSubmitted)
	}
	current.Status = StatusSubmitted
	current.UpdatedAt = s.now().UTC()
	updated, err := s.store.Update(ctx, current, current.Version)
	if err != nil {
		return current, fmt.Errorf("record refund submission: %w", err)
	}
	return updated, nil
}

// Process initiates a refund and executes it if it is still pending.
// Replaying an idempotency key for an unresolved refund returns ErrUnresolved
// without invoking the signer or submitter again.
func (s *Service) Process(ctx context.Context, req CreateRequest) (Refund, error) {
	refund, err := s.Initiate(ctx, req)
	if err != nil {
		return Refund{}, err
	}
	switch refund.Status {
	case StatusSucceeded:
		return refund, nil
	case StatusUnresolved, StatusSubmitted:
		return refund, fmt.Errorf("%w: refund %s is %s", ErrUnresolved, refund.ID, refund.Status)
	case StatusFailed:
		return refund, nil
	default:
		return s.Execute(ctx, refund.ID)
	}
}

// RecordFinality advances a submitted or unresolved refund to succeeded after
// on-chain finality is verified and posts the finality ledger batch.
func (s *Service) RecordFinality(ctx context.Context, refundID, signature string) (Refund, error) {
	current, err := s.store.GetByID(ctx, refundID)
	if err != nil {
		if errors.Is(err, ErrRefundNotFound) {
			return Refund{}, ErrRefundNotFound
		}
		return Refund{}, fmt.Errorf("read refund: %w", err)
	}
	if current.Status == StatusSucceeded {
		return current, nil
	}
	if !ValidTransition(current.Status, StatusSucceeded) {
		return current, fmt.Errorf("%w: cannot finalize refund in status %q", ErrInvalidTransition, current.Status)
	}
	if sig := strings.TrimSpace(signature); sig != "" {
		current.Signature = sig
	}
	return s.transitionToSucceeded(ctx, current)
}

// RecordFailure marks a pending, submitted, or unresolved refund as terminally
// failed once reconciliation verifies no funds moved, and posts the reversing
// ledger batch.
func (s *Service) RecordFailure(ctx context.Context, refundID, reason string) (Refund, error) {
	current, err := s.store.GetByID(ctx, refundID)
	if err != nil {
		if errors.Is(err, ErrRefundNotFound) {
			return Refund{}, ErrRefundNotFound
		}
		return Refund{}, fmt.Errorf("read refund: %w", err)
	}
	if current.Status == StatusFailed {
		return current, nil
	}
	if !ValidTransition(current.Status, StatusFailed) {
		return current, fmt.Errorf("%w: cannot fail refund in status %q", ErrInvalidTransition, current.Status)
	}
	return s.transitionToFailed(ctx, current, strings.TrimSpace(reason))
}

// Get returns a refund by ID.
func (s *Service) Get(ctx context.Context, refundID string) (Refund, error) {
	return s.store.GetByID(ctx, refundID)
}

// ListByIntent returns all refunds recorded against a payment intent.
func (s *Service) ListByIntent(ctx context.Context, merchantID, keyMode, intentID string) ([]Refund, error) {
	return s.store.ListByIntent(ctx, merchantID, keyMode, intentID)
}

// InitiationEntries builds the balanced double-entry batch posted when a refund
// is initiated: merchant_available -amount, refund_clearing +amount.
func InitiationEntries(mint string, amount uint64) []ledger.Entry {
	amt := strconv.FormatUint(amount, 10)
	return []ledger.Entry{
		{Account: AccountMerchantAvailable, Mint: mint, Amount: "-" + amt},
		{Account: AccountRefundClearing, Mint: mint, Amount: amt},
	}
}

// FinalityEntries builds the balanced double-entry batch posted when a refund
// finalizes on-chain: refund_clearing -amount, payer_clearing +amount.
func FinalityEntries(mint string, amount uint64) []ledger.Entry {
	amt := strconv.FormatUint(amount, 10)
	return []ledger.Entry{
		{Account: AccountRefundClearing, Mint: mint, Amount: "-" + amt},
		{Account: AccountPayerClearing, Mint: mint, Amount: amt},
	}
}

// ReversalEntries builds the balanced reversing double-entry batch posted on
// verified terminal failure: refund_clearing -amount, merchant_available +amount.
func ReversalEntries(mint string, amount uint64) []ledger.Entry {
	amt := strconv.FormatUint(amount, 10)
	return []ledger.Entry{
		{Account: AccountRefundClearing, Mint: mint, Amount: "-" + amt},
		{Account: AccountMerchantAvailable, Mint: mint, Amount: amt},
	}
}

// ValidateBalanced verifies that entries are non-empty, use valid nonzero
// signed integer base units with a non-empty mint, and sum to zero per mint.
func ValidateBalanced(entries []ledger.Entry) error {
	if len(entries) == 0 {
		return fmt.Errorf("%w: empty entry list", ErrUnbalancedLedger)
	}
	sums := make(map[string]*big.Int)
	for i, e := range entries {
		if strings.TrimSpace(e.Account) == "" {
			return fmt.Errorf("%w: entry %d missing account", ErrUnbalancedLedger, i)
		}
		if strings.TrimSpace(e.Mint) == "" {
			return fmt.Errorf("%w: entry %d missing mint", ErrUnbalancedLedger, i)
		}
		v, ok := new(big.Int).SetString(e.Amount, 10)
		if !ok || v.String() != e.Amount || v.Sign() == 0 || v.BitLen() > 64 {
			return fmt.Errorf("%w: entry %d invalid amount %q", ErrUnbalancedLedger, i, e.Amount)
		}
		sum, exists := sums[e.Mint]
		if !exists {
			sum = new(big.Int)
			sums[e.Mint] = sum
		}
		sum.Add(sum, v)
	}
	for mint, sum := range sums {
		if sum.Sign() != 0 {
			return fmt.Errorf("%w: mint %s sum=%s", ErrUnbalancedLedger, mint, sum.String())
		}
	}
	return nil
}

func (s *Service) transitionToSucceeded(ctx context.Context, current Refund) (Refund, error) {
	if !ValidTransition(current.Status, StatusSucceeded) {
		return current, fmt.Errorf("%w: %s -> %s", ErrInvalidTransition, current.Status, StatusSucceeded)
	}
	current.Status = StatusSucceeded
	current.FailureReason = ""
	current.UpdatedAt = s.now().UTC()
	updated, err := s.store.Update(ctx, current, current.Version)
	if err != nil {
		return current, fmt.Errorf("record refund finality: %w", err)
	}
	if err := s.postBatch(ctx, updated, "finalized", FinalityEntries(updated.Mint, updated.Amount)); err != nil {
		return updated, fmt.Errorf("post finality ledger batch: %w", err)
	}
	return updated, nil
}

func (s *Service) transitionToFailed(ctx context.Context, current Refund, reason string) (Refund, error) {
	if !ValidTransition(current.Status, StatusFailed) {
		return current, fmt.Errorf("%w: %s -> %s", ErrInvalidTransition, current.Status, StatusFailed)
	}
	current.Status = StatusFailed
	current.FailureReason = reason
	current.UpdatedAt = s.now().UTC()
	updated, err := s.store.Update(ctx, current, current.Version)
	if err != nil {
		return current, fmt.Errorf("record refund failure: %w", err)
	}
	if err := s.postBatch(ctx, updated, "failed", ReversalEntries(updated.Mint, updated.Amount)); err != nil {
		return updated, fmt.Errorf("post reversal ledger batch: %w", err)
	}
	return updated, nil
}

func (s *Service) transitionToUnresolved(ctx context.Context, current Refund, reason string) (Refund, error) {
	if !ValidTransition(current.Status, StatusUnresolved) {
		return current, fmt.Errorf("%w: %s -> %s", ErrInvalidTransition, current.Status, StatusUnresolved)
	}
	current.Status = StatusUnresolved
	current.FailureReason = reason
	current.UpdatedAt = s.now().UTC()
	updated, err := s.store.Update(ctx, current, current.Version)
	if err != nil {
		return current, fmt.Errorf("record unresolved refund: %w", err)
	}
	return updated, nil
}

func (s *Service) postBatch(ctx context.Context, refund Refund, stage string, entries []ledger.Entry) error {
	if err := ValidateBalanced(entries); err != nil {
		return err
	}
	if s.post == nil {
		return nil
	}
	_, err := s.post(ctx, ledger.Reference{
		MerchantID: refund.MerchantID,
		Mode:       refund.KeyMode,
		Value:      "refund:" + refund.ID + ":" + stage,
	}, entries)
	return err
}

func isTerminalSignerRejection(err error) bool {
	return errors.Is(err, signer.ErrRejected) ||
		errors.Is(err, signer.ErrInvalidTransaction) ||
		errors.Is(err, signer.ErrInvalidConfig)
}

func sameRequestTerms(existing Refund, intentID string, amount uint64, destination, reason string) bool {
	return existing.IntentID == intentID &&
		existing.Amount == amount &&
		existing.Destination == destination &&
		existing.Reason == reason
}

func newUUIDv4() (string, error) {
	var b [16]byte
	if _, err := rand.Read(b[:]); err != nil {
		return "", err
	}
	b[6] = (b[6] & 0x0f) | 0x40
	b[8] = (b[8] & 0x3f) | 0x80
	return fmt.Sprintf("%08x-%04x-%04x-%04x-%012x",
		b[0:4], b[4:6], b[6:8], b[8:10], b[10:16]), nil
}
