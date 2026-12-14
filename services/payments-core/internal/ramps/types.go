package ramps

import (
	"context"
	"errors"
	"fmt"
	"strings"
	"time"
)

var (
	// ErrUnresolved indicates a timeout, network error, 5xx, rate limit, or
	// ambiguous provider response. Callers must reconcile and NEVER mark the
	// transfer as failed or fail over to another provider.
	ErrUnresolved = errors.New("ramp transfer outcome is unresolved; reconciliation required")

	ErrInvalidAmount         = errors.New("amount must be a positive integer base unit")
	ErrInvalidAsset          = errors.New("asset must specify canonical base58 mint, network, and decimals")
	ErrInvalidIdempotencyKey = errors.New("idempotency key must be a valid UUID")
	ErrProductionDisallowed  = errors.New("production ramp endpoint is disabled; sandbox or explicit opt-in required")
	ErrProviderRejected      = errors.New("ramp provider rejected request")
	ErrInvalidWebhook        = errors.New("invalid ramp webhook payload or signature")
	ErrUnsupportedCurrency   = errors.New("unsupported fiat currency or asset")
)

const (
	// SolanaDevnetUSDCMint is the canonical Circle USDC mint on Solana devnet.
	SolanaDevnetUSDCMint = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU"
	// SolanaDevnetNetwork identifies the Solana devnet network.
	SolanaDevnetNetwork = "solana-devnet"
	// USDCDecimals is the base-unit precision for USDC.
	USDCDecimals uint8 = 6

	minBase58MintLen = 32
	maxBase58MintLen = 44
)

// TransferStatus represents the normalized lifecycle state of a ramp transfer.
type TransferStatus string

const (
	StatusPending    TransferStatus = "pending"
	StatusCompleted  TransferStatus = "completed"
	StatusFailed     TransferStatus = "failed"
	StatusUnresolved TransferStatus = "unresolved"
)

// Direction identifies whether a ramp transfer moves fiat->crypto or crypto->fiat.
type Direction string

const (
	DirectionOnRamp  Direction = "on_ramp"
	DirectionOffRamp Direction = "off_ramp"
)

// Asset identifies a token by canonical base58 mint address, network, and decimals.
type Asset struct {
	Mint     string
	Network  string
	Decimals uint8
}

// DefaultDevnetUSDC returns the canonical Solana devnet USDC asset.
func DefaultDevnetUSDC() Asset {
	return Asset{
		Mint:     SolanaDevnetUSDCMint,
		Network:  SolanaDevnetNetwork,
		Decimals: USDCDecimals,
	}
}

// Validate enforces canonical base58 mint format, non-empty network, and supported precision.
func (a Asset) Validate() error {
	if !isCanonicalMint(a.Mint) {
		return fmt.Errorf("%w: invalid mint %q", ErrInvalidAsset, a.Mint)
	}
	if strings.TrimSpace(a.Network) == "" {
		return fmt.Errorf("%w: network is required", ErrInvalidAsset)
	}
	if a.Decimals > 18 {
		return fmt.Errorf("%w: decimals %d exceeds max 18", ErrInvalidAsset, a.Decimals)
	}
	return nil
}

// Equal reports whether two assets share identical mint, network, and decimals.
func (a Asset) Equal(other Asset) bool {
	return a.Mint == other.Mint && a.Network == other.Network && a.Decimals == other.Decimals
}

// QuoteRequest requests a ramp conversion quote in integer base units.
type QuoteRequest struct {
	Direction       Direction
	FiatCurrency    string
	Asset           Asset
	AmountBaseUnits uint64
}

// Quote captures binding ramp conversion terms in integer base units.
type Quote struct {
	QuoteID          string
	Provider         string
	Direction        Direction
	FiatCurrency     string
	Asset            Asset
	SendAmount       uint64
	ReceiveAmount    uint64
	FeeAmount        uint64
	ExpiresAt        time.Time
}

// OnRampRequest initiates a fiat-to-stablecoin on-ramp transfer to a blockchain destination.
type OnRampRequest struct {
	IdempotencyKey           string
	FiatCurrency             string
	Asset                    Asset
	AmountBaseUnits          uint64
	SourceWalletID           string
	DestinationAddress       string
	TrackingRef              string
	BeneficiaryAccountNumber string
}

// OffRampRequest initiates a stablecoin-to-fiat payout to a bank destination.
type OffRampRequest struct {
	IdempotencyKey    string
	FiatCurrency      string
	Asset             Asset
	AmountBaseUnits   uint64
	SourceWalletID    string
	DestinationBankID string
}

// Transfer is the normalized representation of a ramp on-ramp or off-ramp transfer.
type Transfer struct {
	ID              string
	Provider        string
	Direction       Direction
	Status          TransferStatus
	FiatCurrency    string
	Asset           Asset
	AmountBaseUnits uint64
	FeeBaseUnits    uint64
	Destination     string
	TransactionHash string
	TrackingRef     string
	ErrorCode       string
	CreatedAt       time.Time
	UpdatedAt       time.Time
}

// RampProvider defines the narrow ramp adapter contract for fiat-to-stablecoin rails.
type RampProvider interface {
	Name() string
	Quote(ctx context.Context, req QuoteRequest) (Quote, error)
	CreateOnRamp(ctx context.Context, req OnRampRequest) (Transfer, error)
	CreateOffRamp(ctx context.Context, req OffRampRequest) (Transfer, error)
	GetTransferStatus(ctx context.Context, transferID string, direction Direction) (Transfer, error)
}

// IsValidUUID checks canonical RFC 4122 8-4-4-4-12 hexadecimal UUID format.
func IsValidUUID(s string) bool {
	if len(s) != 36 {
		return false
	}
	for i := 0; i < 36; i++ {
		c := s[i]
		if i == 8 || i == 13 || i == 18 || i == 23 {
			if c != '-' {
				return false
			}
			continue
		}
		if !isHexDigit(c) {
			return false
		}
	}
	return true
}

func isHexDigit(c byte) bool {
	return (c >= '0' && c <= '9') || (c >= 'a' && c <= 'f') || (c >= 'A' && c <= 'F')
}

func isCanonicalMint(s string) bool {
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
