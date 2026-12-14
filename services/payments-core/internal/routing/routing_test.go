package routing

import (
	"context"
	"encoding/json"
	"errors"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"
)

const (
	testDevnetNetwork  = "solana:devnet"
	testMainnetNetwork = "solana:mainnet-beta"
	testUSDCMint       = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU"
	testUSDGMint       = "2u1tszSeqZ3qBWF3uNGPFc8TzMk2tdiwknnRMWGWjGWH"
	testDestination    = "5GjsznPLACW5vndJ6cVehm2SDbTZ8b4kYVBas3u9SKTG"
)

type fakeClock struct {
	now time.Time
}

func (c *fakeClock) Now() time.Time {
	return c.now
}

func (c *fakeClock) Advance(d time.Duration) {
	c.now = c.now.Add(d)
}

func baseTime() time.Time {
	return time.Date(2026, 12, 14, 10, 0, 0, 0, time.UTC)
}

func makeSameMintIntent(now time.Time) PaymentIntent {
	asset := Asset{Mint: testUSDCMint, Network: testDevnetNetwork}
	return PaymentIntent{
		IntentID:        "01950000-0000-7000-8000-000000000001",
		Revision:        1,
		PayerAsset:      asset,
		SettlementAsset: asset,
		Amount:          10_000_000,
		Destination:     testDestination,
		ExpiresAt:       now.Add(15 * time.Minute),
	}
}

func makeCrossMintIntent(now time.Time) PaymentIntent {
	return PaymentIntent{
		IntentID:        "01950000-0000-7000-8000-000000000002",
		Revision:        1,
		PayerAsset:      Asset{Mint: testUSDGMint, Network: testDevnetNetwork},
		SettlementAsset: Asset{Mint: testUSDCMint, Network: testDevnetNetwork},
		Amount:          25_000_000,
		Destination:     testDestination,
		ExpiresAt:       now.Add(15 * time.Minute),
	}
}

type countingProvider struct {
	RouteProvider
	quoteCalls int
}

func (c *countingProvider) Quote(ctx context.Context, intent PaymentIntent, now time.Time) (Quote, error) {
	c.quoteCalls++
	return c.RouteProvider.Quote(ctx, intent, now)
}

func TestCrossMintJupiterV2SettlesAtOrAboveRequiredAmount(t *testing.T) {
	clock := &fakeClock{now: baseTime()}
	intent := makeCrossMintIntent(clock.Now())

	direct := NewDirectSolanaProvider(DirectSolanaConfig{
		FlatFee: 5_000,
	})
	jupiter := NewJupiterV2Provider(JupiterV2Config{
		SupportedNetworks: []string{testDevnetNetwork},
		SlippageBps:       25,
		Client: &MockJupiterSwapClient{
			RateNum:    1005,
			RateDen:    1000,
			FeeAmount:  12_000,
			OutSurplus: 500,
		},
	})

	router := NewRouter([]RouteProvider{direct, jupiter}, NewBreakerRegistry(BreakerConfig{}, clock.Now), clock.Now)

	sel, err := router.Route(context.Background(), intent, nil)
	if err != nil {
		t.Fatalf("Route() unexpected error: %v", err)
	}
	if sel.Selected.Provider != ProviderJupiterV2 {
		t.Fatalf("expected provider %q, got %q", ProviderJupiterV2, sel.Selected.Provider)
	}
	if sel.Selected.Rail != RailJupiterSwapV2 {
		t.Fatalf("expected rail %q, got %q", RailJupiterSwapV2, sel.Selected.Rail)
	}
	if sel.Selected.ReceiveAmount < intent.Amount {
		t.Fatalf("expected receive amount >= %d, got %d", intent.Amount, sel.Selected.ReceiveAmount)
	}
	if sel.Selected.ReceiveAmount != intent.Amount+500 {
		t.Fatalf("expected receive amount %d, got %d", intent.Amount+500, sel.Selected.ReceiveAmount)
	}
	if !sel.Selected.InputAsset.Equal(intent.PayerAsset) || !sel.Selected.OutputAsset.Equal(intent.SettlementAsset) {
		t.Fatalf("unexpected quote assets: in=%+v out=%+v", sel.Selected.InputAsset, sel.Selected.OutputAsset)
	}

	built, err := router.BuildRoute(context.Background(), intent, sel.Selected, nil)
	if err != nil {
		t.Fatalf("BuildRoute() unexpected error: %v", err)
	}
	if built.MinReceiveAmount < intent.Amount {
		t.Fatalf("expected built min receive >= %d, got %d", intent.Amount, built.MinReceiveAmount)
	}
	if built.SerializedTx == "" {
		t.Fatalf("expected non-empty serialized tx")
	}
}

func TestCrossMintJupiterV2RejectsUnderQuotedSwap(t *testing.T) {
	clock := &fakeClock{now: baseTime()}
	intent := makeCrossMintIntent(clock.Now())

	shortOut := intent.Amount - 1
	jupiter := NewJupiterV2Provider(JupiterV2Config{
		Client: &MockJupiterSwapClient{
			ForceOutAmount: &shortOut,
			FeeAmount:      1_000,
		},
	})

	if _, err := jupiter.Quote(context.Background(), intent, clock.Now()); !errors.Is(err, ErrInsufficientOutput) {
		t.Fatalf("expected ErrInsufficientOutput from JupiterV2Provider.Quote, got %v", err)
	}

	router := NewRouter([]RouteProvider{jupiter}, NewBreakerRegistry(BreakerConfig{}, clock.Now), clock.Now)
	sel, err := router.Route(context.Background(), intent, nil)
	if !errors.Is(err, ErrQuoteUnavailable) {
		t.Fatalf("expected ErrQuoteUnavailable from Router.Route, got %v", err)
	}
	if len(sel.Rejected) != 1 || sel.Rejected[0].Reason != "insufficient_receive_amount" {
		t.Fatalf("expected insufficient_receive_amount rejection, got %+v", sel.Rejected)
	}
}

func TestCrossMintJupiterV2RejectsUnderBuiltMinOut(t *testing.T) {
	clock := &fakeClock{now: baseTime()}
	intent := makeCrossMintIntent(clock.Now())

	shortMinOut := intent.Amount - 10
	jupiter := NewJupiterV2Provider(JupiterV2Config{
		Client: &MockJupiterSwapClient{
			ForceMinOut: &shortMinOut,
		},
	})

	router := NewRouter([]RouteProvider{jupiter}, NewBreakerRegistry(BreakerConfig{}, clock.Now), clock.Now)
	sel, err := router.Route(context.Background(), intent, nil)
	if err != nil {
		t.Fatalf("Route() unexpected error: %v", err)
	}
	if _, err := router.BuildRoute(context.Background(), intent, sel.Selected, nil); !errors.Is(err, ErrInsufficientOutput) {
		t.Fatalf("expected ErrInsufficientOutput on BuildRoute, got %v", err)
	}
}

func TestHTTPJupiterSwapClientIntegerParsing(t *testing.T) {
	srv := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		switch r.URL.Path {
		case "/quote":
			_ = json.NewEncoder(w).Encode(map[string]any{
				"quoteId":     "jup_http_01",
				"inputMint":   testUSDGMint,
				"outputMint":  testUSDCMint,
				"inAmount":    "25050000",
				"outAmount":   "25000000",
				"feeAmount":   "8000",
				"slippageBps": 20,
				"validUntil":  "2026-12-14T10:00:30Z",
			})
		case "/build":
			_ = json.NewEncoder(w).Encode(map[string]any{
				"swapTransaction": "dGVzdC10eA==",
				"minOutAmount":    "25000000",
			})
		default:
			http.NotFound(w, r)
		}
	}))
	defer srv.Close()

	clock := &fakeClock{now: baseTime()}
	intent := makeCrossMintIntent(clock.Now())
	provider := NewJupiterV2Provider(JupiterV2Config{
		Client: &HTTPJupiterSwapClient{
			BaseURL:    srv.URL,
			HTTPClient: srv.Client(),
		},
	})

	q, err := provider.Quote(context.Background(), intent, clock.Now())
	if err != nil {
		t.Fatalf("Quote() unexpected error: %v", err)
	}
	if q.SendAmount != 25_050_000 || q.ReceiveAmount != 25_000_000 || q.FeeAmount != 8_000 {
		t.Fatalf("unexpected quote amounts: %+v", q)
	}

	built, err := provider.Build(context.Background(), intent, q)
	if err != nil {
		t.Fatalf("Build() unexpected error: %v", err)
	}
	if built.MinReceiveAmount != 25_000_000 || built.SerializedTx != "dGVzdC10eA==" {
		t.Fatalf("unexpected built route: %+v", built)
	}
}

func TestDeterministicRankingByCostHealthAndName(t *testing.T) {
	clock := &fakeClock{now: baseTime()}
	intent := makeSameMintIntent(clock.Now())
	asset := intent.SettlementAsset

	breakers := NewBreakerRegistry(BreakerConfig{
		FailureThreshold: 1,
		Cooldown:         10 * time.Second,
	}, clock.Now)

	// Put beta_provider into half_open and open_provider into open.
	breakers.RecordFailure("beta_provider")
	clock.Advance(10 * time.Second)
	if breakers.State("beta_provider") != CircuitHalfOpen {
		t.Fatalf("expected beta_provider half_open, got %s", breakers.State("beta_provider"))
	}
	breakers.RecordFailure("open_provider")
	if breakers.State("open_provider") != CircuitOpen {
		t.Fatalf("expected open_provider open, got %s", breakers.State("open_provider"))
	}

	router := NewRouter(nil, breakers, clock.Now)
	validUntil := clock.Now().Add(30 * time.Second)

	quotes := []Quote{
		{
			QuoteID:        "qt_expensive",
			IntentID:       intent.IntentID,
			IntentRevision: intent.Revision,
			Provider:       "circle_mint",
			InputAsset:     asset,
			OutputAsset:    asset,
			SendAmount:     intent.Amount,
			ReceiveAmount:  intent.Amount,
			FeeAmount:      20_000,
			SlippageBuffer: 0,
			ValidUntil:     validUntil,
		},
		{
			QuoteID:        "qt_half_open",
			IntentID:       intent.IntentID,
			IntentRevision: intent.Revision,
			Provider:       "beta_provider",
			InputAsset:     asset,
			OutputAsset:    asset,
			SendAmount:     intent.Amount,
			ReceiveAmount:  intent.Amount,
			FeeAmount:      5_000,
			SlippageBuffer: 0,
			ValidUntil:     validUntil,
		},
		{
			QuoteID:        "qt_open",
			IntentID:       intent.IntentID,
			IntentRevision: intent.Revision,
			Provider:       "open_provider",
			InputAsset:     asset,
			OutputAsset:    asset,
			SendAmount:     intent.Amount,
			ReceiveAmount:  intent.Amount,
			FeeAmount:      1_000,
			SlippageBuffer: 0,
			ValidUntil:     validUntil,
		},
		{
			QuoteID:        "qt_zeta",
			IntentID:       intent.IntentID,
			IntentRevision: intent.Revision,
			Provider:       "zeta_direct",
			InputAsset:     asset,
			OutputAsset:    asset,
			SendAmount:     intent.Amount,
			ReceiveAmount:  intent.Amount,
			FeeAmount:      3_000,
			SlippageBuffer: 2_000, // total cost 5_000
			ValidUntil:     validUntil,
		},
		{
			QuoteID:        "qt_alpha",
			IntentID:       intent.IntentID,
			IntentRevision: intent.Revision,
			Provider:       "alpha_direct",
			InputAsset:     asset,
			OutputAsset:    asset,
			SendAmount:     intent.Amount,
			ReceiveAmount:  intent.Amount,
			FeeAmount:      5_000,
			SlippageBuffer: 0, // total cost 5_000
			ValidUntil:     validUntil,
		},
	}

	first, err := router.SelectFromQuotes(intent, quotes, nil)
	if err != nil {
		t.Fatalf("SelectFromQuotes() unexpected error: %v", err)
	}

	reversed := make([]Quote, len(quotes))
	for i := range quotes {
		reversed[i] = quotes[len(quotes)-1-i]
	}
	second, err := router.SelectFromQuotes(intent, reversed, nil)
	if err != nil {
		t.Fatalf("SelectFromQuotes(reversed) unexpected error: %v", err)
	}

	wantOrder := []string{"qt_alpha", "qt_zeta", "qt_half_open", "qt_expensive"}
	if len(first.Ranked) != len(wantOrder) {
		t.Fatalf("expected %d ranked quotes, got %d", len(wantOrder), len(first.Ranked))
	}
	for i, want := range wantOrder {
		if first.Ranked[i].QuoteID != want {
			t.Fatalf("rank[%d] = %q, want %q", i, first.Ranked[i].QuoteID, want)
		}
		if second.Ranked[i].QuoteID != want {
			t.Fatalf("reversed rank[%d] = %q, want %q", i, second.Ranked[i].QuoteID, want)
		}
	}
	if first.Selected.QuoteID != "qt_alpha" {
		t.Fatalf("selected = %q, want qt_alpha", first.Selected.QuoteID)
	}
	if len(first.Rejected) != 1 || first.Rejected[0].Reason != "circuit_open" {
		t.Fatalf("expected circuit_open rejection for open_provider, got %+v", first.Rejected)
	}
}

func TestCircuitBreakerOpensExcludesAndRecoversViaHalfOpen(t *testing.T) {
	clock := &fakeClock{now: baseTime()}
	intent := makeCrossMintIntent(clock.Now())

	mockPrimary := &MockJupiterSwapClient{
		FeeAmount: 1_000,
		QuoteErr:  errors.New("upstream 503"),
	}
	primary := NewJupiterV2Provider(JupiterV2Config{
		Name:   "jupiter_primary",
		Client: mockPrimary,
	})
	backup := NewJupiterV2Provider(JupiterV2Config{
		Name: "jupiter_backup",
		Client: &MockJupiterSwapClient{
			FeeAmount: 9_000,
		},
	})

	breakers := NewBreakerRegistry(BreakerConfig{
		FailureThreshold:         2,
		Cooldown:                 30 * time.Second,
		HalfOpenSuccessThreshold: 1,
	}, clock.Now)

	countedPrimary := &countingProvider{RouteProvider: primary}
	router := NewRouter([]RouteProvider{countedPrimary, backup}, breakers, clock.Now)

	// Two consecutive failures open jupiter_primary while backup serves the route.
	for i := 0; i < 2; i++ {
		sel, err := router.Route(context.Background(), intent, nil)
		if err != nil {
			t.Fatalf("attempt %d: unexpected error: %v", i+1, err)
		}
		if sel.Selected.Provider != "jupiter_backup" {
			t.Fatalf("attempt %d: expected jupiter_backup, got %s", i+1, sel.Selected.Provider)
		}
	}
	if breakers.State("jupiter_primary") != CircuitOpen {
		t.Fatalf("expected jupiter_primary open, got %s", breakers.State("jupiter_primary"))
	}

	// While open, primary must not be called at all.
	callsBefore := countedPrimary.quoteCalls
	sel, err := router.Route(context.Background(), intent, nil)
	if err != nil {
		t.Fatalf("Route() while open unexpected error: %v", err)
	}
	if countedPrimary.quoteCalls != callsBefore {
		t.Fatalf("expected open provider not to be queried; calls went %d -> %d", callsBefore, countedPrimary.quoteCalls)
	}
	if sel.Selected.Provider != "jupiter_backup" {
		t.Fatalf("expected jupiter_backup while primary open, got %s", sel.Selected.Provider)
	}

	// Advance past cooldown -> half_open; probe fails -> re-opens immediately.
	clock.Advance(30 * time.Second)
	if breakers.State("jupiter_primary") != CircuitHalfOpen {
		t.Fatalf("expected half_open after cooldown, got %s", breakers.State("jupiter_primary"))
	}
	if _, err := router.Route(context.Background(), intent, nil); err != nil {
		t.Fatalf("Route() during failed probe unexpected error: %v", err)
	}
	if breakers.State("jupiter_primary") != CircuitOpen {
		t.Fatalf("expected re-open after failed half_open probe, got %s", breakers.State("jupiter_primary"))
	}

	// Advance past cooldown again -> half_open; primary recovers -> closes and wins on lower fee.
	mockPrimary.QuoteErr = nil
	clock.Advance(30 * time.Second)
	if breakers.State("jupiter_primary") != CircuitHalfOpen {
		t.Fatalf("expected half_open after second cooldown, got %s", breakers.State("jupiter_primary"))
	}

	sel, err = router.Route(context.Background(), intent, nil)
	if err != nil {
		t.Fatalf("Route() during recovery probe unexpected error: %v", err)
	}
	if sel.Selected.Provider != "jupiter_primary" {
		t.Fatalf("expected jupiter_primary to win on recovery, got %s", sel.Selected.Provider)
	}
	if breakers.State("jupiter_primary") != CircuitClosed {
		t.Fatalf("expected jupiter_primary closed after successful probe, got %s", breakers.State("jupiter_primary"))
	}
}

func TestAmbiguousAndSettledAttemptsStrictlyBlockFailover(t *testing.T) {
	clock := &fakeClock{now: baseTime()}
	intent := makeSameMintIntent(clock.Now())

	directA := &countingProvider{
		RouteProvider: NewDirectSolanaProvider(DirectSolanaConfig{Name: "solana_direct_a", FlatFee: 1_000}),
	}
	directB := &countingProvider{
		RouteProvider: NewDirectSolanaProvider(DirectSolanaConfig{Name: "solana_direct_b", FlatFee: 2_000}),
	}
	router := NewRouter([]RouteProvider{directA, directB}, NewBreakerRegistry(BreakerConfig{}, clock.Now), clock.Now)

	blockingStatuses := []AttemptStatus{
		AttemptUnresolved,
		AttemptProvisional,
		AttemptSubmitted,
		AttemptQuoted,
	}
	for _, status := range blockingStatuses {
		attempts := []RouteAttempt{
			{
				AttemptID: "att_" + string(status),
				IntentID:  intent.IntentID,
				Provider:  "solana_direct_a",
				Status:    status,
			},
		}
		if _, err := router.Route(context.Background(), intent, attempts); !errors.Is(err, ErrFailoverBlocked) {
			t.Fatalf("status %q: expected ErrFailoverBlocked, got %v", status, err)
		}
	}

	settledStatuses := []AttemptStatus{
		AttemptConfirmed,
		AttemptFinalized,
	}
	for _, status := range settledStatuses {
		attempts := []RouteAttempt{
			{
				AttemptID: "att_" + string(status),
				IntentID:  intent.IntentID,
				Provider:  "solana_direct_a",
				Status:    status,
			},
		}
		if _, err := router.Route(context.Background(), intent, attempts); !errors.Is(err, ErrAlreadySettled) {
			t.Fatalf("status %q: expected ErrAlreadySettled, got %v", status, err)
		}
	}

	if directA.quoteCalls != 0 || directB.quoteCalls != 0 {
		t.Fatalf("expected zero provider calls when failover is blocked, got directA=%d directB=%d", directA.quoteCalls, directB.quoteCalls)
	}
}

func TestTerminalFailedAttemptPermitsFailoverToNextHealthyProvider(t *testing.T) {
	clock := &fakeClock{now: baseTime()}
	intent := makeSameMintIntent(clock.Now())

	directA := NewDirectSolanaProvider(DirectSolanaConfig{Name: "solana_direct_a", FlatFee: 1_000})
	directB := NewDirectSolanaProvider(DirectSolanaConfig{Name: "solana_direct_b", FlatFee: 5_000})
	router := NewRouter([]RouteProvider{directA, directB}, NewBreakerRegistry(BreakerConfig{}, clock.Now), clock.Now)

	attempts := []RouteAttempt{
		{
			AttemptID:     "att_failed_1",
			IntentID:      intent.IntentID,
			Provider:      "solana_direct_a",
			Status:        AttemptFailed,
			FailureReason: "simulation_failed",
		},
	}

	sel, err := router.Route(context.Background(), intent, attempts)
	if err != nil {
		t.Fatalf("Route() unexpected error after terminal failed attempt: %v", err)
	}
	if sel.Selected.Provider != "solana_direct_b" {
		t.Fatalf("expected failover to solana_direct_b, got %s", sel.Selected.Provider)
	}
	if sel.Selected.ReceiveAmount != intent.Amount {
		t.Fatalf("expected preserved intent amount %d, got %d", intent.Amount, sel.Selected.ReceiveAmount)
	}
	if !sel.Selected.OutputAsset.Equal(intent.SettlementAsset) {
		t.Fatalf("expected preserved settlement asset %+v, got %+v", intent.SettlementAsset, sel.Selected.OutputAsset)
	}
	if len(sel.Rejected) != 1 || sel.Rejected[0].Reason != "provider_already_failed" {
		t.Fatalf("expected provider_already_failed rejection for solana_direct_a, got %+v", sel.Rejected)
	}
}

func TestSymbolOnlyAssetsAndInvalidQuotesRejected(t *testing.T) {
	clock := &fakeClock{now: baseTime()}
	router := NewRouter(nil, NewBreakerRegistry(BreakerConfig{}, clock.Now), clock.Now)

	symbolIntent := makeSameMintIntent(clock.Now())
	symbolIntent.SettlementAsset = Asset{Mint: "USDC", Network: testDevnetNetwork}
	symbolIntent.PayerAsset = Asset{}
	if _, err := router.Route(context.Background(), symbolIntent, nil); !errors.Is(err, ErrInvalidAsset) {
		t.Fatalf("expected ErrInvalidAsset for symbol-only settlement asset, got %v", err)
	}

	symbolPayer := makeCrossMintIntent(clock.Now())
	symbolPayer.PayerAsset = Asset{Mint: "SOL", Network: testDevnetNetwork}
	if _, err := router.Route(context.Background(), symbolPayer, nil); !errors.Is(err, ErrInvalidAsset) {
		t.Fatalf("expected ErrInvalidAsset for symbol-only payer asset, got %v", err)
	}

	noNetwork := makeSameMintIntent(clock.Now())
	noNetwork.SettlementAsset.Network = ""
	if _, err := router.Route(context.Background(), noNetwork, nil); !errors.Is(err, ErrInvalidAsset) {
		t.Fatalf("expected ErrInvalidAsset for empty network, got %v", err)
	}

	// Valid intent with invalid/expired/short/mismatched quotes returns ErrQuoteUnavailable.
	intent := makeSameMintIntent(clock.Now())
	quotes := []Quote{
		{
			QuoteID:        "qt_symbol",
			IntentID:       intent.IntentID,
			IntentRevision: intent.Revision,
			Provider:       "p1",
			InputAsset:     intent.SettlementAsset,
			OutputAsset:    Asset{Mint: "USDC", Network: testDevnetNetwork},
			ReceiveAmount:  intent.Amount,
			ValidUntil:     clock.Now().Add(30 * time.Second),
		},
		{
			QuoteID:        "qt_wrong_net",
			IntentID:       intent.IntentID,
			IntentRevision: intent.Revision,
			Provider:       "p2",
			InputAsset:     intent.SettlementAsset,
			OutputAsset:    Asset{Mint: testUSDCMint, Network: testMainnetNetwork},
			ReceiveAmount:  intent.Amount,
			ValidUntil:     clock.Now().Add(30 * time.Second),
		},
		{
			QuoteID:        "qt_expired",
			IntentID:       intent.IntentID,
			IntentRevision: intent.Revision,
			Provider:       "p3",
			InputAsset:     intent.SettlementAsset,
			OutputAsset:    intent.SettlementAsset,
			ReceiveAmount:  intent.Amount,
			ValidUntil:     clock.Now(),
		},
		{
			QuoteID:        "qt_short",
			IntentID:       intent.IntentID,
			IntentRevision: intent.Revision,
			Provider:       "p4",
			InputAsset:     intent.SettlementAsset,
			OutputAsset:    intent.SettlementAsset,
			ReceiveAmount:  intent.Amount - 1,
			ValidUntil:     clock.Now().Add(30 * time.Second),
		},
	}

	sel, err := router.SelectFromQuotes(intent, quotes, nil)
	if !errors.Is(err, ErrQuoteUnavailable) {
		t.Fatalf("expected ErrQuoteUnavailable, got %v", err)
	}
	if len(sel.Rejected) != 4 {
		t.Fatalf("expected 4 rejected quotes, got %d (%+v)", len(sel.Rejected), sel.Rejected)
	}
}
