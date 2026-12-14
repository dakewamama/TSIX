package routing

import (
	"sync"
	"time"
)

// CircuitState represents provider health in the circuit breaker.
type CircuitState string

const (
	CircuitClosed   CircuitState = "closed"
	CircuitHalfOpen CircuitState = "half_open"
	CircuitOpen     CircuitState = "open"
)

const (
	defaultFailureThreshold         = 3
	defaultCooldown                 = 30 * time.Second
	defaultHalfOpenSuccessThreshold = 1
)

// BreakerConfig configures circuit breaker thresholds and cooldown behavior.
type BreakerConfig struct {
	FailureThreshold         int
	Cooldown                 time.Duration
	HalfOpenSuccessThreshold int
}

func (c BreakerConfig) withDefaults() BreakerConfig {
	if c.FailureThreshold <= 0 {
		c.FailureThreshold = defaultFailureThreshold
	}
	if c.Cooldown <= 0 {
		c.Cooldown = defaultCooldown
	}
	if c.HalfOpenSuccessThreshold <= 0 {
		c.HalfOpenSuccessThreshold = defaultHalfOpenSuccessThreshold
	}
	return c
}

// CircuitBreaker tracks consecutive failures for a single provider and
// transitions through closed -> open -> half_open -> closed.
type CircuitBreaker struct {
	mu                  sync.Mutex
	cfg                 BreakerConfig
	now                 func() time.Time
	state               CircuitState
	consecutiveFailures int
	halfOpenSuccesses   int
	openedAt            time.Time
}

// NewCircuitBreaker constructs a circuit breaker starting in the closed state.
func NewCircuitBreaker(cfg BreakerConfig, nowFn func() time.Time) *CircuitBreaker {
	if nowFn == nil {
		nowFn = time.Now
	}
	return &CircuitBreaker{
		cfg:   cfg.withDefaults(),
		now:   nowFn,
		state: CircuitClosed,
	}
}

// State returns the current breaker state, transitioning open -> half_open
// automatically once the cooldown window has elapsed.
func (b *CircuitBreaker) State() CircuitState {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.stateLocked()
}

func (b *CircuitBreaker) stateLocked() CircuitState {
	if b.state == CircuitOpen && !b.openedAt.IsZero() && b.now().Sub(b.openedAt) >= b.cfg.Cooldown {
		b.state = CircuitHalfOpen
		b.halfOpenSuccesses = 0
	}
	return b.state
}

// Allow reports whether requests may be sent to the provider.
func (b *CircuitBreaker) Allow() bool {
	return b.State() != CircuitOpen
}

// RecordSuccess records a successful provider probe or execution.
func (b *CircuitBreaker) RecordSuccess() {
	b.mu.Lock()
	defer b.mu.Unlock()

	switch b.stateLocked() {
	case CircuitClosed:
		b.consecutiveFailures = 0
	case CircuitHalfOpen:
		b.halfOpenSuccesses++
		if b.halfOpenSuccesses >= b.cfg.HalfOpenSuccessThreshold {
			b.state = CircuitClosed
			b.consecutiveFailures = 0
			b.halfOpenSuccesses = 0
			b.openedAt = time.Time{}
		}
	}
}

// RecordFailure records a provider failure and opens the breaker if the
// threshold is reached (or immediately re-opens from half_open).
func (b *CircuitBreaker) RecordFailure() {
	b.mu.Lock()
	defer b.mu.Unlock()

	switch b.stateLocked() {
	case CircuitHalfOpen:
		b.state = CircuitOpen
		b.openedAt = b.now()
		b.halfOpenSuccesses = 0
	case CircuitOpen:
		b.openedAt = b.now()
	case CircuitClosed:
		b.consecutiveFailures++
		if b.consecutiveFailures >= b.cfg.FailureThreshold {
			b.state = CircuitOpen
			b.openedAt = b.now()
			b.halfOpenSuccesses = 0
		}
	}
}

// BreakerRegistry manages per-provider circuit breakers.
type BreakerRegistry struct {
	mu       sync.Mutex
	cfg      BreakerConfig
	now      func() time.Time
	breakers map[string]*CircuitBreaker
}

// NewBreakerRegistry creates an empty registry sharing config and clock.
func NewBreakerRegistry(cfg BreakerConfig, nowFn func() time.Time) *BreakerRegistry {
	if nowFn == nil {
		nowFn = time.Now
	}
	return &BreakerRegistry{
		cfg:      cfg.withDefaults(),
		now:      nowFn,
		breakers: make(map[string]*CircuitBreaker),
	}
}

// Get returns the circuit breaker for provider, creating one lazily if absent.
func (r *BreakerRegistry) Get(provider string) *CircuitBreaker {
	r.mu.Lock()
	defer r.mu.Unlock()

	b, ok := r.breakers[provider]
	if !ok {
		b = NewCircuitBreaker(r.cfg, r.now)
		r.breakers[provider] = b
	}
	return b
}

// State returns the current state for provider (closed if never seen).
func (r *BreakerRegistry) State(provider string) CircuitState {
	if r == nil {
		return CircuitClosed
	}
	return r.Get(provider).State()
}

// RecordSuccess records a success for provider.
func (r *BreakerRegistry) RecordSuccess(provider string) {
	if r == nil {
		return
	}
	r.Get(provider).RecordSuccess()
}

// RecordFailure records a failure for provider.
func (r *BreakerRegistry) RecordFailure(provider string) {
	if r == nil {
		return
	}
	r.Get(provider).RecordFailure()
}
