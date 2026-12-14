package compliance

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"time"
)

type Option func(*Evaluator)

func WithClock(now func() time.Time) Option {
	return func(e *Evaluator) {
		if now != nil {
			e.now = now
		}
	}
}

func WithIDGenerator(fn func() string) Option {
	return func(e *Evaluator) {
		if fn != nil {
			e.newID = fn
		}
	}
}

type Evaluator struct {
	screening  ScreeningProvider
	kyb        KYBProvider
	travelRule TravelRuleValidator
	now        func() time.Time
	newID      func() string
}

func NewEvaluator(
	screening ScreeningProvider,
	kyb KYBProvider,
	travelRule TravelRuleValidator,
	opts ...Option,
) *Evaluator {
	e := &Evaluator{
		screening:  screening,
		kyb:        kyb,
		travelRule: travelRule,
		now:        func() time.Time { return time.Now().UTC() },
		newID:      defaultDecisionID,
	}
	for _, opt := range opts {
		if opt != nil {
			opt(e)
		}
	}
	return e
}

func (e *Evaluator) Evaluate(ctx context.Context, req CheckRequest) (ComplianceDecision, error) {
	checkedAt := e.now().UTC()
	decision := ComplianceDecision{
		DecisionID: e.newID(),
		IntentID:   req.IntentID,
		MerchantID: req.MerchantID,
		Allowed:    false,
		Action:     ActionDeny,
		CheckedAt:  checkedAt,
	}

	if err := req.Validate(); err != nil {
		decision.ReasonCode = ReasonInvalidRequest
		return decision, err
	}

	if e.kyb == nil {
		decision.Action = ActionHold
		decision.ReasonCode = ReasonKYBUnavailable
		return decision, fmt.Errorf("%w: kyb provider", ErrProviderNotConfigured)
	}

	kybRec, err := e.kyb.Status(ctx, req.MerchantID)
	if err != nil {
		decision.Action = ActionHold
		decision.ReasonCode = ReasonKYBUnavailable
		return decision, fmt.Errorf("%w: %w", ErrKYBFailed, err)
	}

	effectiveKYBStatus := kybRec.Status
	if effectiveKYBStatus == KYBApproved && !kybRec.ExpiresAt.IsZero() && !checkedAt.Before(kybRec.ExpiresAt) {
		effectiveKYBStatus = KYBExpired
	}
	decision.KYBStatus = effectiveKYBStatus

	if effectiveKYBStatus != KYBApproved {
		decision.Action = ActionDeny
		decision.ReasonCode = ReasonKYBNotApproved
		return decision, nil
	}

	if e.screening == nil {
		decision.Action = ActionHold
		decision.ReasonCode = ReasonScreeningUnavailable
		return decision, fmt.Errorf("%w: screening provider", ErrProviderNotConfigured)
	}

	screenRes, err := e.screening.Screen(ctx, ScreeningRequest{
		Addresses: req.Addresses(),
		EntityID:  req.MerchantID,
		Network:   req.Network,
		Mint:      req.Mint,
		Amount:    req.Amount,
	})
	if err != nil {
		decision.Action = ActionHold
		decision.ReasonCode = ReasonScreeningUnavailable
		return decision, fmt.Errorf("%w: %w", ErrScreeningFailed, err)
	}
	decision.ScreeningStatus = screenRes.Status

	switch screenRes.Status {
	case ScreeningBlocked, ScreeningHighRisk:
		decision.Action = ActionHold
		decision.ReasonCode = ReasonSanctionsMatch
		return decision, nil
	case ScreeningClear:
	default:
		decision.Action = ActionHold
		decision.ReasonCode = ReasonScreeningUnavailable
		return decision, fmt.Errorf("%w: %q", ErrUnknownScreeningStatus, screenRes.Status)
	}

	if e.travelRule == nil {
		decision.Action = ActionDeny
		decision.ReasonCode = ReasonTravelRuleIncomplete
		return decision, fmt.Errorf("%w: travel rule validator", ErrProviderNotConfigured)
	}

	trRes, err := e.travelRule.Validate(req.Amount, req.TravelRule)
	if err != nil {
		decision.Action = ActionDeny
		decision.ReasonCode = ReasonTravelRuleIncomplete
		return decision, fmt.Errorf("%w: %w", ErrTravelRuleFailed, err)
	}
	if trRes.Required {
		if !trRes.Valid {
			decision.Action = ActionDeny
			decision.ReasonCode = ReasonTravelRuleIncomplete
			return decision, nil
		}
		if trRes.Digest == "" {
			decision.Action = ActionDeny
			decision.ReasonCode = ReasonTravelRuleIncomplete
			return decision, ErrMissingDigest
		}
		decision.TravelRuleDigest = trRes.Digest
	}

	decision.Allowed = true
	decision.Action = ActionAllow
	decision.ReasonCode = ReasonApproved
	return decision, nil
}

func defaultDecisionID() string {
	var b [16]byte
	if _, err := rand.Read(b[:]); err != nil {
		return fmt.Sprintf("cmp_%d", time.Now().UTC().UnixNano())
	}
	return "cmp_" + hex.EncodeToString(b[:])
}
