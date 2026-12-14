package routing

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"math/bits"
	"net/http"
	"net/url"
	"strconv"
	"strings"
	"time"
)

const (
	RailSolanaDirect  = "tsix_payments_direct"
	RailJupiterSwapV2 = "jupiter_swap_v2"

	ProviderDirectSolana = "solana_direct"
	ProviderJupiterV2    = "jupiter_v2"

	defaultQuoteTTL = 30 * time.Second
	bpsDenominator  = 10_000
)

// DirectSolanaConfig configures DirectSolanaProvider.
type DirectSolanaConfig struct {
	Name            string
	ProgramID       string
	SupportedAssets []Asset
	FlatFee         uint64
	FeeBps          uint16
	QuoteTTL        time.Duration
	StatusFunc      func(ctx context.Context, attempt RouteAttempt) (AttemptStatus, error)
}

// DirectSolanaProvider handles same-mint direct settlement via tsix_payments
// with zero swap slippage.
type DirectSolanaProvider struct {
	name      string
	programID string
	supported map[Asset]struct{}
	flatFee   uint64
	feeBps    uint16
	quoteTTL  time.Duration
	statusFn  func(ctx context.Context, attempt RouteAttempt) (AttemptStatus, error)
}

// NewDirectSolanaProvider constructs a direct Solana settlement provider.
func NewDirectSolanaProvider(cfg DirectSolanaConfig) *DirectSolanaProvider {
	name := cfg.Name
	if name == "" {
		name = ProviderDirectSolana
	}
	ttl := cfg.QuoteTTL
	if ttl <= 0 {
		ttl = defaultQuoteTTL
	}
	supported := make(map[Asset]struct{}, len(cfg.SupportedAssets))
	for _, a := range cfg.SupportedAssets {
		supported[a] = struct{}{}
	}
	return &DirectSolanaProvider{
		name:      name,
		programID: cfg.ProgramID,
		supported: supported,
		flatFee:   cfg.FlatFee,
		feeBps:    cfg.FeeBps,
		quoteTTL:  ttl,
		statusFn:  cfg.StatusFunc,
	}
}

func (p *DirectSolanaProvider) Name() string {
	return p.name
}

func (p *DirectSolanaProvider) Supports(input Asset, output Asset) bool {
	if err := input.Validate(); err != nil {
		return false
	}
	if err := output.Validate(); err != nil {
		return false
	}
	if !input.Equal(output) {
		return false
	}
	if len(p.supported) > 0 {
		_, ok := p.supported[output]
		return ok
	}
	return true
}

func (p *DirectSolanaProvider) Quote(_ context.Context, intent PaymentIntent, now time.Time) (Quote, error) {
	payerAsset := intent.EffectivePayerAsset()
	if !p.Supports(payerAsset, intent.SettlementAsset) {
		return Quote{}, ErrUnsupportedRoute
	}
	if intent.Amount == 0 {
		return Quote{}, ErrInvalidAmount
	}

	bpsFee := computeBpsFee(intent.Amount, p.feeBps)
	totalFee, carry := bits.Add64(p.flatFee, bpsFee, 0)
	if carry != 0 {
		return Quote{}, fmt.Errorf("fee overflow for amount %d", intent.Amount)
	}

	meta := map[string]string{"rail": RailSolanaDirect}
	if p.programID != "" {
		meta["program_id"] = p.programID
	}

	return Quote{
		QuoteID:        fmt.Sprintf("qt_%s_%s_%d", p.name, intent.IntentID, intent.Revision),
		IntentID:       intent.IntentID,
		IntentRevision: intent.Revision,
		Provider:       p.name,
		Rail:           RailSolanaDirect,
		InputAsset:     payerAsset,
		OutputAsset:    intent.SettlementAsset,
		SendAmount:     intent.Amount,
		ReceiveAmount:  intent.Amount,
		FeeAmount:      totalFee,
		SlippageBuffer: 0,
		ValidUntil:     now.Add(p.quoteTTL),
		Metadata:       meta,
	}, nil
}

func (p *DirectSolanaProvider) Build(_ context.Context, intent PaymentIntent, quote Quote) (BuiltRoute, error) {
	if quote.Provider != p.name {
		return BuiltRoute{}, fmt.Errorf("%w: quote provider %q does not match %q", ErrUnsupportedRoute, quote.Provider, p.name)
	}
	if !p.Supports(quote.InputAsset, quote.OutputAsset) {
		return BuiltRoute{}, ErrUnsupportedRoute
	}
	if quote.ReceiveAmount < intent.Amount {
		return BuiltRoute{}, ErrInsufficientOutput
	}

	payload := fmt.Sprintf("tsix_direct:%s:%s:%s:%d", intent.IntentID, quote.OutputAsset.Mint, intent.Destination, quote.ReceiveAmount)
	return BuiltRoute{
		QuoteID:          quote.QuoteID,
		Provider:         p.name,
		Rail:             RailSolanaDirect,
		InputAsset:       quote.InputAsset,
		OutputAsset:      quote.OutputAsset,
		SendAmount:       quote.SendAmount,
		MinReceiveAmount: quote.ReceiveAmount,
		SerializedTx:     base64.StdEncoding.EncodeToString([]byte(payload)),
		Destination:      intent.Destination,
		ExpiresAt:        quote.ValidUntil,
	}, nil
}

func (p *DirectSolanaProvider) Status(ctx context.Context, attempt RouteAttempt) (AttemptStatus, error) {
	if p.statusFn != nil {
		return p.statusFn(ctx, attempt)
	}
	return attempt.Status, nil
}

// JupiterQuoteRequest is the integer base-unit request sent to a Jupiter Swap v2 client.
type JupiterQuoteRequest struct {
	InputMint                string
	OutputMint               string
	RequiredSettlementAmount uint64
	SlippageBps              uint16
}

// JupiterQuoteResponse is the integer base-unit quote returned by a Jupiter Swap v2 client.
type JupiterQuoteResponse struct {
	QuoteID     string
	InputMint   string
	OutputMint  string
	InAmount    uint64
	OutAmount   uint64
	FeeAmount   uint64
	SlippageBps uint16
	ValidUntil  time.Time
}

// JupiterBuildRequest requests an atomic swap-and-pay transaction for a quote.
type JupiterBuildRequest struct {
	QuoteID                  string
	InputMint                string
	OutputMint               string
	InAmount                 uint64
	RequiredSettlementAmount uint64
	Destination              string
}

// JupiterBuildResponse holds the serialized transaction and guaranteed minimum output.
type JupiterBuildResponse struct {
	SerializedTx string
	MinOutAmount uint64
}

// JupiterSwapClient abstracts Jupiter Swap v2 HTTP calls so devnet and tests
// can plug in MockJupiterSwapClient without network calls.
type JupiterSwapClient interface {
	GetQuote(ctx context.Context, req JupiterQuoteRequest) (JupiterQuoteResponse, error)
	BuildSwap(ctx context.Context, req JupiterBuildRequest) (JupiterBuildResponse, error)
}

// HTTPJupiterSwapClient calls Jupiter Swap v2 HTTP endpoints using net/http.
type HTTPJupiterSwapClient struct {
	BaseURL    string
	HTTPClient *http.Client
}

func (c *HTTPJupiterSwapClient) client() *http.Client {
	if c.HTTPClient != nil {
		return c.HTTPClient
	}
	return &http.Client{Timeout: 10 * time.Second}
}

func (c *HTTPJupiterSwapClient) GetQuote(ctx context.Context, req JupiterQuoteRequest) (JupiterQuoteResponse, error) {
	base := strings.TrimRight(c.BaseURL, "/")
	q := url.Values{}
	q.Set("inputMint", req.InputMint)
	q.Set("outputMint", req.OutputMint)
	q.Set("amount", strconv.FormatUint(req.RequiredSettlementAmount, 10))
	q.Set("swapMode", "ExactOut")
	q.Set("slippageBps", strconv.FormatUint(uint64(req.SlippageBps), 10))

	httpReq, err := http.NewRequestWithContext(ctx, http.MethodGet, base+"/quote?"+q.Encode(), nil)
	if err != nil {
		return JupiterQuoteResponse{}, err
	}

	resp, err := c.client().Do(httpReq)
	if err != nil {
		return JupiterQuoteResponse{}, err
	}
	defer resp.Body.Close()
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return JupiterQuoteResponse{}, fmt.Errorf("jupiter quote status %d", resp.StatusCode)
	}

	var wire struct {
		QuoteID     string `json:"quoteId"`
		InputMint   string `json:"inputMint"`
		OutputMint  string `json:"outputMint"`
		InAmount    string `json:"inAmount"`
		OutAmount   string `json:"outAmount"`
		FeeAmount   string `json:"feeAmount"`
		SlippageBps uint16 `json:"slippageBps"`
		ValidUntil  string `json:"validUntil"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&wire); err != nil {
		return JupiterQuoteResponse{}, err
	}

	inAmt, err := strconv.ParseUint(wire.InAmount, 10, 64)
	if err != nil {
		return JupiterQuoteResponse{}, fmt.Errorf("invalid jupiter inAmount: %w", err)
	}
	outAmt, err := strconv.ParseUint(wire.OutAmount, 10, 64)
	if err != nil {
		return JupiterQuoteResponse{}, fmt.Errorf("invalid jupiter outAmount: %w", err)
	}
	var feeAmt uint64
	if wire.FeeAmount != "" {
		feeAmt, err = strconv.ParseUint(wire.FeeAmount, 10, 64)
		if err != nil {
			return JupiterQuoteResponse{}, fmt.Errorf("invalid jupiter feeAmount: %w", err)
		}
	}
	var validUntil time.Time
	if wire.ValidUntil != "" {
		validUntil, err = time.Parse(time.RFC3339, wire.ValidUntil)
		if err != nil {
			return JupiterQuoteResponse{}, fmt.Errorf("invalid jupiter validUntil: %w", err)
		}
	}

	return JupiterQuoteResponse{
		QuoteID:     wire.QuoteID,
		InputMint:   wire.InputMint,
		OutputMint:  wire.OutputMint,
		InAmount:    inAmt,
		OutAmount:   outAmt,
		FeeAmount:   feeAmt,
		SlippageBps: wire.SlippageBps,
		ValidUntil:  validUntil,
	}, nil
}

func (c *HTTPJupiterSwapClient) BuildSwap(ctx context.Context, req JupiterBuildRequest) (JupiterBuildResponse, error) {
	base := strings.TrimRight(c.BaseURL, "/")
	body, err := json.Marshal(map[string]string{
		"quoteId":      req.QuoteID,
		"inputMint":    req.InputMint,
		"outputMint":   req.OutputMint,
		"inAmount":     strconv.FormatUint(req.InAmount, 10),
		"minOutAmount": strconv.FormatUint(req.RequiredSettlementAmount, 10),
		"destination":  req.Destination,
	})
	if err != nil {
		return JupiterBuildResponse{}, err
	}

	httpReq, err := http.NewRequestWithContext(ctx, http.MethodPost, base+"/build", bytes.NewReader(body))
	if err != nil {
		return JupiterBuildResponse{}, err
	}
	httpReq.Header.Set("Content-Type", "application/json")

	resp, err := c.client().Do(httpReq)
	if err != nil {
		return JupiterBuildResponse{}, err
	}
	defer resp.Body.Close()
	if resp.StatusCode < 200 || resp.StatusCode >= 300 {
		return JupiterBuildResponse{}, fmt.Errorf("jupiter build status %d", resp.StatusCode)
	}

	var wire struct {
		SwapTransaction string `json:"swapTransaction"`
		MinOutAmount    string `json:"minOutAmount"`
	}
	if err := json.NewDecoder(resp.Body).Decode(&wire); err != nil {
		return JupiterBuildResponse{}, err
	}

	minOut, err := strconv.ParseUint(wire.MinOutAmount, 10, 64)
	if err != nil {
		return JupiterBuildResponse{}, fmt.Errorf("invalid jupiter minOutAmount: %w", err)
	}
	return JupiterBuildResponse{
		SerializedTx: wire.SwapTransaction,
		MinOutAmount: minOut,
	}, nil
}

// MockJupiterSwapClient is a deterministic devnet/test Jupiter Swap v2 client.
// By default it guarantees OutAmount >= RequiredSettlementAmount using pure
// integer rational arithmetic (RateNum / RateDen).
type MockJupiterSwapClient struct {
	RateNum        uint64
	RateDen        uint64
	FeeAmount      uint64
	SlippageBps    uint16
	OutSurplus     uint64
	ForceOutAmount *uint64
	ForceMinOut    *uint64
	QuoteErr       error
	BuildErr       error
}

func (m *MockJupiterSwapClient) GetQuote(_ context.Context, req JupiterQuoteRequest) (JupiterQuoteResponse, error) {
	if m.QuoteErr != nil {
		return JupiterQuoteResponse{}, m.QuoteErr
	}
	rateNum := m.RateNum
	rateDen := m.RateDen
	if rateNum == 0 || rateDen == 0 {
		rateNum = 1
		rateDen = 1
	}

	outAmount, carry := bits.Add64(req.RequiredSettlementAmount, m.OutSurplus, 0)
	if carry != 0 {
		return JupiterQuoteResponse{}, fmt.Errorf("mock output overflow")
	}
	if m.ForceOutAmount != nil {
		outAmount = *m.ForceOutAmount
	}

	inAmount := mulDivCeil(outAmount, rateNum, rateDen)
	slippageBps := m.SlippageBps
	if slippageBps == 0 {
		slippageBps = req.SlippageBps
	}

	return JupiterQuoteResponse{
		QuoteID:     fmt.Sprintf("jup_mock_%s_%s_%d", req.InputMint[:6], req.OutputMint[:6], req.RequiredSettlementAmount),
		InputMint:   req.InputMint,
		OutputMint:  req.OutputMint,
		InAmount:    inAmount,
		OutAmount:   outAmount,
		FeeAmount:   m.FeeAmount,
		SlippageBps: slippageBps,
	}, nil
}

func (m *MockJupiterSwapClient) BuildSwap(_ context.Context, req JupiterBuildRequest) (JupiterBuildResponse, error) {
	if m.BuildErr != nil {
		return JupiterBuildResponse{}, m.BuildErr
	}
	minOut := req.RequiredSettlementAmount
	if m.ForceMinOut != nil {
		minOut = *m.ForceMinOut
	}
	payload := fmt.Sprintf("jup_v2_swap:%s:%s->%s:in=%d:minOut=%d:dest=%s",
		req.QuoteID, req.InputMint, req.OutputMint, req.InAmount, minOut, req.Destination)
	return JupiterBuildResponse{
		SerializedTx: base64.StdEncoding.EncodeToString([]byte(payload)),
		MinOutAmount: minOut,
	}, nil
}

// JupiterV2Config configures JupiterV2Provider.
type JupiterV2Config struct {
	Name              string
	Client            JupiterSwapClient
	SupportedNetworks []string
	SlippageBps       uint16
	QuoteTTL          time.Duration
	StatusFunc        func(ctx context.Context, attempt RouteAttempt) (AttemptStatus, error)
}

// JupiterV2Provider executes cross-mint Solana swaps via Jupiter Swap v2.
type JupiterV2Provider struct {
	name        string
	client      JupiterSwapClient
	networks    map[string]struct{}
	slippageBps uint16
	quoteTTL    time.Duration
	statusFn    func(ctx context.Context, attempt RouteAttempt) (AttemptStatus, error)
}

// NewJupiterV2Provider constructs a Jupiter Swap v2 RouteProvider.
func NewJupiterV2Provider(cfg JupiterV2Config) *JupiterV2Provider {
	name := cfg.Name
	if name == "" {
		name = ProviderJupiterV2
	}
	ttl := cfg.QuoteTTL
	if ttl <= 0 {
		ttl = defaultQuoteTTL
	}
	client := cfg.Client
	if client == nil {
		client = &MockJupiterSwapClient{}
	}
	networks := make(map[string]struct{}, len(cfg.SupportedNetworks))
	for _, n := range cfg.SupportedNetworks {
		networks[n] = struct{}{}
	}
	return &JupiterV2Provider{
		name:        name,
		client:      client,
		networks:    networks,
		slippageBps: cfg.SlippageBps,
		quoteTTL:    ttl,
		statusFn:    cfg.StatusFunc,
	}
}

func (p *JupiterV2Provider) Name() string {
	return p.name
}

func (p *JupiterV2Provider) Supports(input Asset, output Asset) bool {
	if err := input.Validate(); err != nil {
		return false
	}
	if err := output.Validate(); err != nil {
		return false
	}
	if input.Network != output.Network {
		return false
	}
	if input.Mint == output.Mint {
		return false
	}
	if len(p.networks) > 0 {
		_, ok := p.networks[output.Network]
		return ok
	}
	return true
}

func (p *JupiterV2Provider) Quote(ctx context.Context, intent PaymentIntent, now time.Time) (Quote, error) {
	payerAsset := intent.EffectivePayerAsset()
	if !p.Supports(payerAsset, intent.SettlementAsset) {
		return Quote{}, ErrUnsupportedRoute
	}
	if intent.Amount == 0 {
		return Quote{}, ErrInvalidAmount
	}

	resp, err := p.client.GetQuote(ctx, JupiterQuoteRequest{
		InputMint:                payerAsset.Mint,
		OutputMint:               intent.SettlementAsset.Mint,
		RequiredSettlementAmount: intent.Amount,
		SlippageBps:              p.slippageBps,
	})
	if err != nil {
		return Quote{}, err
	}
	if resp.InputMint != payerAsset.Mint || resp.OutputMint != intent.SettlementAsset.Mint {
		return Quote{}, fmt.Errorf("%w: jupiter returned mint pair %s -> %s", ErrInvalidAsset, resp.InputMint, resp.OutputMint)
	}
	if resp.OutAmount < intent.Amount {
		return Quote{}, fmt.Errorf("%w: got %d, required %d", ErrInsufficientOutput, resp.OutAmount, intent.Amount)
	}

	validUntil := resp.ValidUntil
	if validUntil.IsZero() {
		validUntil = now.Add(p.quoteTTL)
	}
	quoteID := resp.QuoteID
	if quoteID == "" {
		quoteID = fmt.Sprintf("qt_%s_%s_%d", p.name, intent.IntentID, intent.Revision)
	}

	slippageBuffer := computeBpsFee(resp.OutAmount, resp.SlippageBps)
	return Quote{
		QuoteID:        quoteID,
		IntentID:       intent.IntentID,
		IntentRevision: intent.Revision,
		Provider:       p.name,
		Rail:           RailJupiterSwapV2,
		InputAsset:     payerAsset,
		OutputAsset:    intent.SettlementAsset,
		SendAmount:     resp.InAmount,
		ReceiveAmount:  resp.OutAmount,
		FeeAmount:      resp.FeeAmount,
		SlippageBuffer: slippageBuffer,
		ValidUntil:     validUntil,
		Metadata: map[string]string{
			"rail":         RailJupiterSwapV2,
			"slippage_bps": strconv.FormatUint(uint64(resp.SlippageBps), 10),
		},
	}, nil
}

func (p *JupiterV2Provider) Build(ctx context.Context, intent PaymentIntent, quote Quote) (BuiltRoute, error) {
	if quote.Provider != p.name {
		return BuiltRoute{}, fmt.Errorf("%w: quote provider %q does not match %q", ErrUnsupportedRoute, quote.Provider, p.name)
	}
	if !p.Supports(quote.InputAsset, quote.OutputAsset) {
		return BuiltRoute{}, ErrUnsupportedRoute
	}
	if quote.ReceiveAmount < intent.Amount {
		return BuiltRoute{}, ErrInsufficientOutput
	}

	resp, err := p.client.BuildSwap(ctx, JupiterBuildRequest{
		QuoteID:                  quote.QuoteID,
		InputMint:                quote.InputAsset.Mint,
		OutputMint:               quote.OutputAsset.Mint,
		InAmount:                 quote.SendAmount,
		RequiredSettlementAmount: intent.Amount,
		Destination:              intent.Destination,
	})
	if err != nil {
		return BuiltRoute{}, err
	}
	if resp.MinOutAmount < intent.Amount {
		return BuiltRoute{}, fmt.Errorf("%w: built min_out %d < required %d", ErrInsufficientOutput, resp.MinOutAmount, intent.Amount)
	}

	return BuiltRoute{
		QuoteID:          quote.QuoteID,
		Provider:         p.name,
		Rail:             RailJupiterSwapV2,
		InputAsset:       quote.InputAsset,
		OutputAsset:      quote.OutputAsset,
		SendAmount:       quote.SendAmount,
		MinReceiveAmount: resp.MinOutAmount,
		SerializedTx:     resp.SerializedTx,
		Destination:      intent.Destination,
		ExpiresAt:        quote.ValidUntil,
	}, nil
}

func (p *JupiterV2Provider) Status(ctx context.Context, attempt RouteAttempt) (AttemptStatus, error) {
	if p.statusFn != nil {
		return p.statusFn(ctx, attempt)
	}
	return attempt.Status, nil
}

func computeBpsFee(amount uint64, bps uint16) uint64 {
	if amount == 0 || bps == 0 {
		return 0
	}
	hi, lo := bits.Mul64(amount, uint64(bps))
	fee, _ := bits.Div64(hi, lo, bpsDenominator)
	return fee
}

func mulDivCeil(amount, num, den uint64) uint64 {
	if amount == 0 {
		return 0
	}
	hi, lo := bits.Mul64(amount, num)
	q, rem := bits.Div64(hi, lo, den)
	if rem != 0 {
		return q + 1
	}
	return q
}
