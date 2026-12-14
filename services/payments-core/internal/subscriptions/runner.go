package subscriptions

import (
	"context"
	"errors"
	"fmt"
	"time"
)

// ChargeOutcome classifies the finality of a single billing cycle pull attempt.
type ChargeOutcome string

const (
	ChargeConfirmed  ChargeOutcome = "confirmed"
	ChargeFailed     ChargeOutcome = "failed"
	ChargeUnresolved ChargeOutcome = "unresolved"
)

// ChargeRequest is passed to a Charger implementation to execute one full-cycle pull.
type ChargeRequest struct {
	IdempotencyKey string
	SubscriptionID string
	PlanID         string
	MerchantID     string
	Subscriber     string
	PeriodIndex    uint64
	Amount         uint64
	KeeperFee      uint64
	Mint           string
	Network        string
	TokenProgram   string
	DelegationPDA  string
	ScheduledAt    time.Time
}

// ChargeResult reports the outcome of a Charge call.
type ChargeResult struct {
	Outcome       ChargeOutcome
	TxSignature   string
	FailureReason string
}

// Charger executes a single recurring pull against Solana Subscriptions (or a test double).
type Charger interface {
	Charge(ctx context.Context, req ChargeRequest) (ChargeResult, error)
}

// ActionKind summarizes what BillingRunner did for one subscription during a pass.
type ActionKind string

const (
	ActionCharged           ActionKind = "charged"
	ActionSkippedNotDue     ActionKind = "skipped_not_due"
	ActionSkippedInactive   ActionKind = "skipped_inactive"
	ActionSkippedConfirmed  ActionKind = "skipped_already_confirmed"
	ActionBlockedUnresolved ActionKind = "blocked_unresolved"
	ActionMarkedUnresolved  ActionKind = "marked_unresolved"
	ActionMarkedPastDue     ActionKind = "marked_past_due"
	ActionCanceledDunning   ActionKind = "canceled_dunning"
	ActionCanceledPeriodEnd ActionKind = "canceled_period_end"
)

// CycleAction describes the outcome of processing one subscription.
type CycleAction struct {
	SubscriptionID string
	PeriodIndex    uint64
	IdempotencyKey string
	Kind           ActionKind
	Status         SubscriptionStatus
	CycleStatus    CycleStatus
	TxSignature    string
	Err            error
}

// RunReport aggregates all actions taken during RunDue.
type RunReport struct {
	Processed  int
	Charged    int
	PastDue    int
	Unresolved int
	Canceled   int
	Skipped    int
	Actions    []CycleAction
}

// BillingRunner manages subscription lifecycle transitions and executes due billing cycles.
type BillingRunner struct {
	store   Store
	charger Charger
}

func NewBillingRunner(store Store, charger Charger) (*BillingRunner, error) {
	if store == nil {
		return nil, ErrNilStore
	}
	if charger == nil {
		return nil, ErrNilCharger
	}
	return &BillingRunner{
		store:   store,
		charger: charger,
	}, nil
}

// CreatePlan validates and stores a new billing plan.
func (r *BillingRunner) CreatePlan(ctx context.Context, plan Plan) (Plan, error) {
	if err := plan.Validate(); err != nil {
		return Plan{}, err
	}
	if plan.CreatedAt.IsZero() {
		plan.CreatedAt = time.Now().UTC()
	}
	if err := r.store.CreatePlan(ctx, plan); err != nil {
		return Plan{}, err
	}
	return plan, nil
}

// Subscribe creates an active subscription snapshotting the plan's immutable terms (ADR 0016).
func (r *BillingRunner) Subscribe(
	ctx context.Context,
	subID string,
	planID string,
	subscriber string,
	delegationPDA string,
	startAt time.Time,
) (Subscription, error) {
	plan, err := r.store.GetPlan(ctx, planID)
	if err != nil {
		return Subscription{}, err
	}
	now := startAt.UTC()
	if now.IsZero() {
		now = time.Now().UTC()
	}
	sub := Subscription{
		ID:                 subID,
		PlanID:             plan.ID,
		MerchantID:         plan.MerchantID,
		Subscriber:         subscriber,
		Amount:             plan.Amount,
		KeeperFee:          plan.KeeperFee,
		Mint:               plan.Mint,
		Network:            plan.Network,
		TokenProgram:       plan.TokenProgram,
		DelegationPDA:      delegationPDA,
		IntervalSeconds:    plan.IntervalSeconds,
		MaxRetries:         plan.MaxRetries,
		GracePeriodSeconds: plan.GracePeriodSeconds,
		Status:             StatusActive,
		PeriodIndex:        0,
		NextBillingAt:      now,
		CreatedAt:          now,
		UpdatedAt:          now,
	}
	if err := r.store.CreateSubscription(ctx, sub); err != nil {
		return Subscription{}, err
	}
	return sub, nil
}

// Pause transitions an active or past_due subscription to paused.
func (r *BillingRunner) Pause(ctx context.Context, subID string, now time.Time) (Subscription, error) {
	sub, err := r.store.GetSubscription(ctx, subID)
	if err != nil {
		return Subscription{}, err
	}
	if sub.Status == StatusCanceled {
		return Subscription{}, fmt.Errorf("%w: cannot pause canceled subscription", ErrAlreadyCanceled)
	}
	if sub.Status != StatusActive && sub.Status != StatusPastDue {
		return Subscription{}, fmt.Errorf("%w: cannot pause from %s", ErrInvalidTransition, sub.Status)
	}
	ts := now.UTC()
	sub.Status = StatusPaused
	sub.PausedAt = &ts
	sub.UpdatedAt = ts
	if err := r.store.UpdateSubscription(ctx, sub); err != nil {
		return Subscription{}, err
	}
	return sub, nil
}

// Resume transitions a paused subscription back to active.
func (r *BillingRunner) Resume(ctx context.Context, subID string, now time.Time) (Subscription, error) {
	sub, err := r.store.GetSubscription(ctx, subID)
	if err != nil {
		return Subscription{}, err
	}
	if sub.Status == StatusCanceled {
		return Subscription{}, fmt.Errorf("%w: cannot resume canceled subscription", ErrAlreadyCanceled)
	}
	if sub.Status != StatusPaused {
		return Subscription{}, fmt.Errorf("%w: cannot resume from %s", ErrInvalidTransition, sub.Status)
	}
	ts := now.UTC()
	sub.Status = StatusActive
	sub.PausedAt = nil
	sub.PastDueSince = nil
	sub.RetryCount = 0
	// Avoid charging missed periods accumulated while paused unless an unresolved cycle exists.
	key := CycleIdempotencyKey(sub.ID, sub.PeriodIndex)
	existing, cycleErr := r.store.GetCycle(ctx, key)
	hasUnresolved := cycleErr == nil && existing.Status == CycleUnresolved
	if !hasUnresolved && sub.NextBillingAt.Before(ts) {
		sub.NextBillingAt = ts
	}
	sub.UpdatedAt = ts
	if err := r.store.UpdateSubscription(ctx, sub); err != nil {
		return Subscription{}, err
	}
	return sub, nil
}

// Cancel transitions a subscription according to ADR 0016 cancellation semantics:
// CancelModeImmediate (CancelSubscriptionNow), CancelModeAuthorityRevoked (RevokeSubscriptionAuthority),
// or CancelModeEndOfPeriod (unilateral CancelSubscription).
func (r *BillingRunner) Cancel(ctx context.Context, subID string, mode CancellationMode, now time.Time) (Subscription, error) {
	sub, err := r.store.GetSubscription(ctx, subID)
	if err != nil {
		return Subscription{}, err
	}
	if sub.Status == StatusCanceled {
		return Subscription{}, ErrAlreadyCanceled
	}
	ts := now.UTC()
	switch mode {
	case CancelModeImmediate, CancelModeAuthorityRevoked:
		sub.Status = StatusCanceled
		sub.CancelAtPeriodEnd = false
		sub.CancelMode = mode
		sub.CanceledAt = &ts
		sub.UpdatedAt = ts
	case CancelModeEndOfPeriod:
		if sub.Status == StatusPaused {
			sub.Status = StatusCanceled
			sub.CancelAtPeriodEnd = false
			sub.CancelMode = mode
			sub.CanceledAt = &ts
			sub.UpdatedAt = ts
		} else {
			sub.CancelAtPeriodEnd = true
			sub.CancelMode = mode
			sub.UpdatedAt = ts
		}
	default:
		return Subscription{}, fmt.Errorf("%w: %q", ErrInvalidCancelMode, mode)
	}
	if err := r.store.UpdateSubscription(ctx, sub); err != nil {
		return Subscription{}, err
	}
	return sub, nil
}

// RunDue processes every due active or past_due subscription at timestamp now.
func (r *BillingRunner) RunDue(ctx context.Context, now time.Time) (RunReport, error) {
	due, err := r.store.ListDueSubscriptions(ctx, now.UTC())
	if err != nil {
		return RunReport{}, err
	}
	report := RunReport{
		Actions: make([]CycleAction, 0, len(due)),
	}
	for _, sub := range due {
		action, err := r.ProcessSubscription(ctx, sub.ID, now)
		if err != nil {
			return report, err
		}
		report.Processed++
		report.Actions = append(report.Actions, action)
		switch action.Kind {
		case ActionCharged:
			report.Charged++
		case ActionMarkedPastDue:
			report.PastDue++
		case ActionMarkedUnresolved, ActionBlockedUnresolved:
			report.Unresolved++
		case ActionCanceledDunning, ActionCanceledPeriodEnd:
			report.Canceled++
		default:
			report.Skipped++
		}
	}
	return report, nil
}

// ProcessSubscription evaluates and executes at most one due cycle for a single subscription.
func (r *BillingRunner) ProcessSubscription(ctx context.Context, subID string, now time.Time) (CycleAction, error) {
	ts := now.UTC()
	sub, err := r.store.GetSubscription(ctx, subID)
	if err != nil {
		return CycleAction{}, err
	}
	key := CycleIdempotencyKey(sub.ID, sub.PeriodIndex)
	if sub.Status == StatusCanceled || sub.Status == StatusPaused {
		return CycleAction{
			SubscriptionID: sub.ID,
			PeriodIndex:    sub.PeriodIndex,
			IdempotencyKey: key,
			Kind:           ActionSkippedInactive,
			Status:         sub.Status,
		}, nil
	}
	if sub.NextBillingAt.After(ts) {
		return CycleAction{
			SubscriptionID: sub.ID,
			PeriodIndex:    sub.PeriodIndex,
			IdempotencyKey: key,
			Kind:           ActionSkippedNotDue,
			Status:         sub.Status,
		}, nil
	}

	// Unilateral end-of-period cancellation ends renewals once the current period ends.
	if sub.CancelAtPeriodEnd && sub.Status == StatusActive {
		sub.Status = StatusCanceled
		sub.CancelAtPeriodEnd = false
		sub.CanceledAt = &ts
		sub.UpdatedAt = ts
		if err := r.store.UpdateSubscription(ctx, sub); err != nil {
			return CycleAction{}, err
		}
		return CycleAction{
			SubscriptionID: sub.ID,
			PeriodIndex:    sub.PeriodIndex,
			IdempotencyKey: key,
			Kind:           ActionCanceledPeriodEnd,
			Status:         sub.Status,
		}, nil
	}

	cycle, cycleErr := r.store.GetCycle(ctx, key)
	if cycleErr != nil && !errors.Is(cycleErr, ErrCycleNotFound) {
		return CycleAction{}, cycleErr
	}
	if cycleErr == nil {
		switch cycle.Status {
		case CycleConfirmed:
			// Already confirmed for this period; never double-charge. Repair subscription cursor if needed.
			sub.PeriodIndex++
			sub.NextBillingAt = sub.NextBillingAt.Add(time.Duration(sub.IntervalSeconds) * time.Second)
			sub.RetryCount = 0
			sub.PastDueSince = nil
			sub.Status = StatusActive
			sub.UpdatedAt = ts
			if err := r.store.UpdateSubscription(ctx, sub); err != nil {
				return CycleAction{}, err
			}
			return CycleAction{
				SubscriptionID: sub.ID,
				PeriodIndex:    cycle.PeriodIndex,
				IdempotencyKey: key,
				Kind:           ActionSkippedConfirmed,
				Status:         sub.Status,
				CycleStatus:    CycleConfirmed,
				TxSignature:    cycle.TxSignature,
			}, nil
		case CycleUnresolved:
			// Ambiguous/timed-out cycle blocks re-charging until explicitly reconciled.
			return CycleAction{
				SubscriptionID: sub.ID,
				PeriodIndex:    sub.PeriodIndex,
				IdempotencyKey: key,
				Kind:           ActionBlockedUnresolved,
				Status:         sub.Status,
				CycleStatus:    CycleUnresolved,
			}, nil
		}
	} else {
		cycle = BillingCycle{
			IdempotencyKey: key,
			SubscriptionID: sub.ID,
			PlanID:         sub.PlanID,
			PeriodIndex:    sub.PeriodIndex,
			Amount:         sub.Amount,
			KeeperFee:      sub.KeeperFee,
			Mint:           sub.Mint,
			Network:        sub.Network,
			Status:         CyclePending,
			ScheduledAt:    sub.NextBillingAt,
		}
	}

	req := ChargeRequest{
		IdempotencyKey: key,
		SubscriptionID: sub.ID,
		PlanID:         sub.PlanID,
		MerchantID:     sub.MerchantID,
		Subscriber:     sub.Subscriber,
		PeriodIndex:    sub.PeriodIndex,
		Amount:         sub.Amount,
		KeeperFee:      sub.KeeperFee,
		Mint:           sub.Mint,
		Network:        sub.Network,
		TokenProgram:   sub.TokenProgram,
		DelegationPDA:  sub.DelegationPDA,
		ScheduledAt:    sub.NextBillingAt,
	}

	res, chargeErr := r.charger.Charge(ctx, req)
	cycle.Attempts++
	cycle.LastAttemptAt = &ts

	outcome := classifyChargeOutcome(res, chargeErr)
	switch outcome {
	case ChargeConfirmed:
		cycle.Status = CycleConfirmed
		cycle.TxSignature = res.TxSignature
		cycle.FailureReason = ""
		cycle.LastError = ""
		cycle.ConfirmedAt = &ts
		if err := r.store.UpsertCycle(ctx, cycle); err != nil {
			return CycleAction{}, err
		}
		sub.PeriodIndex++
		sub.NextBillingAt = sub.NextBillingAt.Add(time.Duration(sub.IntervalSeconds) * time.Second)
		sub.RetryCount = 0
		sub.PastDueSince = nil
		sub.Status = StatusActive
		sub.UpdatedAt = ts
		if err := r.store.UpdateSubscription(ctx, sub); err != nil {
			return CycleAction{}, err
		}
		return CycleAction{
			SubscriptionID: sub.ID,
			PeriodIndex:    cycle.PeriodIndex,
			IdempotencyKey: key,
			Kind:           ActionCharged,
			Status:         sub.Status,
			CycleStatus:    CycleConfirmed,
			TxSignature:    res.TxSignature,
		}, nil

	case ChargeFailed:
		cycle.Status = CycleFailed
		cycle.FailureReason = res.FailureReason
		if cycle.FailureReason == "" && errors.Is(chargeErr, ErrDelegateOverwritten) {
			cycle.FailureReason = "delegate_overwritten"
		}
		if chargeErr != nil {
			cycle.LastError = chargeErr.Error()
		}
		if err := r.store.UpsertCycle(ctx, cycle); err != nil {
			return CycleAction{}, err
		}
		actionKind, err := r.applyFailureDunning(ctx, &sub, ts)
		if err != nil {
			return CycleAction{}, err
		}
		return CycleAction{
			SubscriptionID: sub.ID,
			PeriodIndex:    cycle.PeriodIndex,
			IdempotencyKey: key,
			Kind:           actionKind,
			Status:         sub.Status,
			CycleStatus:    CycleFailed,
			Err:            chargeErr,
		}, nil

	default:
		// Timeout or ambiguous response: leave cycle unresolved and do not advance NextBillingAt or PeriodIndex.
		cycle.Status = CycleUnresolved
		cycle.FailureReason = res.FailureReason
		if chargeErr != nil {
			cycle.LastError = chargeErr.Error()
		}
		if err := r.store.UpsertCycle(ctx, cycle); err != nil {
			return CycleAction{}, err
		}
		sub.UpdatedAt = ts
		if err := r.store.UpdateSubscription(ctx, sub); err != nil {
			return CycleAction{}, err
		}
		return CycleAction{
			SubscriptionID: sub.ID,
			PeriodIndex:    cycle.PeriodIndex,
			IdempotencyKey: key,
			Kind:           ActionMarkedUnresolved,
			Status:         sub.Status,
			CycleStatus:    CycleUnresolved,
			Err:            chargeErr,
		}, nil
	}
}

// ResolveCycle finalizes an unresolved cycle once on-chain finality is confirmed or ruled out.
func (r *BillingRunner) ResolveCycle(
	ctx context.Context,
	idempotencyKey string,
	outcome ChargeOutcome,
	txSignature string,
	failureReason string,
	now time.Time,
) (CycleAction, error) {
	ts := now.UTC()
	cycle, err := r.store.GetCycle(ctx, idempotencyKey)
	if err != nil {
		return CycleAction{}, err
	}
	if cycle.Status != CycleUnresolved {
		return CycleAction{}, fmt.Errorf("%w: cycle status is %s", ErrCycleNotUnresolved, cycle.Status)
	}
	sub, err := r.store.GetSubscription(ctx, cycle.SubscriptionID)
	if err != nil {
		return CycleAction{}, err
	}

	switch outcome {
	case ChargeConfirmed:
		cycle.Status = CycleConfirmed
		cycle.TxSignature = txSignature
		cycle.FailureReason = ""
		cycle.LastError = ""
		cycle.ConfirmedAt = &ts
		cycle.ResolvedAt = &ts
		if err := r.store.UpsertCycle(ctx, cycle); err != nil {
			return CycleAction{}, err
		}
		if sub.PeriodIndex == cycle.PeriodIndex {
			sub.PeriodIndex++
			sub.NextBillingAt = sub.NextBillingAt.Add(time.Duration(sub.IntervalSeconds) * time.Second)
		}
		sub.RetryCount = 0
		sub.PastDueSince = nil
		if sub.Status != StatusCanceled {
			sub.Status = StatusActive
		}
		sub.UpdatedAt = ts
		if err := r.store.UpdateSubscription(ctx, sub); err != nil {
			return CycleAction{}, err
		}
		return CycleAction{
			SubscriptionID: sub.ID,
			PeriodIndex:    cycle.PeriodIndex,
			IdempotencyKey: cycle.IdempotencyKey,
			Kind:           ActionCharged,
			Status:         sub.Status,
			CycleStatus:    CycleConfirmed,
			TxSignature:    txSignature,
		}, nil

	case ChargeFailed:
		cycle.Status = CycleFailed
		cycle.FailureReason = failureReason
		cycle.ResolvedAt = &ts
		if err := r.store.UpsertCycle(ctx, cycle); err != nil {
			return CycleAction{}, err
		}
		actionKind, err := r.applyFailureDunning(ctx, &sub, ts)
		if err != nil {
			return CycleAction{}, err
		}
		return CycleAction{
			SubscriptionID: sub.ID,
			PeriodIndex:    cycle.PeriodIndex,
			IdempotencyKey: cycle.IdempotencyKey,
			Kind:           actionKind,
			Status:         sub.Status,
			CycleStatus:    CycleFailed,
		}, nil

	default:
		return CycleAction{}, fmt.Errorf("%w: resolve outcome must be confirmed or failed", ErrInvalidTransition)
	}
}

func (r *BillingRunner) applyFailureDunning(ctx context.Context, sub *Subscription, now time.Time) (ActionKind, error) {
	sub.RetryCount++
	if sub.PastDueSince == nil {
		ts := now
		sub.PastDueSince = &ts
	}
	retriesExhausted := (sub.MaxRetries == 0 && sub.GracePeriodSeconds == 0) ||
		(sub.MaxRetries > 0 && sub.RetryCount > sub.MaxRetries)
	graceExpired := sub.GracePeriodSeconds > 0 &&
		sub.PastDueSince != nil &&
		now.Sub(*sub.PastDueSince) >= time.Duration(sub.GracePeriodSeconds)*time.Second

	sub.UpdatedAt = now
	if retriesExhausted || graceExpired {
		sub.Status = StatusCanceled
		sub.CancelAtPeriodEnd = false
		sub.CancelMode = CancelModeDunningExhausted
		ts := now
		sub.CanceledAt = &ts
		if err := r.store.UpdateSubscription(ctx, *sub); err != nil {
			return "", err
		}
		return ActionCanceledDunning, nil
	}

	sub.Status = StatusPastDue
	if err := r.store.UpdateSubscription(ctx, *sub); err != nil {
		return "", err
	}
	return ActionMarkedPastDue, nil
}

func classifyChargeOutcome(res ChargeResult, err error) ChargeOutcome {
	if res.Outcome == ChargeConfirmed && err == nil {
		return ChargeConfirmed
	}
	if res.Outcome == ChargeFailed {
		return ChargeFailed
	}
	if res.Outcome == ChargeUnresolved {
		return ChargeUnresolved
	}
	if err != nil {
		if errors.Is(err, ErrChargeFailed) || errors.Is(err, ErrDelegateOverwritten) {
			return ChargeFailed
		}
		return ChargeUnresolved
	}
	return ChargeUnresolved
}
