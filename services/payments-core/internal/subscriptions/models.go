package subscriptions

import (
	"errors"
	"fmt"
	"strings"
	"time"
)

const (
	// SolanaSubscriptionsProgramID is the deployed devnet Solana Subscriptions program (ADR 0016 / RS-02).
	SolanaSubscriptionsProgramID = "De1egAFMkMWZSN5rYXRj9CAdheBamobVNubTsi9avR44"

	// TokenProgramID is the classic SPL Token program address.
	TokenProgramID = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
	// Token2022ProgramID is the SPL Token-2022 program address.
	Token2022ProgramID = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb"

	NetworkDevnet   = "devnet"
	NetworkLocalnet = "localnet"
)

var (
	ErrInvalidPlan          = errors.New("invalid subscription plan")
	ErrInvalidSubscription  = errors.New("invalid subscription")
	ErrInvalidMint          = errors.New("invalid canonical base58 mint address")
	ErrSymbolNotAllowed     = errors.New("currency symbol is not a valid asset identifier")
	ErrInvalidNetwork       = errors.New("network must be devnet or localnet")
	ErrMainnetForbidden     = errors.New("mainnet is forbidden")
	ErrInvalidTokenProgram  = errors.New("unsupported token program")
	ErrInvalidAmount        = errors.New("amount must be a positive integer in base units")
	ErrInvalidKeeperFee     = errors.New("keeper fee cannot exceed plan amount")
	ErrInvalidInterval      = errors.New("billing interval must be positive")
	ErrInvalidMaxRetries    = errors.New("max retries cannot be negative")
	ErrInvalidGracePeriod   = errors.New("grace period cannot be negative")
	ErrPlanNotFound         = errors.New("plan not found")
	ErrPlanAlreadyExists    = errors.New("plan already exists")
	ErrSubscriptionNotFound = errors.New("subscription not found")
	ErrSubscriptionExists   = errors.New("subscription already exists")
	ErrCycleNotFound        = errors.New("billing cycle not found")
	ErrInvalidTransition    = errors.New("invalid subscription state transition")
	ErrAlreadyCanceled      = errors.New("subscription is already canceled")
	ErrInvalidCancelMode    = errors.New("invalid cancellation mode")
	ErrCycleNotUnresolved   = errors.New("billing cycle is not unresolved")
	ErrChargeTimeout        = errors.New("charge timed out")
	ErrChargeAmbiguous      = errors.New("charge outcome is ambiguous")
	ErrChargeFailed         = errors.New("charge failed")
	ErrDelegateOverwritten  = errors.New("external token delegate overwrote subscription authority")
	ErrKeeperFeeExceeded    = errors.New("keeper destination total exceeds authorized keeper fee")
	ErrNilCharger           = errors.New("charger is required")
	ErrNilStore             = errors.New("store is required")
)

type SubscriptionStatus string

const (
	StatusActive   SubscriptionStatus = "active"
	StatusPastDue  SubscriptionStatus = "past_due"
	StatusPaused   SubscriptionStatus = "paused"
	StatusCanceled SubscriptionStatus = "canceled"
)

type CycleStatus string

const (
	CyclePending    CycleStatus = "pending"
	CycleConfirmed  CycleStatus = "confirmed"
	CycleFailed     CycleStatus = "failed"
	CycleUnresolved CycleStatus = "unresolved"
)

type CancellationMode string

const (
	CancelModeNone             CancellationMode = ""
	CancelModeEndOfPeriod      CancellationMode = "end_of_period"
	CancelModeImmediate        CancellationMode = "immediate"
	CancelModeAuthorityRevoked CancellationMode = "authority_revoked"
	CancelModeDunningExhausted CancellationMode = "dunning_exhausted"
)

// Plan defines immutable recurring billing terms corresponding to a Solana Subscriptions Plan (ADR 0016).
// Amount is in integer base units and includes KeeperFee (Amount = InvoiceAmount + KeeperFee).
type Plan struct {
	ID                 string
	MerchantID         string
	Name               string
	Amount             uint64
	KeeperFee          uint64
	Mint               string
	Network            string
	TokenProgram       string
	PlanPDA            string
	IntervalSeconds    int64
	MaxRetries         int
	GracePeriodSeconds int64
	CreatedAt          time.Time
}

// InvoiceAmount returns the merchant's share of the period amount in base units.
func (p Plan) InvoiceAmount() uint64 {
	if p.KeeperFee >= p.Amount {
		return 0
	}
	return p.Amount - p.KeeperFee
}

func (p Plan) Validate() error {
	if strings.TrimSpace(p.ID) == "" {
		return fmt.Errorf("%w: plan id is required", ErrInvalidPlan)
	}
	if strings.TrimSpace(p.MerchantID) == "" {
		return fmt.Errorf("%w: merchant id is required", ErrInvalidPlan)
	}
	if p.Amount == 0 {
		return ErrInvalidAmount
	}
	if p.KeeperFee > p.Amount {
		return ErrInvalidKeeperFee
	}
	if err := ValidateMint(p.Mint); err != nil {
		return err
	}
	if err := ValidateNetwork(p.Network); err != nil {
		return err
	}
	if p.TokenProgram != "" {
		if err := ValidateTokenProgram(p.TokenProgram); err != nil {
			return err
		}
	}
	if p.PlanPDA != "" {
		if err := ValidateBase58Pubkey(p.PlanPDA); err != nil {
			return fmt.Errorf("%w: invalid plan PDA", ErrInvalidPlan)
		}
	}
	if p.IntervalSeconds <= 0 {
		return ErrInvalidInterval
	}
	if p.MaxRetries < 0 {
		return ErrInvalidMaxRetries
	}
	if p.GracePeriodSeconds < 0 {
		return ErrInvalidGracePeriod
	}
	return nil
}

// Subscription represents a subscriber's billing agreement, modeled separately from each BillingCycle.
type Subscription struct {
	ID                 string
	PlanID             string
	MerchantID         string
	Subscriber         string
	Amount             uint64
	KeeperFee          uint64
	Mint               string
	Network            string
	TokenProgram       string
	DelegationPDA      string
	IntervalSeconds    int64
	MaxRetries         int
	GracePeriodSeconds int64
	Status             SubscriptionStatus
	PeriodIndex        uint64
	NextBillingAt      time.Time
	PastDueSince       *time.Time
	RetryCount         int
	CancelAtPeriodEnd  bool
	CancelMode         CancellationMode
	PausedAt           *time.Time
	CanceledAt         *time.Time
	CreatedAt          time.Time
	UpdatedAt          time.Time
}

func (s Subscription) Validate() error {
	if strings.TrimSpace(s.ID) == "" {
		return fmt.Errorf("%w: subscription id is required", ErrInvalidSubscription)
	}
	if strings.TrimSpace(s.PlanID) == "" {
		return fmt.Errorf("%w: plan id is required", ErrInvalidSubscription)
	}
	if strings.TrimSpace(s.MerchantID) == "" {
		return fmt.Errorf("%w: merchant id is required", ErrInvalidSubscription)
	}
	if strings.TrimSpace(s.Subscriber) == "" {
		return fmt.Errorf("%w: subscriber is required", ErrInvalidSubscription)
	}
	if s.Amount == 0 {
		return ErrInvalidAmount
	}
	if s.KeeperFee > s.Amount {
		return ErrInvalidKeeperFee
	}
	if err := ValidateMint(s.Mint); err != nil {
		return err
	}
	if err := ValidateNetwork(s.Network); err != nil {
		return err
	}
	if s.TokenProgram != "" {
		if err := ValidateTokenProgram(s.TokenProgram); err != nil {
			return err
		}
	}
	if s.DelegationPDA != "" {
		if err := ValidateBase58Pubkey(s.DelegationPDA); err != nil {
			return fmt.Errorf("%w: invalid delegation PDA", ErrInvalidSubscription)
		}
	}
	if s.IntervalSeconds <= 0 {
		return ErrInvalidInterval
	}
	if s.MaxRetries < 0 {
		return ErrInvalidMaxRetries
	}
	if s.GracePeriodSeconds < 0 {
		return ErrInvalidGracePeriod
	}
	switch s.Status {
	case StatusActive, StatusPastDue, StatusPaused, StatusCanceled:
	default:
		return fmt.Errorf("%w: unknown status %q", ErrInvalidSubscription, s.Status)
	}
	return nil
}

// BillingCycle records a single scheduled collection attempt for a specific subscription period.
type BillingCycle struct {
	IdempotencyKey string
	SubscriptionID string
	PlanID         string
	PeriodIndex    uint64
	Amount         uint64
	KeeperFee      uint64
	Mint           string
	Network        string
	Status         CycleStatus
	Attempts       int
	TxSignature    string
	FailureReason  string
	LastError      string
	ScheduledAt    time.Time
	LastAttemptAt  *time.Time
	ConfirmedAt    *time.Time
	ResolvedAt     *time.Time
}

// CycleIdempotencyKey returns the deterministic per-cycle idempotency key: sub:<id>:cycle:<period_index>.
func CycleIdempotencyKey(subscriptionID string, periodIndex uint64) string {
	return fmt.Sprintf("sub:%s:cycle:%d", subscriptionID, periodIndex)
}

// CheckKeeperFeeBound flags a period whose keeper-destination total exceeds the authorized keeper fee (ADR 0016).
func CheckKeeperFeeBound(sub Subscription, keeperPulled uint64) error {
	if keeperPulled > sub.KeeperFee {
		return fmt.Errorf("%w: pulled %d > authorized %d", ErrKeeperFeeExceeded, keeperPulled, sub.KeeperFee)
	}
	return nil
}

const base58Alphabet = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"

var base58Index [256]int8

func init() {
	for i := range base58Index {
		base58Index[i] = -1
	}
	for i := 0; i < len(base58Alphabet); i++ {
		base58Index[base58Alphabet[i]] = int8(i)
	}
}

// ValidateNetwork enforces devnet or localnet only, explicitly forbidding mainnet.
func ValidateNetwork(network string) error {
	normalized := strings.ToLower(strings.TrimSpace(network))
	switch normalized {
	case NetworkDevnet, NetworkLocalnet:
		if network != normalized {
			return fmt.Errorf("%w: got %q", ErrInvalidNetwork, network)
		}
		return nil
	case "mainnet", "mainnet-beta":
		return fmt.Errorf("%w: %q", ErrMainnetForbidden, network)
	default:
		if strings.Contains(normalized, "mainnet") {
			return fmt.Errorf("%w: %q", ErrMainnetForbidden, network)
		}
		return fmt.Errorf("%w: got %q", ErrInvalidNetwork, network)
	}
}

// ValidateTokenProgram ensures the token program is either SPL Token or Token-2022.
func ValidateTokenProgram(program string) error {
	if program != TokenProgramID && program != Token2022ProgramID {
		return fmt.Errorf("%w: %q", ErrInvalidTokenProgram, program)
	}
	return nil
}

// ValidateMint rejects currency symbols and non-canonical mint strings, requiring a 32-byte base58 Solana address.
func ValidateMint(mint string) error {
	if mint == "" {
		return fmt.Errorf("%w: empty mint", ErrInvalidMint)
	}
	if looksLikeSymbol(mint) {
		return fmt.Errorf("%w: %q", ErrSymbolNotAllowed, mint)
	}
	if err := ValidateBase58Pubkey(mint); err != nil {
		return fmt.Errorf("%w: %q", ErrInvalidMint, mint)
	}
	return nil
}

func looksLikeSymbol(s string) bool {
	if len(s) == 0 || len(s) > 12 {
		return false
	}
	for i := 0; i < len(s); i++ {
		c := s[i]
		isLetter := (c >= 'A' && c <= 'Z') || (c >= 'a' && c <= 'z')
		isDigit := c >= '0' && c <= '9'
		isSep := c == '-' || c == '_' || c == '.'
		if !isLetter && !isDigit && !isSep {
			return false
		}
	}
	return true
}

// ValidateBase58Pubkey checks that s decodes to an exact 32-byte Solana public key.
func ValidateBase58Pubkey(s string) error {
	if len(s) < 32 || len(s) > 44 {
		return ErrInvalidMint
	}
	var zeros int
	for zeros < len(s) && s[zeros] == '1' {
		zeros++
	}
	// Max 32 bytes decoded.
	buf := make([]byte, 32)
	for i := 0; i < len(s); i++ {
		val := base58Index[s[i]]
		if val < 0 {
			return ErrInvalidMint
		}
		carry := int(val)
		for j := len(buf) - 1; j >= 0; j-- {
			carry += 58 * int(buf[j])
			buf[j] = byte(carry % 256)
			carry /= 256
		}
		if carry != 0 {
			return ErrInvalidMint
		}
	}
	// Count leading zero bytes in buf.
	firstNonZero := 0
	for firstNonZero < len(buf) && buf[firstNonZero] == 0 {
		firstNonZero++
	}
	decodedLen := zeros + (len(buf) - firstNonZero)
	if decodedLen != 32 {
		return ErrInvalidMint
	}
	return nil
}

func cloneTimePtr(t *time.Time) *time.Time {
	if t == nil {
		return nil
	}
	cp := *t
	return &cp
}

func cloneSubscription(s Subscription) Subscription {
	s.PastDueSince = cloneTimePtr(s.PastDueSince)
	s.PausedAt = cloneTimePtr(s.PausedAt)
	s.CanceledAt = cloneTimePtr(s.CanceledAt)
	return s
}

func cloneCycle(c BillingCycle) BillingCycle {
	c.LastAttemptAt = cloneTimePtr(c.LastAttemptAt)
	c.ConfirmedAt = cloneTimePtr(c.ConfirmedAt)
	c.ResolvedAt = cloneTimePtr(c.ResolvedAt)
	return c
}
