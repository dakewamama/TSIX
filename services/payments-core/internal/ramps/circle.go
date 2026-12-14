package ramps

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net/http"
	"net/url"
	"strings"
	"time"
)

const (
	CircleProviderName   = "circle_mint"
	CircleSandboxBaseURL = "https://api-sandbox.circle.com"
	CircleSandboxHost    = "api-sandbox.circle.com"
	CircleProductionHost = "api.circle.com"

	defaultHTTPTimeout = 15 * time.Second
	defaultQuoteTTL    = 30 * time.Second
	maxResponseBytes   = 1 << 20 // 1 MiB
)

// CircleConfig configures CircleMintAdapter.
type CircleConfig struct {
	BaseURL         string
	APIKey          string
	HTTPClient      *http.Client
	AllowProduction bool
	Now             func() time.Time
	SupportedAssets []Asset
	QuoteTTL        time.Duration
	Logger          *slog.Logger
}

var _ RampProvider = (*CircleMintAdapter)(nil)

// CircleMintAdapter implements RampProvider against the Circle Mint API (sandbox by default).
type CircleMintAdapter struct {
	baseURL         string
	apiKey          string
	httpClient      *http.Client
	allowProduction bool
	now             func() time.Time
	supportedAssets []Asset
	quoteTTL        time.Duration
	logger          *slog.Logger
}

// MockWireRequest simulates an incoming sandbox fiat wire to credit a Circle Mint account.
type MockWireRequest struct {
	TrackingRef              string
	BeneficiaryAccountNumber string
	AmountBaseUnits          uint64
	Decimals                 uint8
	FiatCurrency             string
}

// MockWireResult captures the response from Circle's sandbox mock wire endpoint.
type MockWireResult struct {
	TrackingRef     string
	Status          TransferStatus
	AmountBaseUnits uint64
	FiatCurrency    string
}

// NewCircleMintAdapter constructs a CircleMintAdapter with a sandbox/devnet guard.
// Production hosts such as api.circle.com are rejected unless AllowProduction is true.
func NewCircleMintAdapter(cfg CircleConfig) (*CircleMintAdapter, error) {
	baseURL := strings.TrimSpace(cfg.BaseURL)
	if baseURL == "" {
		baseURL = CircleSandboxBaseURL
	}
	baseURL = strings.TrimRight(baseURL, "/")

	if err := validateCircleBaseURL(baseURL, cfg.AllowProduction); err != nil {
		return nil, err
	}

	apiKey := strings.TrimSpace(cfg.APIKey)
	if apiKey == "" {
		return nil, errors.New("circle mint API key is required")
	}

	client := cfg.HTTPClient
	if client == nil {
		client = &http.Client{Timeout: defaultHTTPTimeout}
	}

	nowFn := cfg.Now
	if nowFn == nil {
		nowFn = time.Now
	}

	assets := cfg.SupportedAssets
	if len(assets) == 0 {
		assets = []Asset{DefaultDevnetUSDC()}
	}
	for _, a := range assets {
		if err := a.Validate(); err != nil {
			return nil, fmt.Errorf("invalid supported asset: %w", err)
		}
	}

	quoteTTL := cfg.QuoteTTL
	if quoteTTL <= 0 {
		quoteTTL = defaultQuoteTTL
	}

	logger := cfg.Logger
	if logger == nil {
		logger = slog.Default()
	}

	return &CircleMintAdapter{
		baseURL:         baseURL,
		apiKey:          apiKey,
		httpClient:      client,
		allowProduction: cfg.AllowProduction,
		now:             nowFn,
		supportedAssets: append([]Asset(nil), assets...),
		quoteTTL:        quoteTTL,
		logger:          logger,
	}, nil
}

func validateCircleBaseURL(raw string, allowProduction bool) error {
	u, err := url.Parse(raw)
	if err != nil {
		return fmt.Errorf("invalid circle base URL: %w", err)
	}
	if u.Scheme != "https" && u.Scheme != "http" {
		return fmt.Errorf("invalid circle base URL scheme %q", u.Scheme)
	}
	host := strings.ToLower(u.Hostname())
	if host == "" {
		return errors.New("circle base URL must include a host")
	}

	isLoopback := host == "localhost" || host == "127.0.0.1" || host == "::1"
	if u.Scheme == "http" && !isLoopback {
		return fmt.Errorf("circle base URL must use https for non-loopback host %q", host)
	}

	if !allowProduction {
		if host != CircleSandboxHost && !isLoopback {
			return fmt.Errorf("%w: host %q is not sandbox (%s)", ErrProductionDisallowed, host, CircleSandboxHost)
		}
	}

	return nil
}

// Name returns the canonical provider name.
func (c *CircleMintAdapter) Name() string {
	return CircleProviderName
}

// Quote returns a 1:1 USD/USDC conversion quote in integer base units.
func (c *CircleMintAdapter) Quote(_ context.Context, req QuoteRequest) (Quote, error) {
	if req.Direction != DirectionOnRamp && req.Direction != DirectionOffRamp {
		return Quote{}, fmt.Errorf("%w: unsupported direction %q", ErrUnsupportedCurrency, req.Direction)
	}
	if !strings.EqualFold(req.FiatCurrency, "USD") {
		return Quote{}, fmt.Errorf("%w: only USD is supported, got %q", ErrUnsupportedCurrency, req.FiatCurrency)
	}
	if err := c.requireSupportedAsset(req.Asset); err != nil {
		return Quote{}, err
	}
	if req.AmountBaseUnits == 0 {
		return Quote{}, ErrInvalidAmount
	}

	now := c.now().UTC()
	return Quote{
		QuoteID:       fmt.Sprintf("circle-quote-%d", now.UnixNano()),
		Provider:      CircleProviderName,
		Direction:     req.Direction,
		FiatCurrency:  "USD",
		Asset:         req.Asset,
		SendAmount:    req.AmountBaseUnits,
		ReceiveAmount: req.AmountBaseUnits,
		FeeAmount:     0,
		ExpiresAt:     now.Add(c.quoteTTL),
	}, nil
}

// SimulateMockWire triggers Circle Mint's sandbox-only mock wire endpoint
// (POST /v1/mocks/payments/wire) to simulate incoming USD funds.
func (c *CircleMintAdapter) SimulateMockWire(ctx context.Context, req MockWireRequest) (MockWireResult, error) {
	if c.allowProduction {
		u, err := url.Parse(c.baseURL)
		if err == nil {
			host := strings.ToLower(u.Hostname())
			if host == CircleProductionHost {
				return MockWireResult{}, fmt.Errorf("%w: mock wire is sandbox-only", ErrProductionDisallowed)
			}
		}
	}
	if strings.TrimSpace(req.TrackingRef) == "" {
		return MockWireResult{}, fmt.Errorf("%w: tracking reference is required", ErrProviderRejected)
	}
	if strings.TrimSpace(req.BeneficiaryAccountNumber) == "" {
		return MockWireResult{}, fmt.Errorf("%w: beneficiary account number is required", ErrProviderRejected)
	}
	if req.AmountBaseUnits == 0 {
		return MockWireResult{}, ErrInvalidAmount
	}
	fiat := strings.ToUpper(strings.TrimSpace(req.FiatCurrency))
	if fiat == "" {
		fiat = "USD"
	}
	if fiat != "USD" {
		return MockWireResult{}, fmt.Errorf("%w: only USD is supported, got %q", ErrUnsupportedCurrency, req.FiatCurrency)
	}
	decimals := req.Decimals
	if decimals == 0 {
		decimals = USDCDecimals
	}

	payload := circleMockWireRequest{
		TrackingRef: req.TrackingRef,
		Amount: circleAmount{
			Amount:   formatCircleDecimal(req.AmountBaseUnits, decimals),
			Currency: fiat,
		},
		BeneficiaryBank: circleMockWireBeneficiary{
			AccountNumber: req.BeneficiaryAccountNumber,
		},
	}

	var resp circleEnvelope[circleMockWireData]
	if err := c.doJSON(ctx, http.MethodPost, "/v1/mocks/payments/wire", "", payload, &resp); err != nil {
		return MockWireResult{}, err
	}

	status, err := MapCircleStatus(resp.Data.Status)
	if err != nil {
		return MockWireResult{
			TrackingRef: resp.Data.TrackingRef,
			Status:      StatusUnresolved,
		}, err
	}

	parsedAmt, err := ParseBaseUnits(resp.Data.Amount.Amount, decimals)
	if err != nil {
		return MockWireResult{
			TrackingRef: resp.Data.TrackingRef,
			Status:      StatusUnresolved,
		}, fmt.Errorf("%w: invalid mock wire amount: %v", ErrUnresolved, err)
	}

	return MockWireResult{
		TrackingRef:     resp.Data.TrackingRef,
		Status:          status,
		AmountBaseUnits: parsedAmt,
		FiatCurrency:    resp.Data.Amount.Currency,
	}, nil
}

// CreateOnRamp creates a Circle Mint USDC transfer to a Solana destination address.
// When TrackingRef and BeneficiaryAccountNumber are provided, it first triggers
// the sandbox mock wire so the wire produces USDC at the destination.
func (c *CircleMintAdapter) CreateOnRamp(ctx context.Context, req OnRampRequest) (Transfer, error) {
	if !IsValidUUID(req.IdempotencyKey) {
		return Transfer{}, fmt.Errorf("%w: got %q", ErrInvalidIdempotencyKey, req.IdempotencyKey)
	}
	if err := c.requireSupportedAsset(req.Asset); err != nil {
		return Transfer{}, err
	}
	if req.AmountBaseUnits == 0 {
		return Transfer{}, ErrInvalidAmount
	}
	fiat := strings.ToUpper(strings.TrimSpace(req.FiatCurrency))
	if fiat == "" {
		fiat = "USD"
	}
	if fiat != "USD" {
		return Transfer{}, fmt.Errorf("%w: only USD is supported, got %q", ErrUnsupportedCurrency, req.FiatCurrency)
	}
	if strings.TrimSpace(req.DestinationAddress) == "" {
		return Transfer{}, fmt.Errorf("%w: destination address is required", ErrProviderRejected)
	}

	if strings.TrimSpace(req.TrackingRef) != "" && strings.TrimSpace(req.BeneficiaryAccountNumber) != "" {
		if _, err := c.SimulateMockWire(ctx, MockWireRequest{
			TrackingRef:              req.TrackingRef,
			BeneficiaryAccountNumber: req.BeneficiaryAccountNumber,
			AmountBaseUnits:          req.AmountBaseUnits,
			Decimals:                 req.Asset.Decimals,
			FiatCurrency:             fiat,
		}); err != nil {
			return Transfer{Status: StatusUnresolved, Direction: DirectionOnRamp, Provider: CircleProviderName, Asset: req.Asset}, err
		}
	}

	payload := circleTransferRequest{
		IdempotencyKey: req.IdempotencyKey,
		Destination: circleTransferDestination{
			Type:    "blockchain",
			Address: req.DestinationAddress,
			Chain:   "SOL",
		},
		Amount: circleAmount{
			Amount:   formatCircleDecimal(req.AmountBaseUnits, req.Asset.Decimals),
			Currency: fiat,
		},
	}
	if strings.TrimSpace(req.SourceWalletID) != "" {
		payload.Source = &circleTransferSource{
			Type: "wallet",
			ID:   req.SourceWalletID,
		}
	}

	var resp circleEnvelope[circleTransferData]
	if err := c.doJSON(ctx, http.MethodPost, "/v1/businessAccount/transfers", req.IdempotencyKey, payload, &resp); err != nil {
		if errors.Is(err, ErrUnresolved) {
			return Transfer{
				Provider:        CircleProviderName,
				Direction:       DirectionOnRamp,
				Status:          StatusUnresolved,
				FiatCurrency:    fiat,
				Asset:           req.Asset,
				AmountBaseUnits: req.AmountBaseUnits,
				Destination:     req.DestinationAddress,
				TrackingRef:     req.TrackingRef,
			}, err
		}
		return Transfer{}, err
	}

	transfer, err := normalizeCircleTransfer(resp.Data, DirectionOnRamp, req.Asset)
	if transfer.TrackingRef == "" {
		transfer.TrackingRef = req.TrackingRef
	}
	return transfer, err
}

// CreateOffRamp creates a Circle Mint fiat wire payout from stablecoin funds.
func (c *CircleMintAdapter) CreateOffRamp(ctx context.Context, req OffRampRequest) (Transfer, error) {
	if !IsValidUUID(req.IdempotencyKey) {
		return Transfer{}, fmt.Errorf("%w: got %q", ErrInvalidIdempotencyKey, req.IdempotencyKey)
	}
	if err := c.requireSupportedAsset(req.Asset); err != nil {
		return Transfer{}, err
	}
	if req.AmountBaseUnits == 0 {
		return Transfer{}, ErrInvalidAmount
	}
	fiat := strings.ToUpper(strings.TrimSpace(req.FiatCurrency))
	if fiat == "" {
		fiat = "USD"
	}
	if fiat != "USD" {
		return Transfer{}, fmt.Errorf("%w: only USD is supported, got %q", ErrUnsupportedCurrency, req.FiatCurrency)
	}
	if strings.TrimSpace(req.DestinationBankID) == "" {
		return Transfer{}, fmt.Errorf("%w: destination bank ID is required", ErrProviderRejected)
	}

	payload := circlePayoutRequest{
		IdempotencyKey: req.IdempotencyKey,
		Destination: circlePayoutDestination{
			Type: "wire",
			ID:   req.DestinationBankID,
		},
		Amount: circleAmount{
			Amount:   formatCircleDecimal(req.AmountBaseUnits, req.Asset.Decimals),
			Currency: fiat,
		},
	}
	if strings.TrimSpace(req.SourceWalletID) != "" {
		payload.Source = &circleTransferSource{
			Type: "wallet",
			ID:   req.SourceWalletID,
		}
	}

	var resp circleEnvelope[circlePayoutData]
	if err := c.doJSON(ctx, http.MethodPost, "/v1/businessAccount/payouts", req.IdempotencyKey, payload, &resp); err != nil {
		if errors.Is(err, ErrUnresolved) {
			return Transfer{
				Provider:        CircleProviderName,
				Direction:       DirectionOffRamp,
				Status:          StatusUnresolved,
				FiatCurrency:    fiat,
				Asset:           req.Asset,
				AmountBaseUnits: req.AmountBaseUnits,
				Destination:     req.DestinationBankID,
			}, err
		}
		return Transfer{}, err
	}

	return normalizeCirclePayout(resp.Data, req.Asset)
}

// GetTransferStatus fetches the current status of a Circle transfer or payout.
func (c *CircleMintAdapter) GetTransferStatus(ctx context.Context, transferID string, direction Direction) (Transfer, error) {
	id := strings.TrimSpace(transferID)
	if id == "" {
		return Transfer{}, fmt.Errorf("%w: transfer ID is required", ErrProviderRejected)
	}

	asset := c.supportedAssets[0]

	switch direction {
	case DirectionOnRamp:
		var resp circleEnvelope[circleTransferData]
		path := "/v1/businessAccount/transfers/" + url.PathEscape(id)
		if err := c.doJSON(ctx, http.MethodGet, path, "", nil, &resp); err != nil {
			if errors.Is(err, ErrUnresolved) {
				return Transfer{ID: id, Provider: CircleProviderName, Direction: direction, Status: StatusUnresolved, Asset: asset}, err
			}
			return Transfer{}, err
		}
		return normalizeCircleTransfer(resp.Data, DirectionOnRamp, asset)

	case DirectionOffRamp:
		var resp circleEnvelope[circlePayoutData]
		path := "/v1/businessAccount/payouts/" + url.PathEscape(id)
		if err := c.doJSON(ctx, http.MethodGet, path, "", nil, &resp); err != nil {
			if errors.Is(err, ErrUnresolved) {
				return Transfer{ID: id, Provider: CircleProviderName, Direction: direction, Status: StatusUnresolved, Asset: asset}, err
			}
			return Transfer{}, err
		}
		return normalizeCirclePayout(resp.Data, asset)

	default:
		return Transfer{}, fmt.Errorf("%w: unsupported direction %q", ErrUnsupportedCurrency, direction)
	}
}

// MapCircleStatus maps Circle Mint transfer/payout statuses to normalized TransferStatus.
// Unknown statuses return StatusUnresolved and ErrUnresolved so callers reconcile instead of failing over.
func MapCircleStatus(raw string) (TransferStatus, error) {
	switch strings.ToLower(strings.TrimSpace(raw)) {
	case "pending", "running":
		return StatusPending, nil
	case "complete":
		return StatusCompleted, nil
	case "failed":
		return StatusFailed, nil
	default:
		return StatusUnresolved, fmt.Errorf("%w: unknown circle status %q", ErrUnresolved, raw)
	}
}

func (c *CircleMintAdapter) requireSupportedAsset(asset Asset) error {
	if err := asset.Validate(); err != nil {
		return err
	}
	for _, supported := range c.supportedAssets {
		if supported.Equal(asset) {
			return nil
		}
	}
	return fmt.Errorf("%w: unsupported asset %s on %s", ErrUnsupportedCurrency, asset.Mint, asset.Network)
}

func (c *CircleMintAdapter) doJSON(ctx context.Context, method, path, idempotencyKey string, reqBody any, out any) error {
	var bodyReader io.Reader
	if reqBody != nil {
		encoded, err := json.Marshal(reqBody)
		if err != nil {
			return fmt.Errorf("marshal circle request: %w", err)
		}
		bodyReader = bytes.NewReader(encoded)
	}

	req, err := http.NewRequestWithContext(ctx, method, c.baseURL+path, bodyReader)
	if err != nil {
		return fmt.Errorf("build circle request: %w", err)
	}
	req.Header.Set("Authorization", "Bearer "+c.apiKey)
	req.Header.Set("Accept", "application/json")
	if reqBody != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	if idempotencyKey != "" {
		req.Header.Set("Idempotency-Key", idempotencyKey)
	}

	resp, err := c.httpClient.Do(req)
	if err != nil {
		c.logger.Warn("circle request transport failure; marking unresolved",
			slog.String("method", method),
			slog.String("path", path),
		)
		return fmt.Errorf("%w: circle transport error: %w", ErrUnresolved, err)
	}
	defer resp.Body.Close()

	rawBody, err := io.ReadAll(io.LimitReader(resp.Body, maxResponseBytes))
	if err != nil {
		return fmt.Errorf("%w: failed reading circle response: %w", ErrUnresolved, err)
	}

	if resp.StatusCode >= 500 || resp.StatusCode == http.StatusRequestTimeout || resp.StatusCode == http.StatusTooManyRequests {
		return fmt.Errorf("%w: circle returned status %d", ErrUnresolved, resp.StatusCode)
	}

	if resp.StatusCode >= 400 {
		var errResp circleErrorResponse
		_ = json.Unmarshal(rawBody, &errResp)
		if errResp.Message != "" {
			return fmt.Errorf("%w: status %d (code %d): %s", ErrProviderRejected, resp.StatusCode, errResp.Code, errResp.Message)
		}
		return fmt.Errorf("%w: status %d", ErrProviderRejected, resp.StatusCode)
	}

	if out != nil {
		if err := json.Unmarshal(rawBody, out); err != nil {
			return fmt.Errorf("%w: invalid circle JSON response: %w", ErrUnresolved, err)
		}
	}
	return nil
}

func normalizeCircleTransfer(data circleTransferData, direction Direction, asset Asset) (Transfer, error) {
	status, statusErr := MapCircleStatus(data.Status)
	amount, amtErr := ParseBaseUnits(data.Amount.Amount, asset.Decimals)

	var fee uint64
	if data.Fees != nil && data.Fees.Amount != "" {
		parsedFee, err := ParseBaseUnits(data.Fees.Amount, asset.Decimals)
		if err != nil {
			return Transfer{
				ID:        data.ID,
				Provider:  CircleProviderName,
				Direction: direction,
				Status:    StatusUnresolved,
				Asset:     asset,
			}, fmt.Errorf("%w: invalid circle fee amount: %v", ErrUnresolved, err)
		}
		fee = parsedFee
	}

	t := Transfer{
		ID:              data.ID,
		Provider:        CircleProviderName,
		Direction:       direction,
		Status:          status,
		FiatCurrency:    data.Amount.Currency,
		Asset:           asset,
		AmountBaseUnits: amount,
		FeeBaseUnits:    fee,
		Destination:     data.Destination.Address,
		TransactionHash: data.TransactionHash,
		ErrorCode:       data.ErrorCode,
		CreatedAt:       parseRFC3339(data.CreateDate),
		UpdatedAt:       parseRFC3339(data.UpdateDate),
	}

	if statusErr != nil {
		return t, statusErr
	}
	if amtErr != nil {
		t.Status = StatusUnresolved
		return t, fmt.Errorf("%w: invalid circle transfer amount: %v", ErrUnresolved, amtErr)
	}
	return t, nil
}

func normalizeCirclePayout(data circlePayoutData, asset Asset) (Transfer, error) {
	status, statusErr := MapCircleStatus(data.Status)
	amount, amtErr := ParseBaseUnits(data.Amount.Amount, asset.Decimals)

	var fee uint64
	if data.Fees != nil && data.Fees.Amount != "" {
		parsedFee, err := ParseBaseUnits(data.Fees.Amount, asset.Decimals)
		if err != nil {
			return Transfer{
				ID:        data.ID,
				Provider:  CircleProviderName,
				Direction: DirectionOffRamp,
				Status:    StatusUnresolved,
				Asset:     asset,
			}, fmt.Errorf("%w: invalid circle payout fee: %v", ErrUnresolved, err)
		}
		fee = parsedFee
	}

	t := Transfer{
		ID:              data.ID,
		Provider:        CircleProviderName,
		Direction:       DirectionOffRamp,
		Status:          status,
		FiatCurrency:    data.Amount.Currency,
		Asset:           asset,
		AmountBaseUnits: amount,
		FeeBaseUnits:    fee,
		Destination:     data.Destination.ID,
		TrackingRef:     data.TrackingRef,
		ErrorCode:       data.ErrorCode,
		CreatedAt:       parseRFC3339(data.CreateDate),
		UpdatedAt:       parseRFC3339(data.UpdateDate),
	}

	if statusErr != nil {
		return t, statusErr
	}
	if amtErr != nil {
		t.Status = StatusUnresolved
		return t, fmt.Errorf("%w: invalid circle payout amount: %v", ErrUnresolved, amtErr)
	}
	return t, nil
}

func parseRFC3339(s string) time.Time {
	if s == "" {
		return time.Time{}
	}
	ts, err := time.Parse(time.RFC3339Nano, s)
	if err != nil {
		return time.Time{}
	}
	return ts.UTC()
}

type circleEnvelope[T any] struct {
	Data T `json:"data"`
}

type circleErrorResponse struct {
	Code    int    `json:"code"`
	Message string `json:"message"`
}

type circleAmount struct {
	Amount   string `json:"amount"`
	Currency string `json:"currency"`
}

type circleTransferSource struct {
	Type string `json:"type"`
	ID   string `json:"id"`
}

type circleTransferDestination struct {
	Type    string `json:"type"`
	Address string `json:"address"`
	Chain   string `json:"chain"`
}

type circleTransferRequest struct {
	IdempotencyKey string                    `json:"idempotencyKey"`
	Source         *circleTransferSource     `json:"source,omitempty"`
	Destination    circleTransferDestination `json:"destination"`
	Amount         circleAmount              `json:"amount"`
}

type circleTransferData struct {
	ID              string                    `json:"id"`
	Status          string                    `json:"status"`
	Amount          circleAmount              `json:"amount"`
	Fees            *circleAmount             `json:"fees,omitempty"`
	Destination     circleTransferDestination `json:"destination"`
	TransactionHash string                    `json:"transactionHash,omitempty"`
	ErrorCode       string                    `json:"errorCode,omitempty"`
	CreateDate      string                    `json:"createDate,omitempty"`
	UpdateDate      string                    `json:"updateDate,omitempty"`
}

type circlePayoutDestination struct {
	Type string `json:"type"`
	ID   string `json:"id"`
}

type circlePayoutRequest struct {
	IdempotencyKey string                  `json:"idempotencyKey"`
	Source         *circleTransferSource   `json:"source,omitempty"`
	Destination    circlePayoutDestination `json:"destination"`
	Amount         circleAmount            `json:"amount"`
}

type circlePayoutData struct {
	ID          string                  `json:"id"`
	Status      string                  `json:"status"`
	Amount      circleAmount            `json:"amount"`
	Fees        *circleAmount           `json:"fees,omitempty"`
	Destination circlePayoutDestination `json:"destination"`
	TrackingRef string                  `json:"trackingRef,omitempty"`
	ErrorCode   string                  `json:"errorCode,omitempty"`
	CreateDate  string                  `json:"createDate,omitempty"`
	UpdateDate  string                  `json:"updateDate,omitempty"`
}

type circleMockWireBeneficiary struct {
	AccountNumber string `json:"accountNumber"`
}

type circleMockWireRequest struct {
	TrackingRef     string                    `json:"trackingRef"`
	Amount          circleAmount              `json:"amount"`
	BeneficiaryBank circleMockWireBeneficiary `json:"beneficiaryBank"`
}

type circleMockWireData struct {
	TrackingRef string       `json:"trackingRef"`
	Amount      circleAmount `json:"amount"`
	Status      string       `json:"status"`
}
