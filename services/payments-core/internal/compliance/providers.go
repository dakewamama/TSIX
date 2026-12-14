package compliance

import (
	"context"
	"strings"
)

type NoopScreeningProvider struct{}

func NewNoopScreeningProvider() *NoopScreeningProvider {
	return &NoopScreeningProvider{}
}

func (p *NoopScreeningProvider) Name() string {
	return "noop-screening"
}

func (p *NoopScreeningProvider) Screen(ctx context.Context, _ ScreeningRequest) (ScreeningResult, error) {
	if err := ctx.Err(); err != nil {
		return ScreeningResult{}, err
	}
	return ScreeningResult{
		Status:   ScreeningClear,
		Provider: p.Name(),
	}, nil
}

type BlocklistScreeningProvider struct {
	blocked  map[string]struct{}
	highRisk map[string]struct{}
}

func NewBlocklistScreeningProvider(blockedAddresses, highRiskAddresses []string) *BlocklistScreeningProvider {
	blocked := make(map[string]struct{}, len(blockedAddresses))
	for _, addr := range blockedAddresses {
		if a := strings.TrimSpace(addr); a != "" {
			blocked[a] = struct{}{}
		}
	}
	highRisk := make(map[string]struct{}, len(highRiskAddresses))
	for _, addr := range highRiskAddresses {
		if a := strings.TrimSpace(addr); a != "" {
			highRisk[a] = struct{}{}
		}
	}
	return &BlocklistScreeningProvider{
		blocked:  blocked,
		highRisk: highRisk,
	}
}

func (p *BlocklistScreeningProvider) Name() string {
	return "blocklist-screening"
}

func (p *BlocklistScreeningProvider) Screen(ctx context.Context, req ScreeningRequest) (ScreeningResult, error) {
	if err := ctx.Err(); err != nil {
		return ScreeningResult{}, err
	}
	status := ScreeningClear
	var risk uint8
	for _, raw := range req.Addresses {
		addr := strings.TrimSpace(raw)
		if _, hit := p.blocked[addr]; hit {
			return ScreeningResult{
				Status:    ScreeningBlocked,
				Provider:  p.Name(),
				RiskScore: 100,
			}, nil
		}
		if _, hit := p.highRisk[addr]; hit {
			status = ScreeningHighRisk
			risk = 85
		}
	}
	return ScreeningResult{
		Status:    status,
		Provider:  p.Name(),
		RiskScore: risk,
	}, nil
}

type NoopKYBProvider struct{}

func NewNoopKYBProvider() *NoopKYBProvider {
	return &NoopKYBProvider{}
}

func (p *NoopKYBProvider) Name() string {
	return "noop-kyb"
}

func (p *NoopKYBProvider) Status(ctx context.Context, merchantID string) (KYBRecord, error) {
	if err := ctx.Err(); err != nil {
		return KYBRecord{}, err
	}
	return KYBRecord{
		MerchantID: merchantID,
		Status:     KYBApproved,
		Provider:   p.Name(),
	}, nil
}

type StaticKYBProvider struct {
	records       map[string]KYBRecord
	defaultStatus KYBStatus
}

func NewStaticKYBProvider(records map[string]KYBRecord, defaultStatus KYBStatus) *StaticKYBProvider {
	copied := make(map[string]KYBRecord, len(records))
	for k, v := range records {
		copied[k] = v
	}
	if defaultStatus == "" {
		defaultStatus = KYBPending
	}
	return &StaticKYBProvider{
		records:       copied,
		defaultStatus: defaultStatus,
	}
}

func (p *StaticKYBProvider) Name() string {
	return "static-kyb"
}

func (p *StaticKYBProvider) Status(ctx context.Context, merchantID string) (KYBRecord, error) {
	if err := ctx.Err(); err != nil {
		return KYBRecord{}, err
	}
	if rec, ok := p.records[merchantID]; ok {
		if rec.MerchantID == "" {
			rec.MerchantID = merchantID
		}
		if rec.Provider == "" {
			rec.Provider = p.Name()
		}
		return rec, nil
	}
	return KYBRecord{
		MerchantID: merchantID,
		Status:     p.defaultStatus,
		Provider:   p.Name(),
	}, nil
}
