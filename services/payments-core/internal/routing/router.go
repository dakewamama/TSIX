package routing

import (
	"context"
	"errors"
	"fmt"
	"sort"
	"time"
)

// RejectedQuote explains why a candidate quote or provider was excluded.
type RejectedQuote struct {
	QuoteID  string
	Provider string
	Reason   string
}

// RouteSelection holds the winning quote, full deterministic ranking, and rejections.
type RouteSelection struct {
	Selected Quote
	Ranked   []Quote
	Rejected []RejectedQuote
}

// Router evaluates providers and selects a deterministic route under ADR 0052.
type Router struct {
	providers []RouteProvider
	byName    map[string]RouteProvider
	breakers  *BreakerRegistry
	now       func() time.Time
}

// NewRouter constructs a Router with the given providers, breaker registry, and clock.
func NewRouter(providers []RouteProvider, breakers *BreakerRegistry, nowFn func() time.Time) *Router {
	if breakers == nil {
		breakers = NewBreakerRegistry(BreakerConfig{}, nowFn)
	}
	if nowFn == nil {
		nowFn = time.Now
	}
	byName := make(map[string]RouteProvider, len(providers))
	copied := make([]RouteProvider, 0, len(providers))
	for _, p := range providers {
		if p == nil {
			continue
		}
		copied = append(copied, p)
		byName[p.Name()] = p
	}
	return &Router{
		providers: copied,
		byName:    byName,
		breakers:  breakers,
		now:       nowFn,
	}
}

// CheckFailoverAllowed enforces the fail-closed failover invariant:
//   - Any confirmed or finalized attempt returns ErrAlreadySettled.
//   - Any unresolved, provisional, submitted, quoted, or unknown attempt returns ErrFailoverBlocked.
//   - Only verified terminal failed attempts permit failover, and those providers are excluded.
func CheckFailoverAllowed(intentID string, priorAttempts []RouteAttempt) (map[string]struct{}, error) {
	failedProviders := make(map[string]struct{})
	for _, attempt := range priorAttempts {
		if attempt.IntentID != intentID {
			continue
		}
		if attempt.Status.IsSettled() {
			return nil, fmt.Errorf("%w: attempt %s is %s", ErrAlreadySettled, attempt.AttemptID, attempt.Status)
		}
		if !attempt.Status.AllowsFailover() {
			return nil, fmt.Errorf("%w: attempt %s is %s", ErrFailoverBlocked, attempt.AttemptID, attempt.Status)
		}
		failedProviders[attempt.Provider] = struct{}{}
	}
	return failedProviders, nil
}

// Route queries eligible healthy providers for intent and selects the best quote.
func (r *Router) Route(ctx context.Context, intent PaymentIntent, priorAttempts []RouteAttempt) (RouteSelection, error) {
	now := r.now()
	if err := validateIntent(intent, now); err != nil {
		return RouteSelection{}, err
	}
	failedProviders, err := CheckFailoverAllowed(intent.IntentID, priorAttempts)
	if err != nil {
		return RouteSelection{}, err
	}

	payerAsset := intent.EffectivePayerAsset()
	var quotes []Quote
	var preRejected []RejectedQuote

	for _, provider := range r.providers {
		name := provider.Name()
		if !provider.Supports(payerAsset, intent.SettlementAsset) {
			continue
		}
		if _, failed := failedProviders[name]; failed {
			preRejected = append(preRejected, RejectedQuote{
				Provider: name,
				Reason:   "provider_already_failed",
			})
			continue
		}
		if r.breakers.State(name) == CircuitOpen {
			preRejected = append(preRejected, RejectedQuote{
				Provider: name,
				Reason:   "circuit_open",
			})
			continue
		}

		quote, qErr := provider.Quote(ctx, intent, now)
		if qErr != nil {
			if errors.Is(qErr, ErrInsufficientOutput) {
				preRejected = append(preRejected, RejectedQuote{
					Provider: name,
					Reason:   "insufficient_receive_amount",
				})
				continue
			}
			if errors.Is(qErr, ErrUnsupportedRoute) {
				continue
			}
			r.breakers.RecordFailure(name)
			preRejected = append(preRejected, RejectedQuote{
				Provider: name,
				Reason:   "quote_error",
			})
			continue
		}

		r.breakers.RecordSuccess(name)
		quotes = append(quotes, quote)
	}

	sel, selErr := r.SelectFromQuotes(intent, quotes, priorAttempts)
	if len(preRejected) > 0 {
		sel.Rejected = append(preRejected, sel.Rejected...)
	}
	return sel, selErr
}

// SelectFromQuotes filters and deterministically ranks pre-fetched candidate quotes.
func (r *Router) SelectFromQuotes(intent PaymentIntent, quotes []Quote, priorAttempts []RouteAttempt) (RouteSelection, error) {
	now := r.now()
	if err := validateIntent(intent, now); err != nil {
		return RouteSelection{}, err
	}
	failedProviders, err := CheckFailoverAllowed(intent.IntentID, priorAttempts)
	if err != nil {
		return RouteSelection{}, err
	}

	payerAsset := intent.EffectivePayerAsset()
	type rankedCandidate struct {
		quote      Quote
		totalCost  uint64
		healthRank int
	}

	var eligible []rankedCandidate
	var rejected []RejectedQuote

	for _, q := range quotes {
		if q.IntentID != intent.IntentID || q.IntentRevision != intent.Revision {
			rejected = append(rejected, RejectedQuote{QuoteID: q.QuoteID, Provider: q.Provider, Reason: "intent_mismatch"})
			continue
		}
		if err := q.OutputAsset.Validate(); err != nil || q.OutputAsset.Mint != intent.SettlementAsset.Mint {
			rejected = append(rejected, RejectedQuote{QuoteID: q.QuoteID, Provider: q.Provider, Reason: "asset_mismatch"})
			continue
		}
		if q.OutputAsset.Network != intent.SettlementAsset.Network {
			rejected = append(rejected, RejectedQuote{QuoteID: q.QuoteID, Provider: q.Provider, Reason: "network_mismatch"})
			continue
		}
		if err := q.InputAsset.Validate(); err != nil || !q.InputAsset.Equal(payerAsset) {
			rejected = append(rejected, RejectedQuote{QuoteID: q.QuoteID, Provider: q.Provider, Reason: "input_asset_mismatch"})
			continue
		}
		if !q.ValidUntil.After(now) {
			rejected = append(rejected, RejectedQuote{QuoteID: q.QuoteID, Provider: q.Provider, Reason: "quote_expired"})
			continue
		}
		if q.ReceiveAmount < intent.Amount {
			rejected = append(rejected, RejectedQuote{QuoteID: q.QuoteID, Provider: q.Provider, Reason: "insufficient_receive_amount"})
			continue
		}
		state := r.breakers.State(q.Provider)
		if state == CircuitOpen {
			rejected = append(rejected, RejectedQuote{QuoteID: q.QuoteID, Provider: q.Provider, Reason: "circuit_open"})
			continue
		}
		if _, failed := failedProviders[q.Provider]; failed {
			rejected = append(rejected, RejectedQuote{QuoteID: q.QuoteID, Provider: q.Provider, Reason: "provider_already_failed"})
			continue
		}

		healthRank := 0
		if state != CircuitClosed {
			healthRank = 1
		}
		eligible = append(eligible, rankedCandidate{
			quote:      q,
			totalCost:  q.TotalCost(),
			healthRank: healthRank,
		})
	}

	if len(eligible) == 0 {
		return RouteSelection{Rejected: rejected}, ErrQuoteUnavailable
	}

	sort.Slice(eligible, func(i, j int) bool {
		if eligible[i].totalCost != eligible[j].totalCost {
			return eligible[i].totalCost < eligible[j].totalCost
		}
		if eligible[i].healthRank != eligible[j].healthRank {
			return eligible[i].healthRank < eligible[j].healthRank
		}
		if eligible[i].quote.Provider != eligible[j].quote.Provider {
			return eligible[i].quote.Provider < eligible[j].quote.Provider
		}
		return eligible[i].quote.QuoteID < eligible[j].quote.QuoteID
	})

	ranked := make([]Quote, len(eligible))
	for i, c := range eligible {
		ranked[i] = c.quote
	}

	return RouteSelection{
		Selected: ranked[0],
		Ranked:   ranked,
		Rejected: rejected,
	}, nil
}

// BuildRoute builds the selected route after re-checking fail-closed invariants.
func (r *Router) BuildRoute(ctx context.Context, intent PaymentIntent, quote Quote, priorAttempts []RouteAttempt) (BuiltRoute, error) {
	now := r.now()
	if err := validateIntent(intent, now); err != nil {
		return BuiltRoute{}, err
	}
	if _, err := CheckFailoverAllowed(intent.IntentID, priorAttempts); err != nil {
		return BuiltRoute{}, err
	}
	if !quote.ValidUntil.After(now) {
		return BuiltRoute{}, ErrQuoteExpired
	}
	if quote.ReceiveAmount < intent.Amount {
		return BuiltRoute{}, ErrInsufficientOutput
	}
	if r.breakers.State(quote.Provider) == CircuitOpen {
		return BuiltRoute{}, ErrCircuitOpen
	}
	provider, ok := r.byName[quote.Provider]
	if !ok {
		return BuiltRoute{}, fmt.Errorf("%w: unknown provider %q", ErrUnsupportedRoute, quote.Provider)
	}

	built, err := provider.Build(ctx, intent, quote)
	if err != nil {
		if !errors.Is(err, ErrInsufficientOutput) && !errors.Is(err, ErrUnsupportedRoute) {
			r.breakers.RecordFailure(quote.Provider)
		}
		return BuiltRoute{}, err
	}
	if built.MinReceiveAmount < intent.Amount {
		return BuiltRoute{}, ErrInsufficientOutput
	}
	r.breakers.RecordSuccess(quote.Provider)
	return built, nil
}

func validateIntent(intent PaymentIntent, now time.Time) error {
	if err := intent.SettlementAsset.Validate(); err != nil {
		return err
	}
	if !intent.PayerAsset.IsZero() {
		if err := intent.PayerAsset.Validate(); err != nil {
			return err
		}
	}
	if intent.Amount == 0 {
		return ErrInvalidAmount
	}
	if intent.ExpiresAt.IsZero() || !intent.ExpiresAt.After(now) {
		return ErrIntentExpired
	}
	return nil
}
