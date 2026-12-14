package compliance

import (
	"crypto/sha256"
	"encoding/hex"
	"fmt"
	"log/slog"
	"strconv"
	"strings"
)

const redactedPII = "[REDACTED]"

func (p TravelRuleParty) String() string {
	return redactedPII
}

func (p TravelRuleParty) GoString() string {
	return redactedPII
}

func (p TravelRuleParty) LogValue() slog.Value {
	return slog.StringValue(redactedPII)
}

func (d TravelRuleData) String() string {
	return redactedPII
}

func (d TravelRuleData) GoString() string {
	return redactedPII
}

func (d TravelRuleData) LogValue() slog.Value {
	return slog.StringValue(redactedPII)
}

type FATFTravelRuleValidator struct {
	threshold uint64
}

func NewFATFTravelRuleValidator(threshold uint64) *FATFTravelRuleValidator {
	return &FATFTravelRuleValidator{threshold: threshold}
}

func (v *FATFTravelRuleValidator) Threshold() uint64 {
	return v.threshold
}

func (v *FATFTravelRuleValidator) Validate(amount uint64, data *TravelRuleData) (TravelRuleValidationResult, error) {
	if amount < v.threshold {
		return TravelRuleValidationResult{
			Required: false,
			Valid:    true,
		}, nil
	}

	if data == nil {
		return TravelRuleValidationResult{
			Required: true,
			Valid:    false,
		}, nil
	}

	if !isValidParty(data.Originator) || !isValidParty(data.Beneficiary) {
		return TravelRuleValidationResult{
			Required: true,
			Valid:    false,
		}, nil
	}

	return TravelRuleValidationResult{
		Required: true,
		Valid:    true,
		Digest:   ComputeTravelRuleDigest(data),
	}, nil
}

func isValidParty(p TravelRuleParty) bool {
	if strings.TrimSpace(p.Name) == "" {
		return false
	}
	if strings.TrimSpace(p.AccountID) == "" {
		return false
	}
	cc := strings.TrimSpace(p.CountryCode)
	if cc != "" && !isISOAlpha2(cc) {
		return false
	}
	return true
}

func isISOAlpha2(s string) bool {
	if len(s) != 2 {
		return false
	}
	for i := 0; i < 2; i++ {
		c := s[i]
		isUpper := c >= 'A' && c <= 'Z'
		isLower := c >= 'a' && c <= 'z'
		if !isUpper && !isLower {
			return false
		}
	}
	return true
}

func ComputeTravelRuleDigest(data *TravelRuleData) string {
	if data == nil {
		return ""
	}
	h := sha256.New()
	writeField := func(label, value string) {
		trimmed := strings.TrimSpace(value)
		_, _ = fmt.Fprintf(h, "%s:%s:%s|", label, strconv.Itoa(len(trimmed)), trimmed)
	}
	_, _ = h.Write([]byte("tsix.travel_rule.v1|"))
	writeField("orig.name", data.Originator.Name)
	writeField("orig.account", data.Originator.AccountID)
	writeField("orig.institution", data.Originator.InstitutionID)
	writeField("orig.country", strings.ToUpper(strings.TrimSpace(data.Originator.CountryCode)))
	writeField("bene.name", data.Beneficiary.Name)
	writeField("bene.account", data.Beneficiary.AccountID)
	writeField("bene.institution", data.Beneficiary.InstitutionID)
	writeField("bene.country", strings.ToUpper(strings.TrimSpace(data.Beneficiary.CountryCode)))
	return hex.EncodeToString(h.Sum(nil))
}
