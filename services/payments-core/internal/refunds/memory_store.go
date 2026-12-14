package refunds

import (
	"context"
	"fmt"
	"math/big"
	"sync"

	"github.com/dakewamama/TSIX/services/payments-core/internal/ledger"
)

type intentKey struct {
	merchantID string
	keyMode    string
	intentID   string
}

type idempotencyKey struct {
	merchantID string
	keyMode    string
	key        string
}

// MemoryStore is a thread-safe in-memory implementation of Store and
// IntentReader suitable for unit tests and local orchestration.
type MemoryStore struct {
	mu           sync.RWMutex
	intents      map[intentKey]PaymentIntent
	refunds      map[string]Refund
	byIdem       map[idempotencyKey]string
	byIntentList map[intentKey][]string
}

// NewMemoryStore constructs an empty MemoryStore.
func NewMemoryStore() *MemoryStore {
	return &MemoryStore{
		intents:      make(map[intentKey]PaymentIntent),
		refunds:      make(map[string]Refund),
		byIdem:       make(map[idempotencyKey]string),
		byIntentList: make(map[intentKey][]string),
	}
}

// PutIntent stores or replaces a PaymentIntent snapshot.
func (m *MemoryStore) PutIntent(intent PaymentIntent) {
	m.mu.Lock()
	defer m.mu.Unlock()
	m.intents[intentKey{
		merchantID: intent.MerchantID,
		keyMode:    intent.KeyMode,
		intentID:   intent.ID,
	}] = intent
}

// GetIntent returns the stored PaymentIntent for a tenant.
func (m *MemoryStore) GetIntent(_ context.Context, merchantID, keyMode, intentID string) (PaymentIntent, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()
	intent, ok := m.intents[intentKey{
		merchantID: merchantID,
		keyMode:    keyMode,
		intentID:   intentID,
	}]
	if !ok {
		return PaymentIntent{}, ErrIntentNotFound
	}
	return intent, nil
}

// GetByID returns a refund by its ID.
func (m *MemoryStore) GetByID(_ context.Context, refundID string) (Refund, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()
	r, ok := m.refunds[refundID]
	if !ok {
		return Refund{}, ErrRefundNotFound
	}
	return r, nil
}

// GetByIdempotencyKey looks up a refund by tenant and Idempotency-Key.
func (m *MemoryStore) GetByIdempotencyKey(_ context.Context, merchantID, keyMode, key string) (Refund, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()
	id, ok := m.byIdem[idempotencyKey{
		merchantID: merchantID,
		keyMode:    keyMode,
		key:        key,
	}]
	if !ok {
		return Refund{}, ErrRefundNotFound
	}
	return m.refunds[id], nil
}

// SumActiveRefunded returns the cumulative refunded base units across all
// non-failed refunds (pending, submitted, succeeded, unresolved) for an intent.
func (m *MemoryStore) SumActiveRefunded(_ context.Context, merchantID, keyMode, intentID string) (uint64, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()
	var total uint64
	for _, id := range m.byIntentList[intentKey{
		merchantID: merchantID,
		keyMode:    keyMode,
		intentID:   intentID,
	}] {
		r := m.refunds[id]
		if r.Status == StatusFailed {
			continue
		}
		if r.Amount > ^uint64(0)-total {
			return 0, ErrExceedsRefundable
		}
		total += r.Amount
	}
	return total, nil
}

// ListByIntent returns all refunds for a payment intent in creation order.
func (m *MemoryStore) ListByIntent(_ context.Context, merchantID, keyMode, intentID string) ([]Refund, error) {
	m.mu.RLock()
	defer m.mu.RUnlock()
	ids := m.byIntentList[intentKey{
		merchantID: merchantID,
		keyMode:    keyMode,
		intentID:   intentID,
	}]
	out := make([]Refund, 0, len(ids))
	for _, id := range ids {
		out = append(out, m.refunds[id])
	}
	return out, nil
}

// Create inserts a new refund, enforcing unique ID and Idempotency-Key.
func (m *MemoryStore) Create(_ context.Context, refund Refund) error {
	m.mu.Lock()
	defer m.mu.Unlock()
	if _, exists := m.refunds[refund.ID]; exists {
		return fmt.Errorf("refund %s already exists", refund.ID)
	}
	ik := idempotencyKey{
		merchantID: refund.MerchantID,
		keyMode:    refund.KeyMode,
		key:        refund.IdempotencyKey,
	}
	if _, exists := m.byIdem[ik]; exists {
		return ErrIdempotencyConflict
	}
	m.refunds[refund.ID] = refund
	m.byIdem[ik] = refund.ID
	k := intentKey{
		merchantID: refund.MerchantID,
		keyMode:    refund.KeyMode,
		intentID:   refund.IntentID,
	}
	m.byIntentList[k] = append(m.byIntentList[k], refund.ID)
	return nil
}

// Update replaces a refund if its current Version matches expectedVersion,
// incrementing Version on success.
func (m *MemoryStore) Update(_ context.Context, refund Refund, expectedVersion int64) (Refund, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	current, ok := m.refunds[refund.ID]
	if !ok {
		return Refund{}, ErrRefundNotFound
	}
	if current.Version != expectedVersion {
		return current, ErrInvalidTransition
	}
	refund.Version = expectedVersion + 1
	m.refunds[refund.ID] = refund
	return refund, nil
}

// LedgerBatch records one append-only balanced double-entry batch.
type LedgerBatch struct {
	ID      int64
	Ref     ledger.Reference
	Entries []ledger.Entry
}

// MemoryLedger is an append-only in-memory double-entry ledger that enforces
// zero-sum balancing per mint and reference idempotency matching ledger.Post.
type MemoryLedger struct {
	mu      sync.RWMutex
	batches []LedgerBatch
	byRef   map[ledger.Reference]int
}

// NewMemoryLedger constructs an empty MemoryLedger.
func NewMemoryLedger() *MemoryLedger {
	return &MemoryLedger{
		byRef: make(map[ledger.Reference]int),
	}
}

// Post appends a balanced batch or replays an identical reference.
func (l *MemoryLedger) Post(_ context.Context, ref ledger.Reference, entries []ledger.Entry) (int64, error) {
	if err := ValidateBalanced(entries); err != nil {
		return 0, err
	}
	l.mu.Lock()
	defer l.mu.Unlock()

	if idx, exists := l.byRef[ref]; exists {
		existing := l.batches[idx]
		if len(existing.Entries) != len(entries) {
			return 0, ledger.ErrReferenceConflict
		}
		for i := range entries {
			if existing.Entries[i] != entries[i] {
				return 0, ledger.ErrReferenceConflict
			}
		}
		return existing.ID, nil
	}

	copied := make([]ledger.Entry, len(entries))
	copy(copied, entries)
	id := int64(len(l.batches) + 1)
	l.batches = append(l.batches, LedgerBatch{
		ID:      id,
		Ref:     ref,
		Entries: copied,
	})
	l.byRef[ref] = len(l.batches) - 1
	return id, nil
}

// Batches returns a copy of all posted ledger batches in append order.
func (l *MemoryLedger) Batches() []LedgerBatch {
	l.mu.RLock()
	defer l.mu.RUnlock()
	out := make([]LedgerBatch, len(l.batches))
	for i, b := range l.batches {
		entries := make([]ledger.Entry, len(b.Entries))
		copy(entries, b.Entries)
		out[i] = LedgerBatch{
			ID:      b.ID,
			Ref:     b.Ref,
			Entries: entries,
		}
	}
	return out
}

// Balance returns the signed net balance for an account and mint across all
// posted batches.
func (l *MemoryLedger) Balance(account, mint string) *big.Int {
	l.mu.RLock()
	defer l.mu.RUnlock()
	total := new(big.Int)
	for _, b := range l.batches {
		for _, e := range b.Entries {
			if e.Account == account && e.Mint == mint {
				v, _ := new(big.Int).SetString(e.Amount, 10)
				total.Add(total, v)
			}
		}
	}
	return total
}

// MintNetSum returns the sum across all accounts for a mint across all batches.
// For a valid double-entry ledger this must always be zero.
func (l *MemoryLedger) MintNetSum(mint string) *big.Int {
	l.mu.RLock()
	defer l.mu.RUnlock()
	total := new(big.Int)
	for _, b := range l.batches {
		for _, e := range b.Entries {
			if e.Mint == mint {
				v, _ := new(big.Int).SetString(e.Amount, 10)
				total.Add(total, v)
			}
		}
	}
	return total
}
