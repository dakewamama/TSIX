package reconciliation

import (
	"fmt"
	"sort"
	"strings"
	"time"
)

// Engine performs deterministic three-way reconciliation across internal ledger
// records, authoritative on-chain receipts, and external provider statements.
type Engine struct {
	queue *ExceptionQueue
	now   func() time.Time
}

// NewEngine constructs a reconciliation Engine backed by queue. If queue is
// nil, a new in-memory ExceptionQueue is created.
func NewEngine(queue *ExceptionQueue, clock func() time.Time) *Engine {
	if clock == nil {
		clock = time.Now
	}
	if queue == nil {
		queue = NewExceptionQueue(clock)
	}
	return &Engine{
		queue: queue,
		now:   clock,
	}
}

// Queue returns the engine's underlying ExceptionQueue.
func (e *Engine) Queue() *ExceptionQueue {
	return e.queue
}

// Reconcile compares ledgerRecords, chainReceipts, and providerRecords in a
// deterministic order, enqueues any breaks idempotently into the ExceptionQueue,
// and returns a summary Report.
func (e *Engine) Reconcile(
	ledgerRecords []LedgerRecord,
	chainReceipts []ChainReceipt,
	providerRecords []ProviderRecord,
) Report {
	runAt := e.now().UTC()
	report := Report{
		RunAt:          runAt,
		LedgerCount:    len(ledgerRecords),
		ChainCount:     len(chainReceipts),
		ProviderCount:  len(providerRecords),
		Breaks:         make([]Exception, 0),
		CountsByKind:   make(map[BreakKind]int),
		CountsByStatus: make(map[BreakStatus]int),
	}

	ledgerByIntent := make(map[string]LedgerRecord, len(ledgerRecords))
	ledgerBySig := make(map[string]LedgerRecord, len(ledgerRecords))
	ledgerIntentIDs := make([]string, 0, len(ledgerRecords))
	for _, lr := range ledgerRecords {
		if _, exists := ledgerByIntent[lr.IntentID]; !exists {
			ledgerIntentIDs = append(ledgerIntentIDs, lr.IntentID)
		}
		ledgerByIntent[lr.IntentID] = lr
		if lr.Signature != "" {
			ledgerBySig[lr.Signature] = lr
		}
	}
	sort.Strings(ledgerIntentIDs)

	finalizedByIntent := make(map[string]map[string]ChainReceipt)
	finalizedBySig := make(map[string]ChainReceipt)
	nonFinalizedByIntent := make(map[string][]ChainReceipt)
	for _, cr := range chainReceipts {
		if isFinalized(cr.Commitment) {
			if _, ok := finalizedByIntent[cr.IntentID]; !ok {
				finalizedByIntent[cr.IntentID] = make(map[string]ChainReceipt)
			}
			finalizedByIntent[cr.IntentID][cr.Signature] = cr
			if cr.Signature != "" {
				finalizedBySig[cr.Signature] = cr
			}
		} else {
			nonFinalizedByIntent[cr.IntentID] = append(nonFinalizedByIntent[cr.IntentID], cr)
		}
	}

	brokenIntents := make(map[string]bool)

	recordBreak := func(candidate Exception) {
		if candidate.IntentID != "" {
			brokenIntents[candidate.IntentID] = true
		}
		candidate.OpenedAt = runAt
		ex, created, err := e.queue.Enqueue(candidate)
		if err != nil {
			return
		}
		if created {
			report.OpenedCount++
		} else {
			report.DeduplicatedCount++
		}
		report.Breaks = append(report.Breaks, ex)
		report.CountsByKind[ex.Kind]++
		report.CountsByStatus[ex.Status]++
	}

	// 1. Detect duplicate finalized settlements per intent.
	chainIntentIDs := make([]string, 0, len(finalizedByIntent))
	for intentID := range finalizedByIntent {
		chainIntentIDs = append(chainIntentIDs, intentID)
	}
	sort.Strings(chainIntentIDs)

	for _, intentID := range chainIntentIDs {
		bySig := finalizedByIntent[intentID]
		if len(bySig) <= 1 {
			continue
		}
		sigs := sortedKeys(bySig)
		receipts := make([]ChainReceipt, 0, len(sigs))
		var totalObserved uint64
		for _, sig := range sigs {
			cr := bySig[sig]
			receipts = append(receipts, cr)
			totalObserved += cr.Amount
		}

		var lrPtr *LedgerRecord
		var expectedAmt uint64
		mint := receipts[0].Mint
		network := receipts[0].Network
		if lr, ok := ledgerByIntent[intentID]; ok {
			lrCopy := lr
			lrPtr = &lrCopy
			expectedAmt = lr.Amount
			mint = lr.Mint
			network = lr.Network
		}

		recordBreak(Exception{
			DedupeKey:      fmt.Sprintf("%s|intent:%s|sigs:%s", BreakDuplicateSettlement, intentID, strings.Join(sigs, ",")),
			Kind:           BreakDuplicateSettlement,
			IntentID:       intentID,
			Signature:      sigs[0],
			Mint:           mint,
			Network:        network,
			ExpectedAmount: expectedAmt,
			ObservedAmount: totalObserved,
			Summary:        fmt.Sprintf("intent %s has %d distinct finalized on-chain signatures", intentID, len(sigs)),
			Evidence: Evidence{
				Ledger:        lrPtr,
				ChainReceipts: receipts,
				Detail:        "multiple distinct finalized signatures observed for one intent",
			},
		})
	}

	// 2. Compare internal ledger records against authoritative finalized chain receipts.
	for _, intentID := range ledgerIntentIDs {
		lr := ledgerByIntent[intentID]
		if !ledgerExpectsChain(lr.Status) {
			continue
		}

		matchedReceipt, found := matchFinalizedReceipt(lr, finalizedByIntent, finalizedBySig)
		if !found {
			lrCopy := lr
			nonFinal := nonFinalizedByIntent[lr.IntentID]
			detail := "no finalized on-chain receipt matches ledger record"
			if len(nonFinal) > 0 {
				detail = fmt.Sprintf("only non-finalized receipt(s) observed (e.g. commitment=%s)", nonFinal[0].Commitment)
			}
			recordBreak(Exception{
				DedupeKey:      fmt.Sprintf("%s|intent:%s|sig:%s", BreakMissingOnChain, lr.IntentID, lr.Signature),
				Kind:           BreakMissingOnChain,
				IntentID:       lr.IntentID,
				Signature:      lr.Signature,
				Mint:           lr.Mint,
				Network:        lr.Network,
				ExpectedAmount: lr.Amount,
				Summary:        fmt.Sprintf("ledger intent %s (%s) missing finalized on-chain receipt", lr.IntentID, lr.Status),
				Evidence: Evidence{
					Ledger:        &lrCopy,
					ChainReceipts: nonFinal,
					Detail:        detail,
				},
			})
			continue
		}

		if lr.Mint != matchedReceipt.Mint || lr.Network != matchedReceipt.Network {
			lrCopy := lr
			recordBreak(Exception{
				DedupeKey:      fmt.Sprintf("%s|source:chain|intent:%s|sig:%s", BreakMintOrNetworkMismatch, lr.IntentID, matchedReceipt.Signature),
				Kind:           BreakMintOrNetworkMismatch,
				IntentID:       lr.IntentID,
				Signature:      matchedReceipt.Signature,
				Mint:           lr.Mint,
				Network:        lr.Network,
				ExpectedAmount: lr.Amount,
				ObservedAmount: matchedReceipt.Amount,
				Summary: fmt.Sprintf(
					"intent %s ledger (%s on %s) differs from chain (%s on %s)",
					lr.IntentID, lr.Mint, lr.Network, matchedReceipt.Mint, matchedReceipt.Network,
				),
				Evidence: Evidence{
					Ledger:        &lrCopy,
					ChainReceipts: []ChainReceipt{matchedReceipt},
					Detail:        "canonical mint or network mismatch between ledger and chain",
				},
			})
		}

		if lr.Amount != matchedReceipt.Amount {
			lrCopy := lr
			recordBreak(Exception{
				DedupeKey:      fmt.Sprintf("%s|source:chain|intent:%s|sig:%s", BreakAmountMismatch, lr.IntentID, matchedReceipt.Signature),
				Kind:           BreakAmountMismatch,
				IntentID:       lr.IntentID,
				Signature:      matchedReceipt.Signature,
				Mint:           lr.Mint,
				Network:        lr.Network,
				ExpectedAmount: lr.Amount,
				ObservedAmount: matchedReceipt.Amount,
				Summary: fmt.Sprintf(
					"intent %s ledger amount %d differs from chain amount %d",
					lr.IntentID, lr.Amount, matchedReceipt.Amount,
				),
				Evidence: Evidence{
					Ledger:        &lrCopy,
					ChainReceipts: []ChainReceipt{matchedReceipt},
					Detail:        "integer base-unit amount mismatch between ledger and chain",
				},
			})
		}
	}

	// 3. Detect finalized on-chain receipts missing from the internal ledger.
	for _, intentID := range chainIntentIDs {
		bySig := finalizedByIntent[intentID]
		sigs := sortedKeys(bySig)
		for _, sig := range sigs {
			cr := bySig[sig]
			lr, hasLedger := ledgerByIntent[cr.IntentID]
			if !hasLedger && cr.Signature != "" {
				lr, hasLedger = ledgerBySig[cr.Signature]
			}
			if hasLedger && ledgerExpectsChain(lr.Status) {
				continue
			}

			var lrPtr *LedgerRecord
			detail := "finalized on-chain receipt has no corresponding ledger record"
			if hasLedger {
				lrCopy := lr
				lrPtr = &lrCopy
				detail = fmt.Sprintf("finalized on-chain receipt observed while ledger status is %q", lr.Status)
			}
			recordBreak(Exception{
				DedupeKey:      fmt.Sprintf("%s|intent:%s|sig:%s", BreakMissingInLedger, cr.IntentID, cr.Signature),
				Kind:           BreakMissingInLedger,
				IntentID:       cr.IntentID,
				Signature:      cr.Signature,
				Mint:           cr.Mint,
				Network:        cr.Network,
				ObservedAmount: cr.Amount,
				Summary:        fmt.Sprintf("finalized on-chain signature %s for intent %s missing in ledger", cr.Signature, cr.IntentID),
				Evidence: Evidence{
					Ledger:        lrPtr,
					ChainReceipts: []ChainReceipt{cr},
					Detail:        detail,
				},
			})
		}
	}

	// 4. Compare external ramp/provider settlement statements against internal ledger.
	sortedProviders := make([]ProviderRecord, len(providerRecords))
	copy(sortedProviders, providerRecords)
	sort.Slice(sortedProviders, func(i, j int) bool {
		if sortedProviders[i].IntentID != sortedProviders[j].IntentID {
			return sortedProviders[i].IntentID < sortedProviders[j].IntentID
		}
		return sortedProviders[i].ExternalID < sortedProviders[j].ExternalID
	})

	for _, pr := range sortedProviders {
		lr, hasLedger := ledgerByIntent[pr.IntentID]
		if !hasLedger {
			prCopy := pr
			recordBreak(Exception{
				DedupeKey:      fmt.Sprintf("%s|intent:%s|ext:%s", BreakProviderUnmatched, pr.IntentID, pr.ExternalID),
				Kind:           BreakProviderUnmatched,
				IntentID:       pr.IntentID,
				ExternalID:     pr.ExternalID,
				Mint:           pr.Mint,
				Network:        pr.Network,
				ObservedAmount: pr.Amount,
				Summary:        fmt.Sprintf("provider statement %s for intent %s has no matching ledger record", pr.ExternalID, pr.IntentID),
				Evidence: Evidence{
					Provider: &prCopy,
					Detail:   "external provider statement does not match any internal ledger record",
				},
			})
			continue
		}

		if providerStatusConflicts(lr.Status, pr.Status) {
			lrCopy := lr
			prCopy := pr
			recordBreak(Exception{
				DedupeKey:      fmt.Sprintf("%s|intent:%s|ext:%s", BreakProviderUnmatched, pr.IntentID, pr.ExternalID),
				Kind:           BreakProviderUnmatched,
				IntentID:       pr.IntentID,
				Signature:      lr.Signature,
				ExternalID:     pr.ExternalID,
				Mint:           lr.Mint,
				Network:        lr.Network,
				ExpectedAmount: lr.Amount,
				ObservedAmount: pr.Amount,
				Summary: fmt.Sprintf(
					"provider statement %s status %q conflicts with ledger status %q for intent %s",
					pr.ExternalID, pr.Status, lr.Status, pr.IntentID,
				),
				Evidence: Evidence{
					Ledger:   &lrCopy,
					Provider: &prCopy,
					Detail:   "external provider settlement status conflicts with internal ledger status",
				},
			})
			continue
		}

		if lr.Mint != pr.Mint || lr.Network != pr.Network {
			lrCopy := lr
			prCopy := pr
			recordBreak(Exception{
				DedupeKey:      fmt.Sprintf("%s|source:provider|intent:%s|ext:%s", BreakMintOrNetworkMismatch, pr.IntentID, pr.ExternalID),
				Kind:           BreakMintOrNetworkMismatch,
				IntentID:       pr.IntentID,
				Signature:      lr.Signature,
				ExternalID:     pr.ExternalID,
				Mint:           lr.Mint,
				Network:        lr.Network,
				ExpectedAmount: lr.Amount,
				ObservedAmount: pr.Amount,
				Summary: fmt.Sprintf(
					"intent %s ledger (%s on %s) differs from provider %s (%s on %s)",
					lr.IntentID, lr.Mint, lr.Network, pr.ExternalID, pr.Mint, pr.Network,
				),
				Evidence: Evidence{
					Ledger:   &lrCopy,
					Provider: &prCopy,
					Detail:   "canonical mint or network mismatch between ledger and provider",
				},
			})
		}

		if lr.Amount != pr.Amount {
			lrCopy := lr
			prCopy := pr
			recordBreak(Exception{
				DedupeKey:      fmt.Sprintf("%s|source:provider|intent:%s|ext:%s", BreakAmountMismatch, pr.IntentID, pr.ExternalID),
				Kind:           BreakAmountMismatch,
				IntentID:       pr.IntentID,
				Signature:      lr.Signature,
				ExternalID:     pr.ExternalID,
				Mint:           lr.Mint,
				Network:        lr.Network,
				ExpectedAmount: lr.Amount,
				ObservedAmount: pr.Amount,
				Summary: fmt.Sprintf(
					"intent %s ledger amount %d differs from provider %s amount %d",
					lr.IntentID, lr.Amount, pr.ExternalID, pr.Amount,
				),
				Evidence: Evidence{
					Ledger:   &lrCopy,
					Provider: &prCopy,
					Detail:   "integer base-unit amount mismatch between ledger and provider",
				},
			})
		}
	}

	// 5. Count cleanly matched intents (ledger + finalized chain + no breaks).
	for _, intentID := range ledgerIntentIDs {
		lr := ledgerByIntent[intentID]
		if !ledgerExpectsChain(lr.Status) {
			continue
		}
		if brokenIntents[intentID] {
			continue
		}
		if _, found := matchFinalizedReceipt(lr, finalizedByIntent, finalizedBySig); found {
			report.MatchedCount++
		}
	}

	return report
}

func matchFinalizedReceipt(
	lr LedgerRecord,
	finalizedByIntent map[string]map[string]ChainReceipt,
	finalizedBySig map[string]ChainReceipt,
) (ChainReceipt, bool) {
	bySig := finalizedByIntent[lr.IntentID]
	if lr.Signature != "" {
		if cr, ok := bySig[lr.Signature]; ok {
			return cr, true
		}
		if cr, ok := finalizedBySig[lr.Signature]; ok && (cr.IntentID == "" || cr.IntentID == lr.IntentID) {
			return cr, true
		}
		return ChainReceipt{}, false
	}
	if len(bySig) == 0 {
		return ChainReceipt{}, false
	}
	sigs := sortedKeys(bySig)
	return bySig[sigs[0]], true
}

func isFinalized(commitment string) bool {
	return strings.EqualFold(strings.TrimSpace(commitment), CommitmentFinalized)
}

func ledgerExpectsChain(status string) bool {
	switch strings.ToLower(strings.TrimSpace(status)) {
	case LedgerStatusSettled, LedgerStatusSucceeded, LedgerStatusProcessing:
		return true
	default:
		return false
	}
}

func providerStatusConflicts(ledgerStatus, providerStatus string) bool {
	ls := strings.ToLower(strings.TrimSpace(ledgerStatus))
	ps := strings.ToLower(strings.TrimSpace(providerStatus))

	ledgerSettled := ls == LedgerStatusSettled || ls == LedgerStatusSucceeded || ls == LedgerStatusProcessing
	providerSettled := ps == ProviderStatusSettled || ps == ProviderStatusSucceeded || ps == ProviderStatusCompleted
	providerFailed := ps == ProviderStatusFailed || ps == ProviderStatusReversed || ps == ProviderStatusCancelled

	if ledgerSettled && providerFailed {
		return true
	}
	if !ledgerSettled && providerSettled {
		return true
	}
	return false
}

func sortedKeys[V any](m map[string]V) []string {
	keys := make([]string, 0, len(m))
	for k := range m {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	return keys
}
