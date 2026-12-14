package compliance

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"time"
)

var (
	ErrInvalidRequest         = errors.New("invalid compliance check request")
	ErrProviderNotConfigured  = errors.New("compliance provider is not configured")
	ErrScreeningFailed        = errors.New("screening provider check failed")
	ErrUnknownScreeningStatus = errors.New("screening provider returned unknown status")
	ErrKYBFailed              = errors.New("kyb provider check failed")
	ErrTravelRuleFailed       = errors.New("travel rule validation failed")
	ErrMissingDigest          = errors.New("travel rule validator returned empty digest")
)

type ScreeningStatus string

const (
	ScreeningClear    ScreeningStatus = "clear"
	ScreeningHighRisk ScreeningStatus = "high_risk"
	ScreeningBlocked  ScreeningStatus = "blocked"
)

type ScreeningRequest struct {
	Addresses []string
	EntityID  string
	Network   string
	Mint      string
	Amount    uint64
}

type ScreeningResult struct {
	Status      ScreeningStatus
	Provider    string
	RiskScore   uint8
	ReferenceID string
}

type ScreeningProvider interface {
	Name() string
	Screen(ctx context.Context, req ScreeningRequest) (ScreeningResult, error)
}

type KYBStatus string

const (
	KYBApproved KYBStatus = "approved"
	KYBPending  KYBStatus = "pending"
	KYBRejected KYBStatus = "rejected"
	KYBExpired  KYBStatus = "expired"
)

type KYBRecord struct {
	MerchantID string
	Status     KYBStatus
	Provider   string
	VerifiedAt time.Time
	ExpiresAt  time.Time
}

type KYBProvider interface {
	Name() string
	Status(ctx context.Context, merchantID string) (KYBRecord, error)
}

type TravelRuleParty struct {
	Name          string
	AccountID     string
	InstitutionID string
	CountryCode   string
}

type TravelRuleData struct {
	Originator  TravelRuleParty
	Beneficiary TravelRuleParty
}

type TravelRuleValidationResult struct {
	Required bool
	Valid    bool
	Digest   string
}

type TravelRuleValidator interface {
	Threshold() uint64
	Validate(amount uint64, data *TravelRuleData) (TravelRuleValidationResult, error)
}

type DecisionAction string

const (
	ActionAllow DecisionAction = "allow"
	ActionHold  DecisionAction = "hold"
	ActionDeny  DecisionAction = "deny"
)

type ReasonCode string

const (
	ReasonApproved             ReasonCode = "approved"
	ReasonInvalidRequest       ReasonCode = "invalid_request"
	ReasonKYBNotApproved       ReasonCode = "kyb_not_approved"
	ReasonKYBUnavailable       ReasonCode = "kyb_unavailable"
	ReasonSanctionsMatch       ReasonCode = "sanctions_match"
	ReasonScreeningUnavailable ReasonCode = "screening_unavailable"
	ReasonTravelRuleIncomplete ReasonCode = "travel_rule_incomplete"
)

type CheckRequest struct {
	IntentID           string
	MerchantID         string
	PayerAddress       string
	BeneficiaryAddress string
	ExtraAddresses     []string
	Mint               string
	Network            string
	Amount             uint64
	TravelRule         *TravelRuleData
}

func (r CheckRequest) Validate() error {
	if strings.TrimSpace(r.MerchantID) == "" {
		return fmt.Errorf("%w: merchant id is required", ErrInvalidRequest)
	}
	if r.Amount == 0 {
		return fmt.Errorf("%w: amount must be a positive integer base unit", ErrInvalidRequest)
	}
	if strings.TrimSpace(r.Mint) == "" {
		return fmt.Errorf("%w: mint is required", ErrInvalidRequest)
	}
	if strings.TrimSpace(r.Network) == "" {
		return fmt.Errorf("%w: network is required", ErrInvalidRequest)
	}
	if len(r.Addresses()) == 0 {
		return fmt.Errorf("%w: at least one address is required", ErrInvalidRequest)
	}
	return nil
}

func (r CheckRequest) Addresses() []string {
	seen := make(map[string]struct{}, 2+len(r.ExtraAddresses))
	out := make([]string, 0, 2+len(r.ExtraAddresses))
	add := func(raw string) {
		addr := strings.TrimSpace(raw)
		if addr == "" {
			return
		}
		if _, ok := seen[addr]; ok {
			return
		}
		seen[addr] = struct{}{}
		out = append(out, addr)
	}
	add(r.PayerAddress)
	add(r.BeneficiaryAddress)
	for _, extra := range r.ExtraAddresses {
		add(extra)
	}
	return out
}

type ComplianceDecision struct {
	DecisionID       string          `json:"decision_id"`
	IntentID         string          `json:"intent_id,omitempty"`
	MerchantID       string          `json:"merchant_id"`
	Allowed          bool            `json:"allowed"`
	Action           DecisionAction  `json:"action"`
	ReasonCode       ReasonCode      `json:"reason_code"`
	CheckedAt        time.Time       `json:"checked_at"`
	TravelRuleDigest string          `json:"travel_rule_digest,omitempty"`
	ScreeningStatus  ScreeningStatus `json:"screening_status,omitempty"`
	KYBStatus        KYBStatus       `json:"kyb_status,omitempty"`
}
