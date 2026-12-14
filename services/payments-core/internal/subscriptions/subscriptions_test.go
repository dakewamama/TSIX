package subscriptions

import (
	"context"
	"errors"
	"fmt"
	"testing"
	"time"
)

const (
	testDevnetUSDCMint = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU"
	testPlanPDA        = "De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44"
	testDelegationPDA  = "7vCfh4uS6pr8G5GmoMJ7XXFAhk2KdebGtuJ17pEPSpJ3"
)

type stubCharger struct {
	calls []ChargeRequest
	fn    func(ctx context.Context, req ChargeRequest) (ChargeResult, error)
}

func (s *stubCharger) Charge(ctx context.Context, req ChargeRequest) (ChargeResult, error) {
	s.calls = append(s.calls, req)
	if s.fn == nil {
		return ChargeResult{
			Outcome:     ChargeConfirmed,
			TxSignature: fmt.Sprintf("sig-%s-%d", req.IdempotencyKey, len(s.calls)),
		}, nil
	}
	return s.fn(ctx, req)
}

func newTestPlan(id string) Plan {
	return Plan{
		ID:                 id,
		MerchantID:         "merch-1",
		Name:               "Pro Monthly",
		Amount:             10_500_000, // 10.00 USDC invoice + 0.50 USDC keeper fee
		KeeperFee:          500_000,
		Mint:               testDevnetUSDCMint,
		Network:            NetworkDevnet,
		TokenProgram:       TokenProgramID,
		PlanPDA:            testPlanPDA,
		IntervalSeconds:    30 * 24 * 3600,
		MaxRetries:         2,
		GracePeriodSeconds: 0,
	}
}

func TestHappyPathMultiCycleBilling(t *testing.T) {
	ctx := context.Background()
	store := NewMemoryStore()
	charger := &stubCharger{}
	runner, err := NewBillingRunner(store, charger)
	if err != nil {
		t.Fatalf("NewBillingRunner: %v", err)
	}

	plan, err := runner.CreatePlan(ctx, newTestPlan("plan-pro"))
	if err != nil {
		t.Fatalf("CreatePlan: %v", err)
	}
	if plan.InvoiceAmount() != 10_000_000 {
		t.Fatalf("InvoiceAmount = %d, want 10000000", plan.InvoiceAmount())
	}

	t0 := time.Date(2026, 12, 1, 0, 0, 0, 0, time.UTC)
	sub, err := runner.Subscribe(ctx, "sub-1", plan.ID, "subscriber-wallet-1", testDelegationPDA, t0)
	if err != nil {
		t.Fatalf("Subscribe: %v", err)
	}

	if err := CheckKeeperFeeBound(sub, 500_000); err != nil {
		t.Fatalf("CheckKeeperFeeBound at exact fee failed: %v", err)
	}
	if err := CheckKeeperFeeBound(sub, 500_001); !errors.Is(err, ErrKeeperFeeExceeded) {
		t.Fatalf("CheckKeeperFeeBound over fee = %v, want ErrKeeperFeeExceeded", err)
	}

	interval := time.Duration(plan.IntervalSeconds) * time.Second
	for cycle := uint64(0); cycle < 3; cycle++ {
		now := t0.Add(time.Duration(cycle) * interval)
		report, err := runner.RunDue(ctx, now)
		if err != nil {
			t.Fatalf("cycle %d RunDue: %v", cycle, err)
		}
		if report.Charged != 1 || report.Processed != 1 {
			t.Fatalf("cycle %d report = %+v, want Charged=1 Processed=1", cycle, report)
		}
		expectedKey := fmt.Sprintf("sub:sub-1:cycle:%d", cycle)
		if report.Actions[0].IdempotencyKey != expectedKey {
			t.Fatalf("cycle %d key = %q, want %q", cycle, report.Actions[0].IdempotencyKey, expectedKey)
		}

		// Calling RunDue again at the same timestamp must not charge again.
		repeat, err := runner.RunDue(ctx, now)
		if err != nil {
			t.Fatalf("cycle %d repeat RunDue: %v", cycle, err)
		}
		if repeat.Processed != 0 || repeat.Charged != 0 {
			t.Fatalf("cycle %d repeat report = %+v, want 0 processed", cycle, repeat)
		}
	}

	if len(charger.calls) != 3 {
		t.Fatalf("charger calls = %d, want 3", len(charger.calls))
	}
	for i, req := range charger.calls {
		wantKey := fmt.Sprintf("sub:sub-1:cycle:%d", i)
		if req.IdempotencyKey != wantKey {
			t.Errorf("call %d idempotency key = %q, want %q", i, req.IdempotencyKey, wantKey)
		}
		if req.Amount != 10_500_000 || req.KeeperFee != 500_000 {
			t.Errorf("call %d amounts = (%d, %d), want (10500000, 500000)", i, req.Amount, req.KeeperFee)
		}
	}

	gotSub, err := store.GetSubscription(ctx, "sub-1")
	if err != nil {
		t.Fatalf("GetSubscription: %v", err)
	}
	if gotSub.Status != StatusActive {
		t.Fatalf("status = %s, want active", gotSub.Status)
	}
	if gotSub.PeriodIndex != 3 {
		t.Fatalf("PeriodIndex = %d, want 3", gotSub.PeriodIndex)
	}
	wantNext := t0.Add(3 * interval)
	if !gotSub.NextBillingAt.Equal(wantNext) {
		t.Fatalf("NextBillingAt = %v, want %v", gotSub.NextBillingAt, wantNext)
	}
	cycles, err := store.ListCyclesBySubscription(ctx, "sub-1")
	if err != nil {
		t.Fatalf("ListCyclesBySubscription: %v", err)
	}
	if len(cycles) != 3 {
		t.Fatalf("cycles count = %d, want 3", len(cycles))
	}
}

func TestIdempotentRetryNeverDoubleCharges(t *testing.T) {
	ctx := context.Background()
	store := NewMemoryStore()
	attempt := 0
	charger := &stubCharger{
		fn: func(_ context.Context, req ChargeRequest) (ChargeResult, error) {
			attempt++
			if attempt == 1 {
				return ChargeResult{Outcome: ChargeFailed, FailureReason: "insufficient_funds"}, ErrChargeFailed
			}
			return ChargeResult{Outcome: ChargeConfirmed, TxSignature: "sig-recovered"}, nil
		},
	}
	runner, err := NewBillingRunner(store, charger)
	if err != nil {
		t.Fatalf("NewBillingRunner: %v", err)
	}
	plan, err := runner.CreatePlan(ctx, newTestPlan("plan-retry"))
	if err != nil {
		t.Fatalf("CreatePlan: %v", err)
	}
	t0 := time.Date(2026, 12, 1, 0, 0, 0, 0, time.UTC)
	if _, err := runner.Subscribe(ctx, "sub-retry", plan.ID, "wallet-r", "", t0); err != nil {
		t.Fatalf("Subscribe: %v", err)
	}

	// Attempt 1 fails -> past_due, PeriodIndex remains 0.
	r1, err := runner.RunDue(ctx, t0)
	if err != nil {
		t.Fatalf("RunDue 1: %v", err)
	}
	if r1.PastDue != 1 {
		t.Fatalf("RunDue 1 PastDue = %d, want 1", r1.PastDue)
	}

	// Attempt 2 retries with the exact same idempotency key and succeeds.
	r2, err := runner.RunDue(ctx, t0.Add(time.Hour))
	if err != nil {
		t.Fatalf("RunDue 2: %v", err)
	}
	if r2.Charged != 1 {
		t.Fatalf("RunDue 2 Charged = %d, want 1", r2.Charged)
	}
	if len(charger.calls) != 2 {
		t.Fatalf("charger calls = %d, want 2", len(charger.calls))
	}
	if charger.calls[0].IdempotencyKey != "sub:sub-retry:cycle:0" || charger.calls[1].IdempotencyKey != "sub:sub-retry:cycle:0" {
		t.Fatalf("retry keys = %q, %q; want both sub:sub-retry:cycle:0", charger.calls[0].IdempotencyKey, charger.calls[1].IdempotencyKey)
	}

	// Simulate crash recovery where cycle 1 is already confirmed in store while subscription cursor lagged behind.
	sub, err := store.GetSubscription(ctx, "sub-retry")
	if err != nil {
		t.Fatalf("GetSubscription: %v", err)
	}
	if sub.Status != StatusActive || sub.PeriodIndex != 1 {
		t.Fatalf("sub after recovery = (%s, period %d), want (active, period 1)", sub.Status, sub.PeriodIndex)
	}
	preConfirmedKey := CycleIdempotencyKey("sub-retry", 1)
	if err := store.UpsertCycle(ctx, BillingCycle{
		IdempotencyKey: preConfirmedKey,
		SubscriptionID: "sub-retry",
		PlanID:         plan.ID,
		PeriodIndex:    1,
		Amount:         sub.Amount,
		Mint:           sub.Mint,
		Network:        sub.Network,
		Status:         CycleConfirmed,
		TxSignature:    "sig-already-landed",
		ScheduledAt:    sub.NextBillingAt,
	}); err != nil {
		t.Fatalf("UpsertCycle: %v", err)
	}

	action, err := runner.ProcessSubscription(ctx, "sub-retry", sub.NextBillingAt)
	if err != nil {
		t.Fatalf("ProcessSubscription on pre-confirmed cycle: %v", err)
	}
	if action.Kind != ActionSkippedConfirmed {
		t.Fatalf("action.Kind = %s, want %s", action.Kind, ActionSkippedConfirmed)
	}
	if len(charger.calls) != 2 {
		t.Fatalf("charger must not be called for already-confirmed cycle; calls = %d", len(charger.calls))
	}
	repaired, _ := store.GetSubscription(ctx, "sub-retry")
	if repaired.PeriodIndex != 2 {
		t.Fatalf("repaired PeriodIndex = %d, want 2", repaired.PeriodIndex)
	}
}

func TestTimeoutMarksUnresolvedAndBlocksRecharge(t *testing.T) {
	ctx := context.Background()
	store := NewMemoryStore()
	charger := &stubCharger{
		fn: func(_ context.Context, _ ChargeRequest) (ChargeResult, error) {
			return ChargeResult{}, context.DeadlineExceeded
		},
	}
	runner, err := NewBillingRunner(store, charger)
	if err != nil {
		t.Fatalf("NewBillingRunner: %v", err)
	}
	plan, err := runner.CreatePlan(ctx, newTestPlan("plan-timeout"))
	if err != nil {
		t.Fatalf("CreatePlan: %v", err)
	}
	t0 := time.Date(2026, 12, 1, 0, 0, 0, 0, time.UTC)
	if _, err := runner.Subscribe(ctx, "sub-timeout", plan.ID, "wallet-t", "", t0); err != nil {
		t.Fatalf("Subscribe: %v", err)
	}

	// First run times out -> cycle becomes unresolved, NextBillingAt and PeriodIndex do not advance.
	r1, err := runner.RunDue(ctx, t0)
	if err != nil {
		t.Fatalf("RunDue 1: %v", err)
	}
	if r1.Unresolved != 1 || r1.Actions[0].Kind != ActionMarkedUnresolved {
		t.Fatalf("RunDue 1 = %+v, want MarkedUnresolved", r1)
	}
	sub1, _ := store.GetSubscription(ctx, "sub-timeout")
	if sub1.PeriodIndex != 0 || !sub1.NextBillingAt.Equal(t0) {
		t.Fatalf("sub advanced on unresolved: period=%d next=%v", sub1.PeriodIndex, sub1.NextBillingAt)
	}

	// Subsequent runs MUST NOT call Charger.Charge again or create a new cycle key.
	r2, err := runner.RunDue(ctx, t0.Add(2*time.Hour))
	if err != nil {
		t.Fatalf("RunDue 2: %v", err)
	}
	if r2.Unresolved != 1 || r2.Actions[0].Kind != ActionBlockedUnresolved {
		t.Fatalf("RunDue 2 = %+v, want BlockedUnresolved", r2)
	}
	if len(charger.calls) != 1 {
		t.Fatalf("charger calls = %d, want 1 (blocked while unresolved)", len(charger.calls))
	}

	// Reconcile unresolved cycle as confirmed -> advances PeriodIndex and NextBillingAt.
	key := CycleIdempotencyKey("sub-timeout", 0)
	resAction, err := runner.ResolveCycle(ctx, key, ChargeConfirmed, "sig-confirmed-later", "", t0.Add(3*time.Hour))
	if err != nil {
		t.Fatalf("ResolveCycle: %v", err)
	}
	if resAction.CycleStatus != CycleConfirmed || resAction.Status != StatusActive {
		t.Fatalf("ResolveCycle action = %+v", resAction)
	}
	sub2, _ := store.GetSubscription(ctx, "sub-timeout")
	wantNext := t0.Add(time.Duration(plan.IntervalSeconds) * time.Second)
	if sub2.PeriodIndex != 1 || !sub2.NextBillingAt.Equal(wantNext) {
		t.Fatalf("sub after resolve: period=%d next=%v, want period=1 next=%v", sub2.PeriodIndex, sub2.NextBillingAt, wantNext)
	}

	// Resolving an already-confirmed cycle must fail.
	if _, err := runner.ResolveCycle(ctx, key, ChargeConfirmed, "sig-2", "", t0.Add(4*time.Hour)); !errors.Is(err, ErrCycleNotUnresolved) {
		t.Fatalf("re-resolve err = %v, want ErrCycleNotUnresolved", err)
	}
}

func TestDunningPastDueToCanceledByMaxRetries(t *testing.T) {
	ctx := context.Background()
	store := NewMemoryStore()
	charger := &stubCharger{
		fn: func(_ context.Context, _ ChargeRequest) (ChargeResult, error) {
			return ChargeResult{Outcome: ChargeFailed}, ErrDelegateOverwritten
		},
	}
	runner, err := NewBillingRunner(store, charger)
	if err != nil {
		t.Fatalf("NewBillingRunner: %v", err)
	}
	plan := newTestPlan("plan-dunning")
	plan.MaxRetries = 2
	if _, err := runner.CreatePlan(ctx, plan); err != nil {
		t.Fatalf("CreatePlan: %v", err)
	}
	t0 := time.Date(2026, 12, 1, 0, 0, 0, 0, time.UTC)
	if _, err := runner.Subscribe(ctx, "sub-dun", plan.ID, "wallet-d", "", t0); err != nil {
		t.Fatalf("Subscribe: %v", err)
	}

	// Attempt 1 (initial failure) -> past_due.
	r1, err := runner.RunDue(ctx, t0)
	if err != nil {
		t.Fatalf("RunDue 1: %v", err)
	}
	if r1.PastDue != 1 || r1.Actions[0].Status != StatusPastDue {
		t.Fatalf("RunDue 1 = %+v, want past_due", r1)
	}
	c1, _ := store.GetCycle(ctx, "sub:sub-dun:cycle:0")
	if c1.FailureReason != "delegate_overwritten" {
		t.Fatalf("FailureReason = %q, want delegate_overwritten", c1.FailureReason)
	}

	// Attempt 2 (retry 1) -> still past_due.
	r2, err := runner.RunDue(ctx, t0.Add(time.Hour))
	if err != nil {
		t.Fatalf("RunDue 2: %v", err)
	}
	if r2.PastDue != 1 || r2.Actions[0].Status != StatusPastDue {
		t.Fatalf("RunDue 2 = %+v, want past_due", r2)
	}

	// Attempt 3 (retry 2 exceeds MaxRetries=2) -> canceled.
	r3, err := runner.RunDue(ctx, t0.Add(2*time.Hour))
	if err != nil {
		t.Fatalf("RunDue 3: %v", err)
	}
	if r3.Canceled != 1 || r3.Actions[0].Kind != ActionCanceledDunning || r3.Actions[0].Status != StatusCanceled {
		t.Fatalf("RunDue 3 = %+v, want canceled by dunning", r3)
	}

	// Subsequent runs never bill canceled subscriptions.
	r4, err := runner.RunDue(ctx, t0.Add(3*time.Hour))
	if err != nil {
		t.Fatalf("RunDue 4: %v", err)
	}
	if r4.Processed != 0 || len(charger.calls) != 3 {
		t.Fatalf("canceled sub was processed or charged again: report=%+v calls=%d", r4, len(charger.calls))
	}
}

func TestDunningCancelsOnGracePeriodExpiry(t *testing.T) {
	ctx := context.Background()
	store := NewMemoryStore()
	charger := &stubCharger{
		fn: func(_ context.Context, _ ChargeRequest) (ChargeResult, error) {
			return ChargeResult{Outcome: ChargeFailed, FailureReason: "insufficient_funds"}, ErrChargeFailed
		},
	}
	runner, err := NewBillingRunner(store, charger)
	if err != nil {
		t.Fatalf("NewBillingRunner: %v", err)
	}
	plan := newTestPlan("plan-grace")
	plan.MaxRetries = 10
	plan.GracePeriodSeconds = 3600
	if _, err := runner.CreatePlan(ctx, plan); err != nil {
		t.Fatalf("CreatePlan: %v", err)
	}
	t0 := time.Date(2026, 12, 1, 0, 0, 0, 0, time.UTC)
	if _, err := runner.Subscribe(ctx, "sub-grace", plan.ID, "wallet-g", "", t0); err != nil {
		t.Fatalf("Subscribe: %v", err)
	}

	// Failure at t0 -> past_due.
	r1, err := runner.RunDue(ctx, t0)
	if err != nil || r1.PastDue != 1 {
		t.Fatalf("RunDue 1 = (%+v, %v), want PastDue=1", r1, err)
	}

	// Failure at t0 + 3600s -> grace expired -> canceled even though MaxRetries=10 not reached.
	r2, err := runner.RunDue(ctx, t0.Add(time.Hour))
	if err != nil || r2.Canceled != 1 {
		t.Fatalf("RunDue 2 = (%+v, %v), want Canceled=1", r2, err)
	}
}

func TestPauseResumeAndExplicitCancellation(t *testing.T) {
	ctx := context.Background()
	store := NewMemoryStore()
	charger := &stubCharger{}
	runner, err := NewBillingRunner(store, charger)
	if err != nil {
		t.Fatalf("NewBillingRunner: %v", err)
	}
	plan, err := runner.CreatePlan(ctx, newTestPlan("plan-life"))
	if err != nil {
		t.Fatalf("CreatePlan: %v", err)
	}
	t0 := time.Date(2026, 12, 1, 0, 0, 0, 0, time.UTC)
	if _, err := runner.Subscribe(ctx, "sub-life", plan.ID, "wallet-l", "", t0); err != nil {
		t.Fatalf("Subscribe: %v", err)
	}

	// Pause prevents billing.
	paused, err := runner.Pause(ctx, "sub-life", t0)
	if err != nil || paused.Status != StatusPaused {
		t.Fatalf("Pause = (%+v, %v), want paused", paused, err)
	}
	if _, err := runner.Pause(ctx, "sub-life", t0); !errors.Is(err, ErrInvalidTransition) {
		t.Fatalf("double Pause err = %v, want ErrInvalidTransition", err)
	}
	rPaused, err := runner.RunDue(ctx, t0.Add(48*time.Hour))
	if err != nil || rPaused.Processed != 0 || len(charger.calls) != 0 {
		t.Fatalf("paused sub billed: report=%+v calls=%d", rPaused, len(charger.calls))
	}

	// Resume restores active and bills cycle 0.
	resumeAt := t0.Add(72 * time.Hour)
	resumed, err := runner.Resume(ctx, "sub-life", resumeAt)
	if err != nil || resumed.Status != StatusActive {
		t.Fatalf("Resume = (%+v, %v), want active", resumed, err)
	}
	rResumed, err := runner.RunDue(ctx, resumeAt)
	if err != nil || rResumed.Charged != 1 {
		t.Fatalf("RunDue after resume = (%+v, %v), want Charged=1", rResumed, err)
	}

	// Unilateral CancelModeEndOfPeriod cancels at next period boundary without charging cycle 1.
	if _, err := runner.Cancel(ctx, "sub-life", CancelModeEndOfPeriod, resumeAt.Add(time.Hour)); err != nil {
		t.Fatalf("Cancel end_of_period: %v", err)
	}
	nextBoundary := resumeAt.Add(time.Duration(plan.IntervalSeconds) * time.Second)
	rEnd, err := runner.RunDue(ctx, nextBoundary)
	if err != nil || rEnd.Canceled != 1 || rEnd.Actions[0].Kind != ActionCanceledPeriodEnd {
		t.Fatalf("RunDue at period end = (%+v, %v), want ActionCanceledPeriodEnd", rEnd, err)
	}
	if len(charger.calls) != 1 {
		t.Fatalf("end-of-period cancel must not charge next cycle; calls=%d", len(charger.calls))
	}

	// Canceled subscriptions reject pause, resume, cancel, and direct ProcessSubscription.
	if _, err := runner.Pause(ctx, "sub-life", nextBoundary); !errors.Is(err, ErrAlreadyCanceled) {
		t.Fatalf("Pause canceled err = %v, want ErrAlreadyCanceled", err)
	}
	if _, err := runner.Resume(ctx, "sub-life", nextBoundary); !errors.Is(err, ErrAlreadyCanceled) {
		t.Fatalf("Resume canceled err = %v, want ErrAlreadyCanceled", err)
	}
	if _, err := runner.Cancel(ctx, "sub-life", CancelModeImmediate, nextBoundary); !errors.Is(err, ErrAlreadyCanceled) {
		t.Fatalf("Cancel canceled err = %v, want ErrAlreadyCanceled", err)
	}
	act, err := runner.ProcessSubscription(ctx, "sub-life", nextBoundary.Add(24*time.Hour))
	if err != nil || act.Kind != ActionSkippedInactive {
		t.Fatalf("ProcessSubscription on canceled = (%+v, %v), want ActionSkippedInactive", act, err)
	}

	// Immediate cancellation stops billing right away.
	if _, err := runner.Subscribe(ctx, "sub-imm", plan.ID, "wallet-imm", "", t0); err != nil {
		t.Fatalf("Subscribe imm: %v", err)
	}
	imm, err := runner.Cancel(ctx, "sub-imm", CancelModeImmediate, t0)
	if err != nil || imm.Status != StatusCanceled || imm.CancelMode != CancelModeImmediate {
		t.Fatalf("Cancel immediate = (%+v, %v)", imm, err)
	}
	rImm, err := runner.RunDue(ctx, t0)
	if err != nil || rImm.Processed != 0 || len(charger.calls) != 1 {
		t.Fatalf("immediately canceled sub billed: report=%+v calls=%d", rImm, len(charger.calls))
	}
}

func TestValidationRejectsInvalidMainnetAndSymbols(t *testing.T) {
	ctx := context.Background()
	store := NewMemoryStore()
	runner, err := NewBillingRunner(store, &stubCharger{})
	if err != nil {
		t.Fatalf("NewBillingRunner: %v", err)
	}

	cases := []struct {
		name    string
		mutate  func(*Plan)
		wantErr error
	}{
		{
			name:    "reject currency symbol USDC",
			mutate:  func(p *Plan) { p.Mint = "USDC" },
			wantErr: ErrSymbolNotAllowed,
		},
		{
			name:    "reject currency symbol SOL",
			mutate:  func(p *Plan) { p.Mint = "SOL" },
			wantErr: ErrSymbolNotAllowed,
		},
		{
			name:    "reject invalid base58 mint",
			mutate:  func(p *Plan) { p.Mint = "0OIl_not_a_valid_solana_mint_address_0000" },
			wantErr: ErrInvalidMint,
		},
		{
			name:    "reject mainnet",
			mutate:  func(p *Plan) { p.Network = "mainnet" },
			wantErr: ErrMainnetForbidden,
		},
		{
			name:    "reject mainnet-beta",
			mutate:  func(p *Plan) { p.Network = "mainnet-beta" },
			wantErr: ErrMainnetForbidden,
		},
		{
			name:    "reject unknown network testnet",
			mutate:  func(p *Plan) { p.Network = "testnet" },
			wantErr: ErrInvalidNetwork,
		},
		{
			name:    "reject zero amount",
			mutate:  func(p *Plan) { p.Amount = 0 },
			wantErr: ErrInvalidAmount,
		},
		{
			name:    "reject keeper fee exceeding amount",
			mutate:  func(p *Plan) { p.KeeperFee = p.Amount + 1 },
			wantErr: ErrInvalidKeeperFee,
		},
		{
			name:    "reject non-positive interval",
			mutate:  func(p *Plan) { p.IntervalSeconds = 0 },
			wantErr: ErrInvalidInterval,
		},
		{
			name:    "reject negative max retries",
			mutate:  func(p *Plan) { p.MaxRetries = -1 },
			wantErr: ErrInvalidMaxRetries,
		},
		{
			name:    "reject negative grace period",
			mutate:  func(p *Plan) { p.GracePeriodSeconds = -1 },
			wantErr: ErrInvalidGracePeriod,
		},
		{
			name:    "reject unsupported token program",
			mutate:  func(p *Plan) { p.TokenProgram = "11111111111111111111111111111111" },
			wantErr: ErrInvalidTokenProgram,
		},
	}

	for i, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			p := newTestPlan(fmt.Sprintf("plan-bad-%d", i))
			tc.mutate(&p)
			_, err := runner.CreatePlan(ctx, p)
			if !errors.Is(err, tc.wantErr) {
				t.Fatalf("CreatePlan error = %v, want %v", err, tc.wantErr)
			}
		})
	}

	// Verify localnet + Token-2022 is accepted.
	localPlan := newTestPlan("plan-localnet")
	localPlan.Network = NetworkLocalnet
	localPlan.TokenProgram = Token2022ProgramID
	if _, err := runner.CreatePlan(ctx, localPlan); err != nil {
		t.Fatalf("CreatePlan localnet Token-2022 failed: %v", err)
	}
}
