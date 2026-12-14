package routing

import (
	"context"
	"errors"
	"fmt"
	"math"
	"math/bits"
	"strings"
	"time"
)

var (
	ErrInvalidAsset       = errors.New("asset must use canonical base58 mint address and network")
	ErrInvalidAmount      = errors.New("amount must be a positive integer base unit")
	ErrIntentExpired      = errors.New("payment intent has expired")
	ErrFailoverBlocked    = errors.New("failover blocked by non-terminal or ambiguous prior attempt")
	ErrAlreadySettled     = errors.New("payment intent is already settled")
	ErrQuoteUnavailable   = errors.New("no eligible route quote available")
	ErrInsufficientOutput = errors.New("quote receive amount is below required settlement amount")
	ErrUnsupportedRoute   = errors.New("provider does not support requested asset pair")
	ErrQuoteExpired       = errors.New("route quote has expired")
	ErrCircuitOpen        = errors.New("provider circuit breaker is open")
)

const (
	minBase58MintLen = 32
	maxBase58MintLen = 44
)

// Asset identifies a token strictly by its canonical mint address and network.
// Symbol-only identifiers such as "USDC" or "SOL" are rejected per ADR 0005.
type Asset struct {
	Mint    string
	Network string
}

// Validate enforces canonical base58 mint format and non-empty network.
func (a Asset) Validate() error {
	if !IsCanonicalMint(a.Mint) {
		return fmt.Errorf("%w: invalid mint %q", ErrInvalidAsset, a.Mint)
	}
	if strings.TrimSpace(a.Network) == "" {
		return fmt.Errorf("%w: network is required", ErrInvalidAsset)
	}
	return nil
}

// Equal reports whether two assets have identical canonical mint and network.
func (a Asset) Equal(other Asset) bool {
	return a.Mint == other.Mint && a.Network == other.Network
}

// IsZero reports whether both mint and network are empty.
func (a Asset) IsZero() bool {
	return a.Mint == "" && a.Network == ""
}

// IsCanonicalMint checks whether s is a valid base58 Solana mint address (32-44 chars).
func IsCanonicalMint(s string) bool {
	if len(s) < minBase58MintLen || len(s) > maxBase58MintLen {
		return false
	}
	for i := 0; i < len(s); i++ {
		if !isBase58Char(s[i]) {
			return false
		}
	}
	return true
}

func isBase58Char(c byte) bool {
	switch {
	case c >= '1' && c <= '9':
		return true
	case c >= 'A' && c <= 'H':
		return true
	case c >= 'J' && c <= 'N':
		return true
	case c >= 'P' && c <= 'Z':
		return true
	case c >= 'a' && c <= 'k':
		return true
	case c >= 'm' && c <= 'z':
		return true
	default:
		return false
	}
}

// AttemptStatus represents the lifecycle state of a route execution attempt.
type AttemptStatus string

const (
	AttemptQuoted      AttemptStatus = "quoted"
	AttemptSubmitted   AttemptStatus = "submitted"
	AttemptProvisional AttemptStatus = "provisional"
	AttemptUnresolved  AttemptStatus = "unresolved"
	AttemptConfirmed   AttemptStatus = "confirmed"
	AttemptFinalized   AttemptStatus = "finalized"
	AttemptFailed      AttemptStatus = "failed"
)

// IsSettled reports whether the attempt has already reached settlement.
func (s AttemptStatus) IsSettled() bool {
	return s == AttemptConfirmed || s == AttemptFinalized
}

// AllowsFailover reports whether the attempt is a verified terminal failure.
func (s AttemptStatus) AllowsFailover() bool {
	return s == AttemptFailed
}

// PaymentIntent captures the routing inputs for a payment in integer base units.
type PaymentIntent struct {
	IntentID        string
	Revision        int
	PayerAsset      Asset
	SettlementAsset Asset
	Amount          uint64
	Destination     string
	ExpiresAt       time.Time
}

// EffectivePayerAsset returns PayerAsset if set, otherwise SettlementAsset (same-mint).
func (p PaymentIntent) EffectivePayerAsset() Asset {
	if p.PayerAsset.IsZero() {
		return p.SettlementAsset
	}
	return p.PayerAsset
}

// IsCrossMint reports whether the payer asset differs from the settlement asset.
func (p PaymentIntent) IsCrossMint() bool {
	return !p.EffectivePayerAsset().Equal(p.SettlementAsset)
}

// Quote represents a provider's binding price and execution terms in integer base units.
type Quote struct {
	QuoteID        string
	IntentID       string
	IntentRevision int
	Provider       string
	Rail           string
	InputAsset     Asset
	OutputAsset    Asset
	SendAmount     uint64
	ReceiveAmount  uint64
	FeeAmount      uint64
	SlippageBuffer uint64
	ValidUntil     time.Time
	Metadata       map[string]string
}

// TotalCost returns fee + slippage_buffer using overflow-safe integer arithmetic.
func (q Quote) TotalCost() uint64 {
	sum, carry := bits.Add64(q.FeeAmount, q.SlippageBuffer, 0)
	if carry != 0 {
		return math.MaxUint64
	}
	return sum
}

// BuiltRoute contains the constructed payload ready for submission.
type BuiltRoute struct {
	QuoteID          string
	Provider         string
	Rail             string
	InputAsset       Asset
	OutputAsset      Asset
	SendAmount       uint64
	MinReceiveAmount uint64
	SerializedTx     string
	Destination      string
	ExpiresAt        time.Time
}

// RouteAttempt records a single provider attempt for a payment intent.
type RouteAttempt struct {
	AttemptID      string
	IntentID       string
	IntentRevision int
	Provider       string
	QuoteID        string
	Status         AttemptStatus
	InputAsset     Asset
	OutputAsset    Asset
	SendAmount     uint64
	ReceiveAmount  uint64
	TxSignature    string
	FailureReason  string
	UpdatedAt      time.Time
}

// RouteProvider defines the narrow provider interface specified by ADR 0052.
type RouteProvider interface {
	Name() string
	Supports(input Asset, output Asset) bool
	Quote(ctx context.Context, intent PaymentIntent, now time.Time) (Quote, error)
	Build(ctx context.Context, intent PaymentIntent, quote Quote) (BuiltRoute, error)
	Status(ctx context.Context, attempt RouteAttempt) (AttemptStatus, error)
}
