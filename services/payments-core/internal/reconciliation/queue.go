package reconciliation

import (
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"strings"
	"sync"
	"time"
)

// ExceptionQueue is an append-only, concurrency-safe store for reconciliation
// breaks. Active breaks are deduplicated idempotently by DedupeKey, entries are
// never deleted, and status transitions follow open -> investigating -> resolved.
type ExceptionQueue struct {
	mu          sync.RWMutex
	entries     []*Exception
	byID        map[string]int
	activeByKey map[string]int
	genByKey    map[string]int
	now         func() time.Time
}

// NewExceptionQueue creates an empty append-only ExceptionQueue.
func NewExceptionQueue(clock func() time.Time) *ExceptionQueue {
	if clock == nil {
		clock = time.Now
	}
	return &ExceptionQueue{
		byID:        make(map[string]int),
		activeByKey: make(map[string]int),
		genByKey:    make(map[string]int),
		now:         clock,
	}
}

// Enqueue records a reconciliation break. If an open or investigating break
// with the same DedupeKey already exists, Enqueue updates its LastSeenAt and
// Occurrences without creating a duplicate and returns created=false.
func (q *ExceptionQueue) Enqueue(candidate Exception) (Exception, bool, error) {
	if !candidate.Kind.Valid() {
		return Exception{}, false, fmt.Errorf("%w: unknown break kind %q", ErrInvalidInput, candidate.Kind)
	}
	dedupeKey := strings.TrimSpace(candidate.DedupeKey)
	if dedupeKey == "" {
		return Exception{}, false, fmt.Errorf("%w: dedupe key is required", ErrInvalidInput)
	}

	q.mu.Lock()
	defer q.mu.Unlock()

	now := q.now().UTC()
	if idx, ok := q.activeByKey[dedupeKey]; ok {
		existing := q.entries[idx]
		existing.Occurrences++
		existing.LastSeenAt = now
		return cloneException(existing), false, nil
	}

	q.genByKey[dedupeKey]++
	gen := q.genByKey[dedupeKey]
	id := deterministicBreakID(dedupeKey, gen)

	openedAt := candidate.OpenedAt.UTC()
	if candidate.OpenedAt.IsZero() {
		openedAt = now
	}

	entry := &Exception{
		ID:             id,
		DedupeKey:      dedupeKey,
		Kind:           candidate.Kind,
		Status:         StatusOpen,
		IntentID:       candidate.IntentID,
		Signature:      candidate.Signature,
		ExternalID:     candidate.ExternalID,
		Mint:           candidate.Mint,
		Network:        candidate.Network,
		ExpectedAmount: candidate.ExpectedAmount,
		ObservedAmount: candidate.ObservedAmount,
		Summary:        candidate.Summary,
		Evidence:       cloneEvidence(candidate.Evidence),
		OpenedAt:       openedAt,
		UpdatedAt:      openedAt,
		LastSeenAt:     openedAt,
		Occurrences:    1,
		History: []AuditEntry{
			{
				ToStatus:  StatusOpen,
				Actor:     "reconciliation_engine",
				Reason:    candidate.Summary,
				Timestamp: openedAt,
			},
		},
	}

	idx := len(q.entries)
	q.entries = append(q.entries, entry)
	q.byID[id] = idx
	q.activeByKey[dedupeKey] = idx

	return cloneException(entry), true, nil
}

// StartInvestigation transitions an exception from open to investigating.
func (q *ExceptionQueue) StartInvestigation(id, actor, note string) (Exception, error) {
	actor = strings.TrimSpace(actor)
	if actor == "" {
		return Exception{}, fmt.Errorf("%w: actor is required", ErrInvalidInput)
	}

	q.mu.Lock()
	defer q.mu.Unlock()

	idx, ok := q.byID[id]
	if !ok {
		return Exception{}, fmt.Errorf("%w: %s", ErrBreakNotFound, id)
	}
	entry := q.entries[idx]
	if entry.Status != StatusOpen {
		return Exception{}, fmt.Errorf("%w: cannot transition %s from %s to %s", ErrInvalidTransition, id, entry.Status, StatusInvestigating)
	}

	now := q.now().UTC()
	reason := strings.TrimSpace(note)
	if reason == "" {
		reason = "investigation started"
	}

	entry.Status = StatusInvestigating
	entry.UpdatedAt = now
	entry.History = append(entry.History, AuditEntry{
		FromStatus: StatusOpen,
		ToStatus:   StatusInvestigating,
		Actor:      actor,
		Reason:     reason,
		Timestamp:  now,
	})

	return cloneException(entry), nil
}

// Resolve transitions an exception from investigating to resolved. It requires
// an operator actor, a non-empty resolution reason, and an evidence reference,
// and retains the original break and evidence in the append-only queue.
func (q *ExceptionQueue) Resolve(id, actor, reason, evidenceRef string) (Exception, error) {
	actor = strings.TrimSpace(actor)
	reason = strings.TrimSpace(reason)
	evidenceRef = strings.TrimSpace(evidenceRef)
	if actor == "" || reason == "" || evidenceRef == "" {
		return Exception{}, ErrResolutionRequired
	}

	q.mu.Lock()
	defer q.mu.Unlock()

	idx, ok := q.byID[id]
	if !ok {
		return Exception{}, fmt.Errorf("%w: %s", ErrBreakNotFound, id)
	}
	entry := q.entries[idx]
	if entry.Status != StatusInvestigating {
		return Exception{}, fmt.Errorf("%w: cannot transition %s from %s to %s (must be investigating)", ErrInvalidTransition, id, entry.Status, StatusResolved)
	}

	now := q.now().UTC()
	entry.Status = StatusResolved
	entry.UpdatedAt = now
	entry.Resolution = &Resolution{
		Actor:       actor,
		Reason:      reason,
		EvidenceRef: evidenceRef,
		ResolvedAt:  now,
	}
	entry.History = append(entry.History, AuditEntry{
		FromStatus:  StatusInvestigating,
		ToStatus:    StatusResolved,
		Actor:       actor,
		Reason:      reason,
		EvidenceRef: evidenceRef,
		Timestamp:   now,
	})
	delete(q.activeByKey, entry.DedupeKey)

	return cloneException(entry), nil
}

// Get returns a defensive copy of an exception by ID.
func (q *ExceptionQueue) Get(id string) (Exception, error) {
	q.mu.RLock()
	defer q.mu.RUnlock()

	idx, ok := q.byID[id]
	if !ok {
		return Exception{}, fmt.Errorf("%w: %s", ErrBreakNotFound, id)
	}
	return cloneException(q.entries[idx]), nil
}

// List returns defensive copies of all exceptions matching filter in append order.
func (q *ExceptionQueue) List(filter QueueFilter) []Exception {
	q.mu.RLock()
	defer q.mu.RUnlock()

	out := make([]Exception, 0, len(q.entries))
	for _, entry := range q.entries {
		if filter.Status != "" && entry.Status != filter.Status {
			continue
		}
		if filter.Kind != "" && entry.Kind != filter.Kind {
			continue
		}
		if filter.IntentID != "" && entry.IntentID != filter.IntentID {
			continue
		}
		out = append(out, cloneException(entry))
	}
	return out
}

// Summary returns aggregate counts by status and kind across the queue.
func (q *ExceptionQueue) Summary() QueueSummary {
	q.mu.RLock()
	defer q.mu.RUnlock()

	summary := QueueSummary{
		Total:          len(q.entries),
		CountsByStatus: make(map[BreakStatus]int),
		CountsByKind:   make(map[BreakKind]int),
		OpenByKind:     make(map[BreakKind]int),
	}
	for _, entry := range q.entries {
		summary.CountsByStatus[entry.Status]++
		summary.CountsByKind[entry.Kind]++
		if entry.Status != StatusResolved {
			summary.OpenByKind[entry.Kind]++
		}
	}
	return summary
}

func deterministicBreakID(dedupeKey string, generation int) string {
	sum := sha256.Sum256([]byte(fmt.Sprintf("%s#%d", dedupeKey, generation)))
	return "brk_" + hex.EncodeToString(sum[:8])
}

func cloneException(src *Exception) Exception {
	dst := *src
	dst.Evidence = cloneEvidence(src.Evidence)
	if src.Resolution != nil {
		res := *src.Resolution
		dst.Resolution = &res
	}
	if len(src.History) > 0 {
		dst.History = make([]AuditEntry, len(src.History))
		copy(dst.History, src.History)
	}
	return dst
}

func cloneEvidence(src Evidence) Evidence {
	dst := Evidence{Detail: src.Detail}
	if src.Ledger != nil {
		lr := *src.Ledger
		dst.Ledger = &lr
	}
	if len(src.ChainReceipts) > 0 {
		dst.ChainReceipts = make([]ChainReceipt, len(src.ChainReceipts))
		copy(dst.ChainReceipts, src.ChainReceipts)
	}
	if src.Provider != nil {
		pr := *src.Provider
		dst.Provider = &pr
	}
	return dst
}
