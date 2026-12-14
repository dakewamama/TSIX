package assets

import (
	"errors"
	"fmt"
	"sort"
	"strings"
	"sync"
)

const (
	// TokenProgramID is the classic SPL Token program address.
	TokenProgramID = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
	// Token2022ProgramID is the SPL Token-2022 (Token Extensions) program address.
	Token2022ProgramID = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb"

	NetworkDevnet   = "devnet"
	NetworkLocalnet = "localnet"

	// Canonical devnet mints (ADR 0005, PP-04 deploy/devnet/mirror-mints.json, deploy/devnet/settlement.json).
	DevnetUSDCMint       = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU"
	DevnetSettlementMint = "7vCfh4uS6pr8G5GmoMJ7XXFAhk2KdebGtuJ17pEPSpJ3"
	DevnetUSDTMirrorMint = "9hCaN7b1U6DzVosLFVd94PxDyyDGRRs3ZEHcZq4jamZK"
	DevnetUSDGMirrorMint = "CJ8iji2oDGxKyGEtC6i4J3zDXVKQGidPJQQ1KwDowXX9"

	// DefaultStablecoinDecimals is the decimal precision of devnet USDC, USDT, and USDG.
	DefaultStablecoinDecimals uint8 = 6
)

var (
	ErrInvalidMint          = errors.New("invalid canonical base58 mint address")
	ErrSymbolNotAllowed     = errors.New("currency symbol is not a valid asset identifier")
	ErrInvalidNetwork       = errors.New("network must be devnet or localnet")
	ErrMainnetForbidden     = errors.New("mainnet is forbidden")
	ErrInvalidTokenProgram  = errors.New("unsupported token program")
	ErrAssetNotFound        = errors.New("asset not found in registry")
	ErrAssetAlreadyExists   = errors.New("asset already registered")
	ErrTokenProgramMismatch = errors.New("token program does not match registered asset")
	ErrDecimalsMismatch     = errors.New("decimals do not match registered asset")
	ErrHazardousExtension   = errors.New("hazardous Token-2022 extension refused")
	ErrNonZeroTransferFee   = errors.New("non-zero Token-2022 transfer fee refused")
	ErrUnsupportedExtension = errors.New("unsupported Token-2022 extension refused")
	ErrInvalidAmount        = errors.New("amount must be a positive integer in base units")
	ErrFloatNotAllowed      = errors.New("floating point amounts are forbidden")
	ErrAssetMismatch        = errors.New("money mint and network must match")
	ErrOverflow             = errors.New("uint64 arithmetic overflow")
	ErrUnderflow            = errors.New("uint64 arithmetic underflow")
)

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

// Key uniquely identifies an asset by canonical mint address and network.
type Key struct {
	Mint    string
	Network string
}

// Asset describes a canonical registered stablecoin mint on a specific network.
// DisplaySymbol is strictly for human display and is never used as a lookup key.
type Asset struct {
	Mint          string
	Network       string
	TokenProgram  string
	Decimals      uint8
	DisplaySymbol string
}

// Key returns the registry lookup key for the asset.
func (a Asset) Key() Key {
	return Key{Mint: a.Mint, Network: a.Network}
}

// IsToken2022 reports whether the asset uses the Token-2022 program.
func (a Asset) IsToken2022() bool {
	return a.TokenProgram == Token2022ProgramID
}

// Validate checks that the asset uses a canonical 32-byte mint address, an allowed
// non-mainnet network, and a supported SPL token program.
func (a Asset) Validate() error {
	if err := ValidateMint(a.Mint); err != nil {
		return err
	}
	if err := ValidateNetwork(a.Network); err != nil {
		return err
	}
	if err := ValidateTokenProgram(a.TokenProgram); err != nil {
		return err
	}
	return nil
}

// Registry stores canonical assets keyed strictly by (Mint, Network).
type Registry struct {
	mu     sync.RWMutex
	assets map[Key]Asset
}

// NewRegistry returns an empty asset registry.
func NewRegistry() *Registry {
	return &Registry{
		assets: make(map[Key]Asset),
	}
}

// DefaultDevnetRegistry returns a registry preloaded with canonical devnet stablecoins:
// Circle devnet USDC, the devnet settlement mint, PP-04 devnet USDT mirror (SPL Token),
// and PP-04 devnet USDG mirror (Token-2022).
func DefaultDevnetRegistry() *Registry {
	reg := NewRegistry()
	defaults := []Asset{
		{
			Mint:          DevnetUSDCMint,
			Network:       NetworkDevnet,
			TokenProgram:  TokenProgramID,
			Decimals:      DefaultStablecoinDecimals,
			DisplaySymbol: "USDC",
		},
		{
			Mint:          DevnetSettlementMint,
			Network:       NetworkDevnet,
			TokenProgram:  TokenProgramID,
			Decimals:      DefaultStablecoinDecimals,
			DisplaySymbol: "USDC",
		},
		{
			Mint:          DevnetUSDTMirrorMint,
			Network:       NetworkDevnet,
			TokenProgram:  TokenProgramID,
			Decimals:      DefaultStablecoinDecimals,
			DisplaySymbol: "USDT",
		},
		{
			Mint:          DevnetUSDGMirrorMint,
			Network:       NetworkDevnet,
			TokenProgram:  Token2022ProgramID,
			Decimals:      DefaultStablecoinDecimals,
			DisplaySymbol: "USDG",
		},
	}
	for _, a := range defaults {
		if err := reg.Register(a); err != nil {
			panic(fmt.Sprintf("invalid default devnet asset %s: %v", a.Mint, err))
		}
	}
	return reg
}

// Register validates and inserts an asset into the registry.
func (r *Registry) Register(asset Asset) error {
	if err := asset.Validate(); err != nil {
		return err
	}
	key := asset.Key()
	r.mu.Lock()
	defer r.mu.Unlock()
	if _, exists := r.assets[key]; exists {
		return fmt.Errorf("%w: (%s, %s)", ErrAssetAlreadyExists, key.Mint, key.Network)
	}
	r.assets[key] = asset
	return nil
}

// Lookup fetches a registered asset by canonical (mint, network).
// Currency symbols such as "USDC", "USDT", or "USDG" are rejected.
func (r *Registry) Lookup(mint, network string) (Asset, error) {
	if err := ValidateMint(mint); err != nil {
		return Asset{}, err
	}
	if err := ValidateNetwork(network); err != nil {
		return Asset{}, err
	}
	key := Key{Mint: mint, Network: network}
	r.mu.RLock()
	asset, ok := r.assets[key]
	r.mu.RUnlock()
	if !ok {
		return Asset{}, fmt.Errorf("%w: (%s, %s)", ErrAssetNotFound, mint, network)
	}
	return asset, nil
}

// List returns all registered assets for a network sorted by mint address.
func (r *Registry) List(network string) ([]Asset, error) {
	if err := ValidateNetwork(network); err != nil {
		return nil, err
	}
	r.mu.RLock()
	out := make([]Asset, 0, len(r.assets))
	for _, a := range r.assets {
		if a.Network == network {
			out = append(out, a)
		}
	}
	r.mu.RUnlock()
	sort.Slice(out, func(i, j int) bool {
		return out[i].Mint < out[j].Mint
	})
	return out, nil
}

// ValidateTransferChecked verifies that a TransferChecked call matches the registered
// asset's token program, decimals, and positive base-unit amount.
func (r *Registry) ValidateTransferChecked(mint, network, tokenProgram string, decimals uint8, amount uint64) (Asset, error) {
	asset, err := r.Lookup(mint, network)
	if err != nil {
		return Asset{}, err
	}
	if err := ValidateTokenProgram(tokenProgram); err != nil {
		return Asset{}, err
	}
	if tokenProgram != asset.TokenProgram {
		return Asset{}, fmt.Errorf("%w: got %s, want %s", ErrTokenProgramMismatch, tokenProgram, asset.TokenProgram)
	}
	if decimals != asset.Decimals {
		return Asset{}, fmt.Errorf("%w: got %d, want %d", ErrDecimalsMismatch, decimals, asset.Decimals)
	}
	if amount == 0 {
		return Asset{}, ErrInvalidAmount
	}
	return asset, nil
}

// ValidateNetwork enforces devnet or localnet and explicitly refuses mainnet.
func ValidateNetwork(network string) error {
	normalized := strings.ToLower(strings.TrimSpace(network))
	if normalized == "mainnet" || normalized == "mainnet-beta" {
		return fmt.Errorf("%w: %q", ErrMainnetForbidden, network)
	}
	if network != NetworkDevnet && network != NetworkLocalnet {
		return fmt.Errorf("%w: %q", ErrInvalidNetwork, network)
	}
	return nil
}

// ValidateTokenProgram checks that programID is either classic SPL Token or Token-2022.
func ValidateTokenProgram(programID string) error {
	if programID != TokenProgramID && programID != Token2022ProgramID {
		return fmt.Errorf("%w: %q", ErrInvalidTokenProgram, programID)
	}
	return nil
}

// ValidateMint verifies that mint is a canonical 32-byte base58 Solana public key
// and rejects short currency symbols.
func ValidateMint(mint string) error {
	if mint == "" {
		return fmt.Errorf("%w: empty mint", ErrInvalidMint)
	}
	if looksLikeSymbol(mint) {
		return fmt.Errorf("%w: %q", ErrSymbolNotAllowed, mint)
	}
	raw, err := decodeBase58(mint)
	if err != nil {
		return fmt.Errorf("%w: %v", ErrInvalidMint, err)
	}
	if len(raw) != 32 {
		return fmt.Errorf("%w: decoded length %d, want 32", ErrInvalidMint, len(raw))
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
		if !isLetter && !isDigit && c != '-' && c != '_' {
			return false
		}
	}
	return true
}

func decodeBase58(s string) ([]byte, error) {
	zeros := 0
	for zeros < len(s) && s[zeros] == '1' {
		zeros++
	}
	size := len(s)*733/1000 + 1
	buf := make([]byte, size)
	for i := zeros; i < len(s); i++ {
		digit := base58Index[s[i]]
		if digit < 0 {
			return nil, fmt.Errorf("invalid base58 character %q", s[i])
		}
		carry := int(digit)
		for j := size - 1; j >= 0; j-- {
			carry += 58 * int(buf[j])
			buf[j] = byte(carry % 256)
			carry /= 256
		}
	}
	start := 0
	for start < size && buf[start] == 0 {
		start++
	}
	out := make([]byte, zeros+(size-start))
	copy(out[zeros:], buf[start:])
	return out, nil
}
