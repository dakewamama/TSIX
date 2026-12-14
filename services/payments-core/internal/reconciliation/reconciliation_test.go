package reconciliation

import (
	"errors"
	"testing"
	"time"
)

const (
	testMintUSDC    = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU"
	testMintUSDT    = "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB"
	testNetDevnet   = "solana-devnet"
	testNetLocalnet = "solana-localnet"
)

func fixedClock(start time.Time) (*time.Time, func() time.Time) {
	now := start.UTC()
	return &now, func() time.Time { return now }
}

func TestReconcile_CleanThreeWayMatch(t *testing.T) {
	_, clock := fixedClock(time.Date(2026, 12, 14, 10, 0, 0, 0, time.UTC))
	eng := NewEngine(nil, clock)

	ledger := []LedgerRecord{
		{
			IntentID:  "pi_001",
			Signature: "sig_001",
			Mint:      testMintUSDC,
			Network:   testNetDevnet,
			Amount:    1_500_000,
			Status:    LedgerStatusSettled,
		},
		{
			IntentID:  "pi_002",
			Signature: "sig_002",
			Mint:      testMintUSDC,
			Network:   testNetDevnet,
			Amount:    250_000,
			Status:    LedgerStatusSucceeded,
		},
	}
	chain := []ChainReceipt{
		{
			Signature:  "sig_001",
			IntentID:   "pi_001",
			Mint:       testMintUSDC,
			Network:    testNetDevnet,
			Amount:     1_500_000,
			Commitment: CommitmentFinalized,
		},
		{
			Signature:  "sig_002",
			IntentID:   "pi_002",
			Mint:       testMintUSDC,
			Network:    testNetDevnet,
			Amount:     250_000,
			Commitment: CommitmentFinalized,
		},
		// Duplicate delivery of the exact same finalized signature should not open a break.
		{
			Signature:  "sig_002",
			IntentID:   "pi_002",
			Mint:       testMintUSDC,
			Network:    testNetDevnet,
			Amount:     250_000,
			Commitment: CommitmentFinalized,
		},
	}
	provider := []ProviderRecord{
		{
			ExternalID: "circle_ext_001",
			IntentID:   "pi_001",
			Mint:       testMintUSDC,
			Network:    testNetDevnet,
			Amount:     1_500_000,
			Status:     ProviderStatusCompleted,
		},
	}

	report := eng.Reconcile(ledger, chain, provider)

	if report.MatchedCount != 2 {
		t.Fatalf("expected MatchedCount=2, got %d", report.MatchedCount)
	}
	if report.OpenedCount != 0 || report.DeduplicatedCount != 0 || len(report.Breaks) != 0 {
		t.Fatalf("expected 0 breaks, got opened=%d dedup=%d len=%d", report.OpenedCount, report.DeduplicatedCount, len(report.Breaks))
	}
	if summary := eng.Queue().Summary(); summary.Total != 0 {
		t.Fatalf("expected empty queue, got total=%d", summary.Total)
	}
}

func TestReconcile_BreakClassification(t *testing.T) {
	tests := []struct {
		name             string
		ledger           []LedgerRecord
		chain            []ChainReceipt
		provider         []ProviderRecord
		wantKind         BreakKind
		wantBreakCount   int
		wantMatchedCount int
	}{
		{
			name: "missing_on_chain_no_receipt",
			ledger: []LedgerRecord{
				{IntentID: "pi_miss_chain_1", Signature: "sig_missing", Mint: testMintUSDC, Network: testNetDevnet, Amount: 1_000_000, Status: LedgerStatusSettled},
			},
			wantKind:       BreakMissingOnChain,
			wantBreakCount: 1,
		},
		{
			name: "missing_on_chain_only_confirmed",
			ledger: []LedgerRecord{
				{IntentID: "pi_miss_chain_2", Signature: "sig_conf", Mint: testMintUSDC, Network: testNetDevnet, Amount: 1_000_000, Status: LedgerStatusProcessing},
			},
			chain: []ChainReceipt{
				{Signature: "sig_conf", IntentID: "pi_miss_chain_2", Mint: testMintUSDC, Network: testNetDevnet, Amount: 1_000_000, Commitment: CommitmentConfirmed},
			},
			wantKind:       BreakMissingOnChain,
			wantBreakCount: 1,
		},
		{
			name: "missing_in_ledger_no_record",
			chain: []ChainReceipt{
				{Signature: "sig_orphan", IntentID: "pi_orphan", Mint: testMintUSDC, Network: testNetDevnet, Amount: 500_000, Commitment: CommitmentFinalized},
			},
			wantKind:       BreakMissingInLedger,
			wantBreakCount: 1,
		},
		{
			name: "missing_in_ledger_expired_intent_settled_on_chain",
			ledger: []LedgerRecord{
				{IntentID: "pi_exp", Signature: "", Mint: testMintUSDC, Network: testNetDevnet, Amount: 500_000, Status: LedgerStatusExpired},
			},
			chain: []ChainReceipt{
				{Signature: "sig_late", IntentID: "pi_exp", Mint: testMintUSDC, Network: testNetDevnet, Amount: 500_000, Commitment: CommitmentFinalized},
			},
			wantKind:       BreakMissingInLedger,
			wantBreakCount: 1,
		},
		{
			name: "amount_mismatch_ledger_vs_chain",
			ledger: []LedgerRecord{
				{IntentID: "pi_amt_chain", Signature: "sig_amt", Mint: testMintUSDC, Network: testNetDevnet, Amount: 1_000_000, Status: LedgerStatusSettled},
			},
			chain: []ChainReceipt{
				{Signature: "sig_amt", IntentID: "pi_amt_chain", Mint: testMintUSDC, Network: testNetDevnet, Amount: 999_500, Commitment: CommitmentFinalized},
			},
			wantKind:       BreakAmountMismatch,
			wantBreakCount: 1,
		},
		{
			name: "amount_mismatch_ledger_vs_provider",
			ledger: []LedgerRecord{
				{IntentID: "pi_amt_prov", Signature: "sig_amt_prov", Mint: testMintUSDC, Network: testNetDevnet, Amount: 2_000_000, Status: LedgerStatusSettled},
			},
			chain: []ChainReceipt{
				{Signature: "sig_amt_prov", IntentID: "pi_amt_prov", Mint: testMintUSDC, Network: testNetDevnet, Amount: 2_000_000, Commitment: CommitmentFinalized},
			},
			provider: []ProviderRecord{
				{ExternalID: "ext_amt_1", IntentID: "pi_amt_prov", Mint: testMintUSDC, Network: testNetDevnet, Amount: 1_990_000, Status: ProviderStatusSettled},
			},
			wantKind:       BreakAmountMismatch,
			wantBreakCount: 1,
		},
		{
			name: "mint_mismatch_ledger_vs_chain",
			ledger: []LedgerRecord{
				{IntentID: "pi_mint_chain", Signature: "sig_mint", Mint: testMintUSDC, Network: testNetDevnet, Amount: 1_000_000, Status: LedgerStatusSettled},
			},
			chain: []ChainReceipt{
				{Signature: "sig_mint", IntentID: "pi_mint_chain", Mint: testMintUSDT, Network: testNetDevnet, Amount: 1_000_000, Commitment: CommitmentFinalized},
			},
			wantKind:       BreakMintOrNetworkMismatch,
			wantBreakCount: 1,
		},
		{
			name: "network_mismatch_ledger_vs_provider",
			ledger: []LedgerRecord{
				{IntentID: "pi_net_prov", Signature: "sig_net", Mint: testMintUSDC, Network: testNetDevnet, Amount: 1_000_000, Status: LedgerStatusSettled},
			},
			chain: []ChainReceipt{
				{Signature: "sig_net", IntentID: "pi_net_prov", Mint: testMintUSDC, Network: testNetDevnet, Amount: 1_000_000, Commitment: CommitmentFinalized},
			},
			provider: []ProviderRecord{
				{ExternalID: "ext_net_1", IntentID: "pi_net_prov", Mint: testMintUSDC, Network: testNetLocalnet, Amount: 1_000_000, Status: ProviderStatusSettled},
			},
			wantKind:       BreakMintOrNetworkMismatch,
			wantBreakCount: 1,
		},
		{
			name: "duplicate_settlement_two_finalized_signatures",
			ledger: []LedgerRecord{
				{IntentID: "pi_dup", Signature: "sig_a", Mint: testMintUSDC, Network: testNetDevnet, Amount: 1_000_000, Status: LedgerStatusSettled},
			},
			chain: []ChainReceipt{
				{Signature: "sig_a", IntentID: "pi_dup", Mint: testMintUSDC, Network: testNetDevnet, Amount: 1_000_000, Commitment: CommitmentFinalized},
				{Signature: "sig_b", IntentID: "pi_dup", Mint: testMintUSDC, Network: testNetDevnet, Amount: 1_000_000, Commitment: CommitmentFinalized},
			},
			wantKind:       BreakDuplicateSettlement,
			wantBreakCount: 1,
		},
		{
			name: "provider_unmatched_missing_ledger",
			provider: []ProviderRecord{
				{ExternalID: "ext_orphan", IntentID: "pi_unknown", Mint: testMintUSDC, Network: testNetDevnet, Amount: 750_000, Status: ProviderStatusSettled},
			},
			wantKind:       BreakProviderUnmatched,
			wantBreakCount: 1,
		},
		{
			name: "provider_unmatched_conflicting_status",
			ledger: []LedgerRecord{
				{IntentID: "pi_prov_conflict", Signature: "sig_ok", Mint: testMintUSDC, Network: testNetDevnet, Amount: 750_000, Status: LedgerStatusSettled},
			},
			chain: []ChainReceipt{
				{Signature: "sig_ok", IntentID: "pi_prov_conflict", Mint: testMintUSDC, Network: testNetDevnet, Amount: 750_000, Commitment: CommitmentFinalized},
			},
			provider: []ProviderRecord{
				{ExternalID: "ext_rev_1", IntentID: "pi_prov_conflict", Mint: testMintUSDC, Network: testNetDevnet, Amount: 750_000, Status: ProviderStatusReversed},
			},
			wantKind:       BreakProviderUnmatched,
			wantBreakCount: 1,
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			_, clock := fixedClock(time.Date(2026, 12, 14, 11, 0, 0, 0, time.UTC))
			eng := NewEngine(nil, clock)

			report := eng.Reconcile(tc.ledger, tc.chain, tc.provider)

			if report.MatchedCount != tc.wantMatchedCount {
				t.Fatalf("MatchedCount = %d, want %d", report.MatchedCount, tc.wantMatchedCount)
			}
			if len(report.Breaks) != tc.wantBreakCount {
				t.Fatalf("len(Breaks) = %d, want %d (breaks=%+v)", len(report.Breaks), tc.wantBreakCount, report.Breaks)
			}
			if report.Breaks[0].Kind != tc.wantKind {
				t.Fatalf("Break.Kind = %q, want %q", report.Breaks[0].Kind, tc.wantKind)
			}
			if report.Breaks[0].Status != StatusOpen {
				t.Fatalf("Break.Status = %q, want %q", report.Breaks[0].Status, StatusOpen)
			}
			if report.CountsByKind[tc.wantKind] != tc.wantBreakCount {
				t.Fatalf("CountsByKind[%q] = %d, want %d", tc.wantKind, report.CountsByKind[tc.wantKind], tc.wantBreakCount)
			}
			if tc.wantKind == BreakDuplicateSettlement && len(report.Breaks[0].Evidence.ChainReceipts) != 2 {
				t.Fatalf("duplicate_settlement should preserve both finalized receipts, got %d", len(report.Breaks[0].Evidence.ChainReceipts))
			}
		})
	}
}

func TestReconcile_IdempotentDeduplication(t *testing.T) {
	now, clock := fixedClock(time.Date(2026, 12, 14, 12, 0, 0, 0, time.UTC))
	eng := NewEngine(nil, clock)

	ledger := []LedgerRecord{
		{IntentID: "pi_dup_run", Signature: "sig_missing", Mint: testMintUSDC, Network: testNetDevnet, Amount: 500_000, Status: LedgerStatusSettled},
	}

	r1 := eng.Reconcile(ledger, nil, nil)
	if r1.OpenedCount != 1 || r1.DeduplicatedCount != 0 {
		t.Fatalf("first run: opened=%d dedup=%d, want 1/0", r1.OpenedCount, r1.DeduplicatedCount)
	}
	firstID := r1.Breaks[0].ID
	firstOpenedAt := r1.Breaks[0].OpenedAt

	*now = now.Add(5 * time.Minute)
	r2 := eng.Reconcile(ledger, nil, nil)
	if r2.OpenedCount != 0 || r2.DeduplicatedCount != 1 {
		t.Fatalf("second run: opened=%d dedup=%d, want 0/1", r2.OpenedCount, r2.DeduplicatedCount)
	}
	if r2.Breaks[0].ID != firstID {
		t.Fatalf("expected same break ID %s, got %s", firstID, r2.Breaks[0].ID)
	}
	if r2.Breaks[0].Occurrences != 2 {
		t.Fatalf("expected Occurrences=2, got %d", r2.Breaks[0].Occurrences)
	}
	if !r2.Breaks[0].OpenedAt.Equal(firstOpenedAt) {
		t.Fatalf("OpenedAt mutated on dedup: got %v, want %v", r2.Breaks[0].OpenedAt, firstOpenedAt)
	}
	if !r2.Breaks[0].LastSeenAt.Equal(*now) {
		t.Fatalf("LastSeenAt not updated: got %v, want %v", r2.Breaks[0].LastSeenAt, *now)
	}
	if eng.Queue().Summary().Total != 1 {
		t.Fatalf("queue should still have 1 break, got %d", eng.Queue().Summary().Total)
	}

	// Deduplication also holds while the break is under investigation.
	if _, err := eng.Queue().StartInvestigation(firstID, "ops@tsix.dev", "checking rpc finality"); err != nil {
		t.Fatalf("StartInvestigation failed: %v", err)
	}
	*now = now.Add(5 * time.Minute)
	r3 := eng.Reconcile(ledger, nil, nil)
	if r3.OpenedCount != 0 || r3.DeduplicatedCount != 1 || r3.Breaks[0].Status != StatusInvestigating {
		t.Fatalf("third run while investigating: opened=%d dedup=%d status=%q", r3.OpenedCount, r3.DeduplicatedCount, r3.Breaks[0].Status)
	}
	if eng.Queue().Summary().Total != 1 {
		t.Fatalf("queue should still have 1 break, got %d", eng.Queue().Summary().Total)
	}
}

func TestExceptionQueue_LifecycleAndResolutionAuditTrail(t *testing.T) {
	now, clock := fixedClock(time.Date(2026, 12, 14, 13, 0, 0, 0, time.UTC))
	eng := NewEngine(nil, clock)

	ledger := []LedgerRecord{
		{IntentID: "pi_audit", Signature: "sig_audit", Mint: testMintUSDC, Network: testNetDevnet, Amount: 1_000_000, Status: LedgerStatusSettled},
	}
	chain := []ChainReceipt{
		{Signature: "sig_audit", IntentID: "pi_audit", Mint: testMintUSDC, Network: testNetDevnet, Amount: 900_000, Commitment: CommitmentFinalized},
	}

	report := eng.Reconcile(ledger, chain, nil)
	if len(report.Breaks) != 1 {
		t.Fatalf("expected 1 break, got %d", len(report.Breaks))
	}
	brk := report.Breaks[0]

	// Direct open -> resolved must be rejected.
	if _, err := eng.Queue().Resolve(brk.ID, "ops@tsix.dev", "adjusted", "ledger_tx:99"); !errors.Is(err, ErrInvalidTransition) {
		t.Fatalf("expected ErrInvalidTransition for open->resolved, got %v", err)
	}

	// open -> investigating
	*now = now.Add(2 * time.Minute)
	inv, err := eng.Queue().StartInvestigation(brk.ID, "ops@tsix.dev", "verifying fee split")
	if err != nil {
		t.Fatalf("StartInvestigation failed: %v", err)
	}
	if inv.Status != StatusInvestigating {
		t.Fatalf("status = %q, want %q", inv.Status, StatusInvestigating)
	}

	// Duplicate investigating transition must be rejected.
	if _, err := eng.Queue().StartInvestigation(brk.ID, "ops@tsix.dev", "again"); !errors.Is(err, ErrInvalidTransition) {
		t.Fatalf("expected ErrInvalidTransition for investigating->investigating, got %v", err)
	}

	// Missing resolution fields must be rejected.
	if _, err := eng.Queue().Resolve(brk.ID, "ops@tsix.dev", "", "ledger_tx:99"); !errors.Is(err, ErrResolutionRequired) {
		t.Fatalf("expected ErrResolutionRequired for empty reason, got %v", err)
	}
	if _, err := eng.Queue().Resolve(brk.ID, "ops@tsix.dev", "posted adjustment", "   "); !errors.Is(err, ErrResolutionRequired) {
		t.Fatalf("expected ErrResolutionRequired for empty evidence ref, got %v", err)
	}
	if _, err := eng.Queue().Resolve(brk.ID, "", "posted adjustment", "ledger_tx:99"); !errors.Is(err, ErrResolutionRequired) {
		t.Fatalf("expected ErrResolutionRequired for empty actor, got %v", err)
	}

	// investigating -> resolved
	*now = now.Add(3 * time.Minute)
	resolved, err := eng.Queue().Resolve(brk.ID, "ops@tsix.dev", "posted 100000 base-unit compensating ledger entry", "ledger_tx:4242")
	if err != nil {
		t.Fatalf("Resolve failed: %v", err)
	}
	if resolved.Status != StatusResolved {
		t.Fatalf("status = %q, want %q", resolved.Status, StatusResolved)
	}
	if resolved.Resolution == nil {
		t.Fatalf("expected non-nil Resolution")
	}
	if resolved.Resolution.Actor != "ops@tsix.dev" ||
		resolved.Resolution.Reason != "posted 100000 base-unit compensating ledger entry" ||
		resolved.Resolution.EvidenceRef != "ledger_tx:4242" ||
		!resolved.Resolution.ResolvedAt.Equal(*now) {
		t.Fatalf("unexpected resolution metadata: %+v", resolved.Resolution)
	}

	// Original evidence must be preserved and entry must never be deleted.
	stored, err := eng.Queue().Get(brk.ID)
	if err != nil {
		t.Fatalf("resolved break should remain in append-only queue, got err: %v", err)
	}
	if stored.Evidence.Ledger == nil || stored.Evidence.Ledger.Amount != 1_000_000 {
		t.Fatalf("original ledger evidence lost: %+v", stored.Evidence.Ledger)
	}
	if len(stored.Evidence.ChainReceipts) != 1 || stored.Evidence.ChainReceipts[0].Amount != 900_000 {
		t.Fatalf("original chain evidence lost: %+v", stored.Evidence.ChainReceipts)
	}
	if len(stored.History) != 3 {
		t.Fatalf("expected 3 audit history entries (open, investigating, resolved), got %d", len(stored.History))
	}
	if stored.History[0].ToStatus != StatusOpen ||
		stored.History[1].FromStatus != StatusOpen || stored.History[1].ToStatus != StatusInvestigating ||
		stored.History[2].FromStatus != StatusInvestigating || stored.History[2].ToStatus != StatusResolved ||
		stored.History[2].EvidenceRef != "ledger_tx:4242" {
		t.Fatalf("unexpected audit trail: %+v", stored.History)
	}

	// Mutating returned copy must not mutate internal queue state.
	stored.Evidence.Ledger.Amount = 0
	stored.Evidence.ChainReceipts[0].Amount = 0
	reRead, err := eng.Queue().Get(brk.ID)
	if err != nil {
		t.Fatalf("Get failed: %v", err)
	}
	if reRead.Evidence.Ledger.Amount != 1_000_000 || reRead.Evidence.ChainReceipts[0].Amount != 900_000 {
		t.Fatalf("internal evidence was mutated through returned copy")
	}

	// Re-transitioning a resolved break must be rejected.
	if _, err := eng.Queue().StartInvestigation(brk.ID, "ops@tsix.dev", "reopen"); !errors.Is(err, ErrInvalidTransition) {
		t.Fatalf("expected ErrInvalidTransition for resolved->investigating, got %v", err)
	}

	// If the mismatch still exists on a later run after resolution, a new open
	// break is appended while keeping the resolved record intact.
	*now = now.Add(10 * time.Minute)
	recur := eng.Reconcile(ledger, chain, nil)
	if recur.OpenedCount != 1 {
		t.Fatalf("expected recurring mismatch after resolution to open a new break, got opened=%d", recur.OpenedCount)
	}
	if recur.Breaks[0].ID == brk.ID {
		t.Fatalf("re-opened break must have a new ID distinct from resolved break %s", brk.ID)
	}

	summary := eng.Queue().Summary()
	if summary.Total != 2 ||
		summary.CountsByStatus[StatusResolved] != 1 ||
		summary.CountsByStatus[StatusOpen] != 1 ||
		summary.CountsByKind[BreakAmountMismatch] != 2 ||
		summary.OpenByKind[BreakAmountMismatch] != 1 {
		t.Fatalf("unexpected queue summary: %+v", summary)
	}

	if _, err := eng.Queue().Get("brk_nonexistent"); !errors.Is(err, ErrBreakNotFound) {
		t.Fatalf("expected ErrBreakNotFound, got %v", err)
	}
}
