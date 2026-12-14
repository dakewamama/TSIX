package ramps

import (
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/hmac"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"math"
	"net/http"
	"net/http/httptest"
	"strings"
	"sync/atomic"
	"testing"
	"time"
)

const (
	testUUID1      = "11111111-2222-4333-8444-555555555555"
	testUUID2      = "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee"
	testSolAddress = "9xQeWvG816bUx9EPjHmaT23yvVM2ZWbrrpZb9PusVFin"
)

func TestNewCircleMintAdapter_ProductionGuard(t *testing.T) {
	tests := []struct {
		name            string
		baseURL         string
		allowProduction bool
		wantErr         error
	}{
		{
			name:    "default sandbox URL allowed",
			baseURL: "",
		},
		{
			name:    "explicit sandbox URL allowed",
			baseURL: CircleSandboxBaseURL,
		},
		{
			name:    "loopback httptest allowed",
			baseURL: "http://127.0.0.1:8080",
		},
		{
			name:    "production host refused by default",
			baseURL: "https://api.circle.com",
			wantErr: ErrProductionDisallowed,
		},
		{
			name:    "arbitrary non-sandbox host refused by default",
			baseURL: "https://api-prod.circle.com",
			wantErr: ErrProductionDisallowed,
		},
		{
			name:            "production host allowed when explicitly opted in",
			baseURL:         "https://api.circle.com",
			allowProduction: true,
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			adapter, err := NewCircleMintAdapter(CircleConfig{
				BaseURL:         tc.baseURL,
				APIKey:          "sandbox-test-key",
				AllowProduction: tc.allowProduction,
			})
			if tc.wantErr != nil {
				if !errors.Is(err, tc.wantErr) {
					t.Fatalf("expected error %v, got %v", tc.wantErr, err)
				}
				return
			}
			if err != nil {
				t.Fatalf("unexpected error: %v", err)
			}
			if adapter.Name() != CircleProviderName {
				t.Fatalf("expected provider name %q, got %q", CircleProviderName, adapter.Name())
			}
		})
	}
}

func TestDecimalConversion_FloatFree(t *testing.T) {
	formatCases := []struct {
		amount   uint64
		decimals uint8
		want     string
	}{
		{0, 6, "0.000000"},
		{1, 6, "0.000001"},
		{500_000, 6, "0.500000"},
		{1_000_000, 6, "1.000000"},
		{123_456_789, 6, "123.456789"},
		{10050, 2, "100.50"},
		{42, 0, "42"},
		{math.MaxUint64, 6, "18446744073709.551615"},
	}

	for _, tc := range formatCases {
		got := FormatBaseUnits(tc.amount, tc.decimals)
		if got != tc.want {
			t.Errorf("FormatBaseUnits(%d, %d) = %q, want %q", tc.amount, tc.decimals, got, tc.want)
		}
		roundTrip, err := ParseBaseUnits(got, tc.decimals)
		if err != nil {
			t.Errorf("ParseBaseUnits(%q, %d) unexpected error: %v", got, tc.decimals, err)
		}
		if roundTrip != tc.amount {
			t.Errorf("ParseBaseUnits(%q, %d) = %d, want %d", got, tc.decimals, roundTrip, tc.amount)
		}
	}

	parseValid := []struct {
		input    string
		decimals uint8
		want     uint64
	}{
		{"0", 6, 0},
		{"100", 6, 100_000_000},
		{"100.5", 6, 100_500_000},
		{"100.50", 6, 100_500_000},
		{"0.000001", 6, 1},
		{"18446744073709.551615", 6, math.MaxUint64},
	}
	for _, tc := range parseValid {
		got, err := ParseBaseUnits(tc.input, tc.decimals)
		if err != nil {
			t.Errorf("ParseBaseUnits(%q, %d) unexpected error: %v", tc.input, tc.decimals, err)
		}
		if got != tc.want {
			t.Errorf("ParseBaseUnits(%q, %d) = %d, want %d", tc.input, tc.decimals, got, tc.want)
		}
	}

	parseInvalid := []struct {
		input    string
		decimals uint8
	}{
		{"", 6},
		{"-1.00", 6},
		{"1.1234567", 6},
		{"1.2.3", 6},
		{"1.", 6},
		{".5", 6},
		{" 1.00", 6},
		{"1e6", 6},
		{"abc", 6},
		{"18446744073709.551616", 6},
		{"9999999999999999999999999", 6},
	}
	for _, tc := range parseInvalid {
		if _, err := ParseBaseUnits(tc.input, tc.decimals); !errors.Is(err, ErrInvalidAmount) {
			t.Errorf("ParseBaseUnits(%q, %d) expected ErrInvalidAmount, got %v", tc.input, tc.decimals, err)
		}
	}
}

func TestCircleMintAdapter_Quote(t *testing.T) {
	fixedNow := time.Date(2026, 12, 14, 12, 0, 0, 0, time.UTC)
	adapter, err := NewCircleMintAdapter(CircleConfig{
		APIKey:   "sandbox-test-key",
		Now:      func() time.Time { return fixedNow },
		QuoteTTL: 45 * time.Second,
	})
	if err != nil {
		t.Fatalf("NewCircleMintAdapter: %v", err)
	}

	q, err := adapter.Quote(context.Background(), QuoteRequest{
		Direction:       DirectionOnRamp,
		FiatCurrency:    "USD",
		Asset:           DefaultDevnetUSDC(),
		AmountBaseUnits: 250_000_000,
	})
	if err != nil {
		t.Fatalf("Quote: %v", err)
	}
	if q.SendAmount != 250_000_000 || q.ReceiveAmount != 250_000_000 || q.FeeAmount != 0 {
		t.Fatalf("unexpected quote amounts: %+v", q)
	}
	if !q.ExpiresAt.Equal(fixedNow.Add(45 * time.Second)) {
		t.Fatalf("unexpected quote expiry: %v", q.ExpiresAt)
	}

	if _, err := adapter.Quote(context.Background(), QuoteRequest{
		Direction:       DirectionOnRamp,
		FiatCurrency:    "EUR",
		Asset:           DefaultDevnetUSDC(),
		AmountBaseUnits: 1_000_000,
	}); !errors.Is(err, ErrUnsupportedCurrency) {
		t.Fatalf("expected ErrUnsupportedCurrency for EUR, got %v", err)
	}

	if _, err := adapter.Quote(context.Background(), QuoteRequest{
		Direction:       DirectionOnRamp,
		FiatCurrency:    "USD",
		Asset:           DefaultDevnetUSDC(),
		AmountBaseUnits: 0,
	}); !errors.Is(err, ErrInvalidAmount) {
		t.Fatalf("expected ErrInvalidAmount for zero amount, got %v", err)
	}
}

func TestCircleMintAdapter_SandboxOnRampMockWireToUSDC(t *testing.T) {
	var mockWireCalled atomic.Bool
	var transferCalled atomic.Bool
	var pollCount atomic.Int32

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if got := r.Header.Get("Authorization"); got != "Bearer sandbox-api-key" {
			t.Errorf("unexpected Authorization header: %q", got)
		}
		w.Header().Set("Content-Type", "application/json")

		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/v1/mocks/payments/wire":
			mockWireCalled.Store(true)
			var req circleMockWireRequest
			if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
				t.Errorf("decode mock wire: %v", err)
			}
			if req.TrackingRef != "CIR2XYZ123" || req.Amount.Amount != "100.50" || req.Amount.Currency != "USD" {
				t.Errorf("unexpected mock wire payload: %+v", req)
			}
			_ = json.NewEncoder(w).Encode(map[string]any{
				"data": map[string]any{
					"trackingRef": req.TrackingRef,
					"amount":      map[string]string{"amount": "100.50", "currency": "USD"},
					"status":      "pending",
				},
			})

		case r.Method == http.MethodPost && r.URL.Path == "/v1/businessAccount/transfers":
			transferCalled.Store(true)
			if got := r.Header.Get("Idempotency-Key"); got != testUUID1 {
				t.Errorf("expected Idempotency-Key header %q, got %q", testUUID1, got)
			}
			var req circleTransferRequest
			if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
				t.Errorf("decode transfer: %v", err)
			}
			if req.IdempotencyKey != testUUID1 {
				t.Errorf("expected body idempotencyKey %q, got %q", testUUID1, req.IdempotencyKey)
			}
			if req.Destination.Chain != "SOL" || req.Destination.Address != testSolAddress {
				t.Errorf("unexpected destination: %+v", req.Destination)
			}
			if req.Amount.Amount != "100.50" {
				t.Errorf("expected decimal amount 100.50, got %q", req.Amount.Amount)
			}
			_ = json.NewEncoder(w).Encode(map[string]any{
				"data": map[string]any{
					"id":     "xfer-001",
					"status": "pending",
					"amount": map[string]string{"amount": "100.50", "currency": "USD"},
					"destination": map[string]string{
						"type":    "blockchain",
						"address": testSolAddress,
						"chain":   "SOL",
					},
					"createDate": "2026-12-14T12:00:00Z",
				},
			})

		case r.Method == http.MethodGet && r.URL.Path == "/v1/businessAccount/transfers/xfer-001":
			n := pollCount.Add(1)
			status := "running"
			txHash := ""
			if n >= 2 {
				status = "complete"
				txHash = "5xSolanaTxSignature123456789"
			}
			_ = json.NewEncoder(w).Encode(map[string]any{
				"data": map[string]any{
					"id":              "xfer-001",
					"status":          status,
					"amount":          map[string]string{"amount": "100.50", "currency": "USD"},
					"transactionHash": txHash,
					"destination": map[string]string{
						"type":    "blockchain",
						"address": testSolAddress,
						"chain":   "SOL",
					},
				},
			})

		default:
			t.Errorf("unexpected request: %s %s", r.Method, r.URL.Path)
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	defer srv.Close()

	adapter, err := NewCircleMintAdapter(CircleConfig{
		BaseURL: srv.URL,
		APIKey:  "sandbox-api-key",
	})
	if err != nil {
		t.Fatalf("NewCircleMintAdapter: %v", err)
	}

	transfer, err := adapter.CreateOnRamp(context.Background(), OnRampRequest{
		IdempotencyKey:           testUUID1,
		FiatCurrency:             "USD",
		Asset:                    DefaultDevnetUSDC(),
		AmountBaseUnits:          100_500_000,
		SourceWalletID:           "wallet-master-1",
		DestinationAddress:       testSolAddress,
		TrackingRef:              "CIR2XYZ123",
		BeneficiaryAccountNumber: "1234567890",
	})
	if err != nil {
		t.Fatalf("CreateOnRamp: %v", err)
	}
	if !mockWireCalled.Load() || !transferCalled.Load() {
		t.Fatalf("expected both mock wire and transfer calls")
	}
	if transfer.ID != "xfer-001" || transfer.Status != StatusPending || transfer.AmountBaseUnits != 100_500_000 {
		t.Fatalf("unexpected initial transfer: %+v", transfer)
	}

	// Poll 1: running -> StatusPending
	running, err := adapter.GetTransferStatus(context.Background(), "xfer-001", DirectionOnRamp)
	if err != nil {
		t.Fatalf("GetTransferStatus (running): %v", err)
	}
	if running.Status != StatusPending {
		t.Fatalf("expected running to map to StatusPending, got %q", running.Status)
	}

	// Poll 2: complete -> StatusCompleted with Solana tx hash
	completed, err := adapter.GetTransferStatus(context.Background(), "xfer-001", DirectionOnRamp)
	if err != nil {
		t.Fatalf("GetTransferStatus (complete): %v", err)
	}
	if completed.Status != StatusCompleted || completed.TransactionHash != "5xSolanaTxSignature123456789" {
		t.Fatalf("unexpected completed transfer: %+v", completed)
	}
}

func TestCircleMintAdapter_OffRampPayoutTrackedToCompletion(t *testing.T) {
	var pollCount atomic.Int32

	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.Header().Set("Content-Type", "application/json")
		switch {
		case r.Method == http.MethodPost && r.URL.Path == "/v1/businessAccount/payouts":
			if got := r.Header.Get("Idempotency-Key"); got != testUUID2 {
				t.Errorf("expected Idempotency-Key header %q, got %q", testUUID2, got)
			}
			var req circlePayoutRequest
			if err := json.NewDecoder(r.Body).Decode(&req); err != nil {
				t.Errorf("decode payout: %v", err)
			}
			if req.IdempotencyKey != testUUID2 || req.Destination.ID != "bank-acct-1" || req.Amount.Amount != "500.25" {
				t.Errorf("unexpected payout request: %+v", req)
			}
			_ = json.NewEncoder(w).Encode(map[string]any{
				"data": map[string]any{
					"id":          "payout-001",
					"status":      "pending",
					"amount":      map[string]string{"amount": "500.25", "currency": "USD"},
					"fees":        map[string]string{"amount": "0.00", "currency": "USD"},
					"destination": map[string]string{"type": "wire", "id": "bank-acct-1"},
					"trackingRef": "WIRE-REF-99",
				},
			})

		case r.Method == http.MethodGet && r.URL.Path == "/v1/businessAccount/payouts/payout-001":
			status := "pending"
			if pollCount.Add(1) >= 2 {
				status = "complete"
			}
			_ = json.NewEncoder(w).Encode(map[string]any{
				"data": map[string]any{
					"id":          "payout-001",
					"status":      status,
					"amount":      map[string]string{"amount": "500.25", "currency": "USD"},
					"destination": map[string]string{"type": "wire", "id": "bank-acct-1"},
					"trackingRef": "WIRE-REF-99",
				},
			})

		default:
			w.WriteHeader(http.StatusNotFound)
		}
	}))
	defer srv.Close()

	adapter, err := NewCircleMintAdapter(CircleConfig{
		BaseURL: srv.URL,
		APIKey:  "sandbox-api-key",
	})
	if err != nil {
		t.Fatalf("NewCircleMintAdapter: %v", err)
	}

	payout, err := adapter.CreateOffRamp(context.Background(), OffRampRequest{
		IdempotencyKey:    testUUID2,
		FiatCurrency:      "USD",
		Asset:             DefaultDevnetUSDC(),
		AmountBaseUnits:   500_250_000,
		SourceWalletID:    "wallet-master-1",
		DestinationBankID: "bank-acct-1",
	})
	if err != nil {
		t.Fatalf("CreateOffRamp: %v", err)
	}
	if payout.ID != "payout-001" || payout.Direction != DirectionOffRamp || payout.Status != StatusPending {
		t.Fatalf("unexpected payout: %+v", payout)
	}

	p1, err := adapter.GetTransferStatus(context.Background(), "payout-001", DirectionOffRamp)
	if err != nil || p1.Status != StatusPending {
		t.Fatalf("expected pending payout, got %+v, err=%v", p1, err)
	}

	p2, err := adapter.GetTransferStatus(context.Background(), "payout-001", DirectionOffRamp)
	if err != nil || p2.Status != StatusCompleted || p2.AmountBaseUnits != 500_250_000 {
		t.Fatalf("expected completed payout, got %+v, err=%v", p2, err)
	}
}

func TestCircleMintAdapter_IdempotencyKeyRequired(t *testing.T) {
	called := false
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		called = true
		w.WriteHeader(http.StatusOK)
	}))
	defer srv.Close()

	adapter, err := NewCircleMintAdapter(CircleConfig{BaseURL: srv.URL, APIKey: "k"})
	if err != nil {
		t.Fatalf("NewCircleMintAdapter: %v", err)
	}

	for _, badKey := range []string{"", "not-a-uuid", "11111111-2222-4333-8444-55555555555g"} {
		if _, err := adapter.CreateOnRamp(context.Background(), OnRampRequest{
			IdempotencyKey:     badKey,
			FiatCurrency:       "USD",
			Asset:              DefaultDevnetUSDC(),
			AmountBaseUnits:    1_000_000,
			DestinationAddress: testSolAddress,
		}); !errors.Is(err, ErrInvalidIdempotencyKey) {
			t.Errorf("CreateOnRamp(%q) expected ErrInvalidIdempotencyKey, got %v", badKey, err)
		}

		if _, err := adapter.CreateOffRamp(context.Background(), OffRampRequest{
			IdempotencyKey:    badKey,
			FiatCurrency:      "USD",
			Asset:             DefaultDevnetUSDC(),
			AmountBaseUnits:   1_000_000,
			DestinationBankID: "bank-1",
		}); !errors.Is(err, ErrInvalidIdempotencyKey) {
			t.Errorf("CreateOffRamp(%q) expected ErrInvalidIdempotencyKey, got %v", badKey, err)
		}
	}

	if called {
		t.Fatalf("expected network not to be called when idempotency key is invalid")
	}
}

func TestCircleMintAdapter_TimeoutAnd5xxReturnErrUnresolvedNeverFailed(t *testing.T) {
	cases := []struct {
		name    string
		handler http.HandlerFunc
		timeout time.Duration
	}{
		{
			name: "HTTP 500",
			handler: func(w http.ResponseWriter, r *http.Request) {
				w.WriteHeader(http.StatusInternalServerError)
			},
			timeout: 2 * time.Second,
		},
		{
			name: "HTTP 503",
			handler: func(w http.ResponseWriter, r *http.Request) {
				w.WriteHeader(http.StatusServiceUnavailable)
			},
			timeout: 2 * time.Second,
		},
		{
			name: "HTTP 408 timeout",
			handler: func(w http.ResponseWriter, r *http.Request) {
				w.WriteHeader(http.StatusRequestTimeout)
			},
			timeout: 2 * time.Second,
		},
		{
			name: "HTTP 429 rate limit",
			handler: func(w http.ResponseWriter, r *http.Request) {
				w.WriteHeader(http.StatusTooManyRequests)
			},
			timeout: 2 * time.Second,
		},
		{
			name: "client timeout",
			handler: func(w http.ResponseWriter, r *http.Request) {
				time.Sleep(150 * time.Millisecond)
				w.WriteHeader(http.StatusOK)
			},
			timeout: 30 * time.Millisecond,
		},
		{
			name: "malformed JSON",
			handler: func(w http.ResponseWriter, r *http.Request) {
				w.WriteHeader(http.StatusOK)
				_, _ = w.Write([]byte("{not-json"))
			},
			timeout: 2 * time.Second,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			srv := httptest.NewServer(tc.handler)
			defer srv.Close()

			adapter, err := NewCircleMintAdapter(CircleConfig{
				BaseURL:    srv.URL,
				APIKey:     "sandbox-key",
				HTTPClient: &http.Client{Timeout: tc.timeout},
			})
			if err != nil {
				t.Fatalf("NewCircleMintAdapter: %v", err)
			}

			tr, err := adapter.CreateOnRamp(context.Background(), OnRampRequest{
				IdempotencyKey:     testUUID1,
				FiatCurrency:       "USD",
				Asset:              DefaultDevnetUSDC(),
				AmountBaseUnits:    10_000_000,
				DestinationAddress: testSolAddress,
			})
			if !errors.Is(err, ErrUnresolved) {
				t.Fatalf("expected ErrUnresolved, got %v", err)
			}
			if tr.Status == StatusFailed {
				t.Fatalf("transfer must NEVER be marked StatusFailed on %s", tc.name)
			}
			if tr.Status != StatusUnresolved {
				t.Fatalf("expected StatusUnresolved, got %q", tr.Status)
			}
		})
	}
}

func TestCircleMintAdapter_Explicit4xxRejection(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		w.WriteHeader(http.StatusBadRequest)
		_, _ = w.Write([]byte(`{"code":1094,"message":"Insufficient funds"}`))
	}))
	defer srv.Close()

	adapter, err := NewCircleMintAdapter(CircleConfig{BaseURL: srv.URL, APIKey: "secret-should-not-leak"})
	if err != nil {
		t.Fatalf("NewCircleMintAdapter: %v", err)
	}

	_, err = adapter.CreateOffRamp(context.Background(), OffRampRequest{
		IdempotencyKey:    testUUID2,
		FiatCurrency:      "USD",
		Asset:             DefaultDevnetUSDC(),
		AmountBaseUnits:   10_000_000,
		DestinationBankID: "bank-1",
	})
	if !errors.Is(err, ErrProviderRejected) {
		t.Fatalf("expected ErrProviderRejected, got %v", err)
	}
	if errors.Is(err, ErrUnresolved) {
		t.Fatalf("explicit 400 rejection should not be ErrUnresolved")
	}
	if strings.Contains(err.Error(), "secret-should-not-leak") {
		t.Fatalf("API key leaked into error message")
	}
}

func TestMapCircleStatus(t *testing.T) {
	tests := []struct {
		raw     string
		want    TransferStatus
		wantErr error
	}{
		{"pending", StatusPending, nil},
		{"running", StatusPending, nil},
		{"complete", StatusCompleted, nil},
		{"failed", StatusFailed, nil},
		{"PENDING", StatusPending, nil},
		{"unknown_state", StatusUnresolved, ErrUnresolved},
		{"", StatusUnresolved, ErrUnresolved},
	}
	for _, tc := range tests {
		got, err := MapCircleStatus(tc.raw)
		if got != tc.want {
			t.Errorf("MapCircleStatus(%q) status = %q, want %q", tc.raw, got, tc.want)
		}
		if tc.wantErr != nil && !errors.Is(err, tc.wantErr) {
			t.Errorf("MapCircleStatus(%q) err = %v, want %v", tc.raw, err, tc.wantErr)
		}
		if tc.wantErr == nil && err != nil {
			t.Errorf("MapCircleStatus(%q) unexpected err: %v", tc.raw, err)
		}
	}
}

func TestCircleWebhook_VerificationAndParsing(t *testing.T) {
	innerTransfer := `{"clientId":"client-1","notificationType":"transfers","version":2,"transfer":{"id":"xfer-99","status":"complete","amount":{"amount":"42.50","currency":"USD"},"destination":{"type":"blockchain","address":"` + testSolAddress + `","chain":"SOL"},"transactionHash":"5xSig99"}}`
	snsEnvelopeBytes, err := json.Marshal(circleSNSEnvelope{
		Type:      "Notification",
		MessageID: "msg-123",
		Message:   innerTransfer,
		Timestamp: "2026-12-14T12:30:00Z",
	})
	if err != nil {
		t.Fatalf("marshal sns: %v", err)
	}

	// ECDSA P-256 verification
	privKey, err := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	if err != nil {
		t.Fatalf("generate ecdsa key: %v", err)
	}
	digest := sha256.Sum256(snsEnvelopeBytes)
	sigDER, err := ecdsa.SignASN1(rand.Reader, privKey, digest[:])
	if err != nil {
		t.Fatalf("sign ecdsa: %v", err)
	}
	sigB64 := base64.StdEncoding.EncodeToString(sigDER)

	if err := VerifyCircleWebhookECDSA(snsEnvelopeBytes, sigB64, &privKey.PublicKey); err != nil {
		t.Fatalf("VerifyCircleWebhookECDSA valid failed: %v", err)
	}
	if err := VerifyCircleWebhookECDSA(append(snsEnvelopeBytes, ' '), sigB64, &privKey.PublicKey); !errors.Is(err, ErrInvalidWebhook) {
		t.Fatalf("expected ErrInvalidWebhook for tampered body, got %v", err)
	}

	// HMAC-SHA256 verification
	secret := []byte("whsec-test-secret")
	mac := hmac.New(sha256.New, secret)
	mac.Write(snsEnvelopeBytes)
	hmacHex := "sha256=" + hex.EncodeToString(mac.Sum(nil))

	if err := VerifyCircleWebhookHMAC(snsEnvelopeBytes, hmacHex, secret); err != nil {
		t.Fatalf("VerifyCircleWebhookHMAC valid failed: %v", err)
	}
	if err := VerifyCircleWebhookHMAC(snsEnvelopeBytes, "sha256=deadbeef", secret); !errors.Is(err, ErrInvalidWebhook) {
		t.Fatalf("expected ErrInvalidWebhook for bad HMAC, got %v", err)
	}

	// Parse SNS-wrapped transfer notification
	ev, err := ParseCircleWebhook(snsEnvelopeBytes, DefaultDevnetUSDC())
	if err != nil {
		t.Fatalf("ParseCircleWebhook (SNS transfer): %v", err)
	}
	if ev.NotificationID != "msg-123" || ev.Direction != DirectionOnRamp || ev.Transfer.ID != "xfer-99" {
		t.Fatalf("unexpected webhook event: %+v", ev)
	}
	if ev.Transfer.Status != StatusCompleted || ev.Transfer.AmountBaseUnits != 42_500_000 || ev.Transfer.TransactionHash != "5xSig99" {
		t.Fatalf("unexpected webhook transfer: %+v", ev.Transfer)
	}

	// Parse direct payout notification
	payoutBody := []byte(`{"clientId":"client-1","notificationType":"payouts","version":2,"payout":{"id":"payout-77","status":"failed","amount":{"amount":"10.00","currency":"USD"},"destination":{"type":"wire","id":"bank-1"},"errorCode":"bank_account_closed"}}`)
	payoutEv, err := ParseCircleWebhook(payoutBody, DefaultDevnetUSDC())
	if err != nil {
		t.Fatalf("ParseCircleWebhook (payout): %v", err)
	}
	if payoutEv.Direction != DirectionOffRamp || payoutEv.Transfer.Status != StatusFailed || payoutEv.Transfer.ErrorCode != "bank_account_closed" {
		t.Fatalf("unexpected payout webhook event: %+v", payoutEv)
	}

	// Invalid payloads rejected
	invalidBodies := []string{
		"",
		"{bad",
		`{"Type":"SubscriptionConfirmation","Message":"hi"}`,
		`{"notificationType":"unknown","transfer":{"id":"1"}}`,
		`{"notificationType":"transfers","transfer":{"id":"","status":"complete","amount":{"amount":"1.00","currency":"USD"}}}`,
		`{"notificationType":"transfers","transfer":{"id":"1","status":"complete","amount":{"amount":"-1.00","currency":"USD"}}}`,
	}
	for _, raw := range invalidBodies {
		if _, err := ParseCircleWebhook([]byte(raw), DefaultDevnetUSDC()); !errors.Is(err, ErrInvalidWebhook) {
			t.Errorf("ParseCircleWebhook(%q) expected ErrInvalidWebhook, got %v", raw, err)
		}
	}
}
