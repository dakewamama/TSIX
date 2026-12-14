package compliance

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"strings"
	"testing"
	"time"
)

const (
	testMintUSDC    = "EPjFWdd5AufqSSqeM2qN1xzybapC8G4wEGGkZwyTDt1v"
	testNetwork     = "solana-devnet"
	testMerchantID  = "merch_01"
	testPayerAddr   = "4Nd1mBQtrMJVYVfKf2PJy9NZUZdTAsp7D4xWLs4gDB4T"
	testBenefAddr   = "9xQeWvG816bUx9EPjHmaT23yvVM2ZWbrrpZb9PusVFin"
	testSanctioned  = "SanctionedTestAddr1111111111111111111111111"
	testHighRisk    = "HighRiskTestAddr111111111111111111111111111"
	fatfThreshold   = uint64(1_000_000_000) // 1,000 USDC in 6-decimal base units
)

type stubScreeningProvider struct {
	res ScreeningResult
	err error
}

func (s *stubScreeningProvider) Name() string { return "stub-screening" }
func (s *stubScreeningProvider) Screen(_ context.Context, _ ScreeningRequest) (ScreeningResult, error) {
	return s.res, s.err
}

type stubKYBProvider struct {
	rec KYBRecord
	err error
}

func (s *stubKYBProvider) Name() string { return "stub-kyb" }
func (s *stubKYBProvider) Status(_ context.Context, _ string) (KYBRecord, error) {
	return s.rec, s.err
}

type stubTravelRuleValidator struct {
	threshold uint64
	res       TravelRuleValidationResult
	err       error
}

func (s *stubTravelRuleValidator) Threshold() uint64 { return s.threshold }
func (s *stubTravelRuleValidator) Validate(_ uint64, _ *TravelRuleData) (TravelRuleValidationResult, error) {
	return s.res, s.err
}

func fixedClock(t time.Time) func() time.Time {
	return func() time.Time { return t }
}

func baseRequest(amount uint64) CheckRequest {
	return CheckRequest{
		IntentID:           "pi_123",
		MerchantID:         testMerchantID,
		PayerAddress:       testPayerAddr,
		BeneficiaryAddress: testBenefAddr,
		Mint:               testMintUSDC,
		Network:            testNetwork,
		Amount:             amount,
	}
}

func validTravelRule() *TravelRuleData {
	return &TravelRuleData{
		Originator: TravelRuleParty{
			Name:          "Alice Example",
			AccountID:     "ORIG-ACCT-998877",
			InstitutionID: "VASP-US-001",
			CountryCode:   "US",
		},
		Beneficiary: TravelRuleParty{
			Name:          "Bob Merchant LLC",
			AccountID:     "BENE-ACCT-445566",
			InstitutionID: "VASP-SG-002",
			CountryCode:   "SG",
		},
	}
}

func TestEvaluator_CleanAllowBelowThreshold(t *testing.T) {
	now := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	eval := NewEvaluator(
		NewNoopScreeningProvider(),
		NewNoopKYBProvider(),
		NewFATFTravelRuleValidator(fatfThreshold),
		WithClock(fixedClock(now)),
		WithIDGenerator(func() string { return "cmp_fixed_01" }),
	)

	decision, err := eval.Evaluate(context.Background(), baseRequest(fatfThreshold-1))
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	if !decision.Allowed {
		t.Fatalf("expected Allowed=true, got false (reason=%s)", decision.ReasonCode)
	}
	if decision.Action != ActionAllow {
		t.Fatalf("expected Action=%s, got %s", ActionAllow, decision.Action)
	}
	if decision.ReasonCode != ReasonApproved {
		t.Fatalf("expected ReasonCode=%s, got %s", ReasonApproved, decision.ReasonCode)
	}
	if decision.DecisionID != "cmp_fixed_01" {
		t.Fatalf("expected DecisionID=cmp_fixed_01, got %s", decision.DecisionID)
	}
	if !decision.CheckedAt.Equal(now) {
		t.Fatalf("expected CheckedAt=%v, got %v", now, decision.CheckedAt)
	}
	if decision.TravelRuleDigest != "" {
		t.Fatalf("expected empty TravelRuleDigest below threshold, got %q", decision.TravelRuleDigest)
	}
	if decision.KYBStatus != KYBApproved {
		t.Fatalf("expected KYBStatus=%s, got %s", KYBApproved, decision.KYBStatus)
	}
	if decision.ScreeningStatus != ScreeningClear {
		t.Fatalf("expected ScreeningStatus=%s, got %s", ScreeningClear, decision.ScreeningStatus)
	}
}

func TestEvaluator_CleanAllowAtAndAboveThreshold(t *testing.T) {
	now := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)
	eval := NewEvaluator(
		NewNoopScreeningProvider(),
		NewNoopKYBProvider(),
		NewFATFTravelRuleValidator(fatfThreshold),
		WithClock(fixedClock(now)),
	)

	for _, amount := range []uint64{fatfThreshold, fatfThreshold + 500_000_000} {
		req := baseRequest(amount)
		req.TravelRule = validTravelRule()

		decision, err := eval.Evaluate(context.Background(), req)
		if err != nil {
			t.Fatalf("amount=%d: unexpected error: %v", amount, err)
		}
		if !decision.Allowed || decision.Action != ActionAllow || decision.ReasonCode != ReasonApproved {
			t.Fatalf("amount=%d: expected clean allow, got %+v", amount, decision)
		}
		if !strings.HasPrefix(decision.DecisionID, "cmp_") {
			t.Fatalf("amount=%d: expected generated cmp_ decision id, got %q", amount, decision.DecisionID)
		}
		if len(decision.TravelRuleDigest) != 64 {
			t.Fatalf("amount=%d: expected 64-char sha256 hex digest, got %q", amount, decision.TravelRuleDigest)
		}
		wantDigest := ComputeTravelRuleDigest(req.TravelRule)
		if decision.TravelRuleDigest != wantDigest {
			t.Fatalf("amount=%d: digest mismatch: got %q, want %q", amount, decision.TravelRuleDigest, wantDigest)
		}
	}
}

func TestEvaluator_SanctionsAndHighRiskPutIntentOnHold(t *testing.T) {
	tests := []struct {
		name            string
		payer           string
		beneficiary     string
		wantScreenState ScreeningStatus
	}{
		{
			name:            "sanctioned payer address",
			payer:           testSanctioned,
			beneficiary:     testBenefAddr,
			wantScreenState: ScreeningBlocked,
		},
		{
			name:            "sanctioned beneficiary address",
			payer:           testPayerAddr,
			beneficiary:     testSanctioned,
			wantScreenState: ScreeningBlocked,
		},
		{
			name:            "high risk address",
			payer:           testHighRisk,
			beneficiary:     testBenefAddr,
			wantScreenState: ScreeningHighRisk,
		},
	}

	screening := NewBlocklistScreeningProvider([]string{testSanctioned}, []string{testHighRisk})
	eval := NewEvaluator(screening, NewNoopKYBProvider(), NewFATFTravelRuleValidator(fatfThreshold))

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			req := baseRequest(100_000)
			req.PayerAddress = tc.payer
			req.BeneficiaryAddress = tc.beneficiary

			decision, err := eval.Evaluate(context.Background(), req)
			if err != nil {
				t.Fatalf("unexpected error: %v", err)
			}
			if decision.Allowed {
				t.Fatalf("expected Allowed=false for %s", tc.name)
			}
			if decision.Action != ActionHold {
				t.Fatalf("expected Action=%s, got %s", ActionHold, decision.Action)
			}
			if decision.ReasonCode != ReasonSanctionsMatch {
				t.Fatalf("expected ReasonCode=%s, got %s", ReasonSanctionsMatch, decision.ReasonCode)
			}
			if decision.ScreeningStatus != tc.wantScreenState {
				t.Fatalf("expected ScreeningStatus=%s, got %s", tc.wantScreenState, decision.ScreeningStatus)
			}
		})
	}
}

func TestEvaluator_ScreeningProviderErrorFailClosed(t *testing.T) {
	tests := []struct {
		name      string
		provider  ScreeningProvider
		expectErr error
	}{
		{
			name:      "provider returns timeout",
			provider:  &stubScreeningProvider{err: context.DeadlineExceeded},
			expectErr: context.DeadlineExceeded,
		},
		{
			name:      "provider returns upstream error",
			provider:  &stubScreeningProvider{err: errors.New("upstream 503")},
			expectErr: ErrScreeningFailed,
		},
		{
			name:      "provider returns unknown status",
			provider:  &stubScreeningProvider{res: ScreeningResult{Status: "unexpected"}},
			expectErr: ErrUnknownScreeningStatus,
		},
		{
			name:      "nil screening provider",
			provider:  nil,
			expectErr: ErrProviderNotConfigured,
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			eval := NewEvaluator(tc.provider, NewNoopKYBProvider(), NewFATFTravelRuleValidator(fatfThreshold))
			decision, err := eval.Evaluate(context.Background(), baseRequest(100_000))
			if err == nil {
				t.Fatalf("expected error, got nil")
			}
			if !errors.Is(err, tc.expectErr) {
				t.Fatalf("expected error wrapping %v, got %v", tc.expectErr, err)
			}
			if decision.Allowed {
				t.Fatalf("expected fail-closed Allowed=false")
			}
			if decision.Action != ActionHold {
				t.Fatalf("expected Action=%s, got %s", ActionHold, decision.Action)
			}
			if decision.ReasonCode != ReasonScreeningUnavailable {
				t.Fatalf("expected ReasonCode=%s, got %s", ReasonScreeningUnavailable, decision.ReasonCode)
			}
			if decision.DecisionID == "" {
				t.Fatalf("expected non-empty DecisionID on fail-closed decision")
			}
		})
	}
}

func TestEvaluator_KYBRefusalAndFailClosed(t *testing.T) {
	now := time.Date(2026, 4, 1, 12, 0, 0, 0, time.UTC)

	tests := []struct {
		name          string
		kyb           KYBProvider
		wantReason    ReasonCode
		wantAction    DecisionAction
		wantKYBStatus KYBStatus
		wantErr       error
	}{
		{
			name: "pending kyb",
			kyb: NewStaticKYBProvider(map[string]KYBRecord{
				testMerchantID: {Status: KYBPending},
			}, KYBPending),
			wantReason:    ReasonKYBNotApproved,
			wantAction:    ActionDeny,
			wantKYBStatus: KYBPending,
		},
		{
			name: "rejected kyb",
			kyb: NewStaticKYBProvider(map[string]KYBRecord{
				testMerchantID: {Status: KYBRejected},
			}, KYBPending),
			wantReason:    ReasonKYBNotApproved,
			wantAction:    ActionDeny,
			wantKYBStatus: KYBRejected,
		},
		{
			name: "explicitly expired kyb",
			kyb: NewStaticKYBProvider(map[string]KYBRecord{
				testMerchantID: {Status: KYBExpired},
			}, KYBPending),
			wantReason:    ReasonKYBNotApproved,
			wantAction:    ActionDeny,
			wantKYBStatus: KYBExpired,
		},
		{
			name: "approved kyb past expiry timestamp",
			kyb: NewStaticKYBProvider(map[string]KYBRecord{
				testMerchantID: {
					Status:    KYBApproved,
					ExpiresAt: now.Add(-1 * time.Second),
				},
			}, KYBPending),
			wantReason:    ReasonKYBNotApproved,
			wantAction:    ActionDeny,
			wantKYBStatus: KYBExpired,
		},
		{
			name:          "kyb provider timeout fails closed",
			kyb:           &stubKYBProvider{err: context.DeadlineExceeded},
			wantReason:    ReasonKYBUnavailable,
			wantAction:    ActionHold,
			wantKYBStatus: "",
			wantErr:       context.DeadlineExceeded,
		},
		{
			name:          "nil kyb provider fails closed",
			kyb:           nil,
			wantReason:    ReasonKYBUnavailable,
			wantAction:    ActionHold,
			wantKYBStatus: "",
			wantErr:       ErrProviderNotConfigured,
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			eval := NewEvaluator(
				NewNoopScreeningProvider(),
				tc.kyb,
				NewFATFTravelRuleValidator(fatfThreshold),
				WithClock(fixedClock(now)),
			)
			decision, err := eval.Evaluate(context.Background(), baseRequest(100_000))
			if tc.wantErr != nil {
				if !errors.Is(err, tc.wantErr) {
					t.Fatalf("expected error %v, got %v", tc.wantErr, err)
				}
			} else if err != nil {
				t.Fatalf("unexpected error: %v", err)
			}
			if decision.Allowed {
				t.Fatalf("expected Allowed=false")
			}
			if decision.Action != tc.wantAction {
				t.Fatalf("expected Action=%s, got %s", tc.wantAction, decision.Action)
			}
			if decision.ReasonCode != tc.wantReason {
				t.Fatalf("expected ReasonCode=%s, got %s", tc.wantReason, decision.ReasonCode)
			}
			if decision.KYBStatus != tc.wantKYBStatus {
				t.Fatalf("expected KYBStatus=%s, got %s", tc.wantKYBStatus, decision.KYBStatus)
			}
		})
	}
}

func TestEvaluator_TravelRuleIncompleteAboveThreshold(t *testing.T) {
	tests := []struct {
		name string
		data *TravelRuleData
	}{
		{
			name: "nil travel rule data",
			data: nil,
		},
		{
			name: "missing originator name",
			data: &TravelRuleData{
				Originator:  TravelRuleParty{AccountID: "ORIG-1"},
				Beneficiary: TravelRuleParty{Name: "Bob", AccountID: "BENE-1"},
			},
		},
		{
			name: "missing originator account",
			data: &TravelRuleData{
				Originator:  TravelRuleParty{Name: "Alice"},
				Beneficiary: TravelRuleParty{Name: "Bob", AccountID: "BENE-1"},
			},
		},
		{
			name: "missing beneficiary name",
			data: &TravelRuleData{
				Originator:  TravelRuleParty{Name: "Alice", AccountID: "ORIG-1"},
				Beneficiary: TravelRuleParty{AccountID: "BENE-1"},
			},
		},
		{
			name: "missing beneficiary account",
			data: &TravelRuleData{
				Originator:  TravelRuleParty{Name: "Alice", AccountID: "ORIG-1"},
				Beneficiary: TravelRuleParty{Name: "Bob"},
			},
		},
		{
			name: "invalid country code",
			data: &TravelRuleData{
				Originator:  TravelRuleParty{Name: "Alice", AccountID: "ORIG-1", CountryCode: "USA"},
				Beneficiary: TravelRuleParty{Name: "Bob", AccountID: "BENE-1", CountryCode: "SG"},
			},
		},
	}

	eval := NewEvaluator(
		NewNoopScreeningProvider(),
		NewNoopKYBProvider(),
		NewFATFTravelRuleValidator(fatfThreshold),
	)

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			req := baseRequest(fatfThreshold)
			req.TravelRule = tc.data

			decision, err := eval.Evaluate(context.Background(), req)
			if err != nil {
				t.Fatalf("unexpected error: %v", err)
			}
			if decision.Allowed {
				t.Fatalf("expected Allowed=false")
			}
			if decision.Action != ActionDeny {
				t.Fatalf("expected Action=%s, got %s", ActionDeny, decision.Action)
			}
			if decision.ReasonCode != ReasonTravelRuleIncomplete {
				t.Fatalf("expected ReasonCode=%s, got %s", ReasonTravelRuleIncomplete, decision.ReasonCode)
			}
			if decision.TravelRuleDigest != "" {
				t.Fatalf("expected empty TravelRuleDigest on incomplete travel rule, got %q", decision.TravelRuleDigest)
			}
		})
	}
}

func TestEvaluator_TravelRuleValidatorFailureFailClosed(t *testing.T) {
	t.Run("missing digest from custom validator fails closed", func(t *testing.T) {
		eval := NewEvaluator(
			NewNoopScreeningProvider(),
			NewNoopKYBProvider(),
			&stubTravelRuleValidator{
				threshold: fatfThreshold,
				res:       TravelRuleValidationResult{Required: true, Valid: true, Digest: ""},
			},
		)
		req := baseRequest(fatfThreshold)
		req.TravelRule = validTravelRule()
		decision, err := eval.Evaluate(context.Background(), req)
		if !errors.Is(err, ErrMissingDigest) {
			t.Fatalf("expected ErrMissingDigest, got %v", err)
		}
		if decision.Allowed || decision.ReasonCode != ReasonTravelRuleIncomplete {
			t.Fatalf("expected fail-closed travel rule refusal, got %+v", decision)
		}
	})

	t.Run("nil travel rule validator fails closed", func(t *testing.T) {
		eval := NewEvaluator(NewNoopScreeningProvider(), NewNoopKYBProvider(), nil)
		decision, err := eval.Evaluate(context.Background(), baseRequest(100))
		if !errors.Is(err, ErrProviderNotConfigured) {
			t.Fatalf("expected ErrProviderNotConfigured, got %v", err)
		}
		if decision.Allowed || decision.ReasonCode != ReasonTravelRuleIncomplete {
			t.Fatalf("expected fail-closed refusal, got %+v", decision)
		}
	})
}

func TestEvaluator_InvalidRequest(t *testing.T) {
	eval := NewEvaluator(
		NewNoopScreeningProvider(),
		NewNoopKYBProvider(),
		NewFATFTravelRuleValidator(fatfThreshold),
	)

	cases := []struct {
		name   string
		mutate func(*CheckRequest)
	}{
		{"missing merchant", func(r *CheckRequest) { r.MerchantID = "" }},
		{"zero amount", func(r *CheckRequest) { r.Amount = 0 }},
		{"missing mint", func(r *CheckRequest) { r.Mint = "" }},
		{"missing network", func(r *CheckRequest) { r.Network = "" }},
		{"no addresses", func(r *CheckRequest) { r.PayerAddress = ""; r.BeneficiaryAddress = "" }},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			req := baseRequest(100_000)
			tc.mutate(&req)
			decision, err := eval.Evaluate(context.Background(), req)
			if !errors.Is(err, ErrInvalidRequest) {
				t.Fatalf("expected ErrInvalidRequest, got %v", err)
			}
			if decision.Allowed || decision.ReasonCode != ReasonInvalidRequest {
				t.Fatalf("expected invalid request denial, got %+v", decision)
			}
		})
	}
}

func TestPIINonLeakage(t *testing.T) {
	sensitiveTokens := []string{
		"SecretOriginatorName",
		"ORIG-SECRET-999999",
		"VASP-SECRET-ORIG",
		"SecretBeneficiaryCorp",
		"BENE-SECRET-888888",
		"VASP-SECRET-BENE",
	}

	tr := &TravelRuleData{
		Originator: TravelRuleParty{
			Name:          sensitiveTokens[0],
			AccountID:     sensitiveTokens[1],
			InstitutionID: sensitiveTokens[2],
			CountryCode:   "US",
		},
		Beneficiary: TravelRuleParty{
			Name:          sensitiveTokens[3],
			AccountID:     sensitiveTokens[4],
			InstitutionID: sensitiveTokens[5],
			CountryCode:   "DE",
		},
	}

	assertNoPII := func(label, output string) {
		t.Helper()
		for _, secret := range sensitiveTokens {
			if strings.Contains(output, secret) {
				t.Fatalf("%s leaked PII token %q in output: %s", label, secret, output)
			}
		}
	}

	// 1. String/GoString and slog output of TravelRuleData and TravelRuleParty
	assertNoPII("TravelRuleData.String", tr.String())
	assertNoPII("TravelRuleData.GoString", fmt.Sprintf("%#v", tr))
	assertNoPII("TravelRuleParty.String", tr.Originator.String())
	assertNoPII("TravelRuleParty.GoString", fmt.Sprintf("%#v", tr.Originator))

	var logBuf bytes.Buffer
	logger := slog.New(slog.NewJSONHandler(&logBuf, nil))
	logger.Info("travel_rule_check", "travel_rule", tr, "originator", tr.Originator)
	assertNoPII("slog JSON", logBuf.String())

	// 2. Allowed decision JSON & formatted string above threshold
	eval := NewEvaluator(
		NewNoopScreeningProvider(),
		NewNoopKYBProvider(),
		NewFATFTravelRuleValidator(fatfThreshold),
	)
	req := baseRequest(fatfThreshold)
	req.TravelRule = tr
	decision, err := eval.Evaluate(context.Background(), req)
	if err != nil {
		t.Fatalf("unexpected error: %v", err)
	}
	rawJSON, err := json.Marshal(decision)
	if err != nil {
		t.Fatalf("marshal decision: %v", err)
	}
	assertNoPII("allowed decision JSON", string(rawJSON))
	assertNoPII("allowed decision %+v", fmt.Sprintf("%+v", decision))

	// 3. Denied decision and error string on incomplete travel rule (invalid country code)
	badTR := *tr
	badTR.Originator.CountryCode = "INVALID"
	reqBad := baseRequest(fatfThreshold)
	reqBad.TravelRule = &badTR
	deniedDecision, err := eval.Evaluate(context.Background(), reqBad)
	if err != nil {
		assertNoPII("denied error", err.Error())
	}
	deniedJSON, _ := json.Marshal(deniedDecision)
	assertNoPII("denied decision JSON", string(deniedJSON))
	assertNoPII("denied decision %+v", fmt.Sprintf("%+v", deniedDecision))

	// 4. Provider error path with travel rule attached
	errEval := NewEvaluator(
		&stubScreeningProvider{err: errors.New("provider unavailable")},
		NewNoopKYBProvider(),
		NewFATFTravelRuleValidator(fatfThreshold),
	)
	errDecision, err := errEval.Evaluate(context.Background(), req)
	if err == nil {
		t.Fatalf("expected error from failing screening provider")
	}
	assertNoPII("provider error string", err.Error())
	errJSON, _ := json.Marshal(errDecision)
	assertNoPII("provider error decision JSON", string(errJSON))
}
