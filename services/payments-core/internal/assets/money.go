package assets

import (
	"bytes"
	"encoding/json"
	"fmt"
	"math/bits"
	"strconv"
	"strings"
)

// Money pairs a positive integer base-unit amount with its canonical mint and network.
// Floating-point representations and mainnet networks are strictly rejected (ADR 0005).
type Money struct {
	Amount  uint64
	Mint    string
	Network string
}

// NewMoney constructs and validates an integer base-unit Money value.
func NewMoney(amount uint64, mint, network string) (Money, error) {
	m := Money{
		Amount:  amount,
		Mint:    mint,
		Network: network,
	}
	if err := m.Validate(); err != nil {
		return Money{}, err
	}
	return m, nil
}

// Validate enforces positive integer base units, canonical mint address, and non-mainnet network.
func (m Money) Validate() error {
	if m.Amount == 0 {
		return ErrInvalidAmount
	}
	if err := ValidateMint(m.Mint); err != nil {
		return err
	}
	if err := ValidateNetwork(m.Network); err != nil {
		return err
	}
	return nil
}

// ValidateAgainst validates m and confirms its (Mint, Network) is registered in reg.
func (m Money) ValidateAgainst(reg *Registry) (Asset, error) {
	if err := m.Validate(); err != nil {
		return Asset{}, err
	}
	if reg == nil {
		return Asset{}, ErrAssetNotFound
	}
	return reg.Lookup(m.Mint, m.Network)
}

// SameAsset reports whether m and other refer to the same canonical (Mint, Network).
func (m Money) SameAsset(other Money) bool {
	return m.Mint == other.Mint && m.Network == other.Network
}

// Add returns m + other for matching assets using overflow-checked uint64 arithmetic.
func (m Money) Add(other Money) (Money, error) {
	if err := m.Validate(); err != nil {
		return Money{}, err
	}
	if err := other.Validate(); err != nil {
		return Money{}, err
	}
	if !m.SameAsset(other) {
		return Money{}, fmt.Errorf("%w: (%s, %s) != (%s, %s)", ErrAssetMismatch, m.Mint, m.Network, other.Mint, other.Network)
	}
	sum, carry := bits.Add64(m.Amount, other.Amount, 0)
	if carry != 0 {
		return Money{}, ErrOverflow
	}
	return Money{Amount: sum, Mint: m.Mint, Network: m.Network}, nil
}

// Sub returns m - other for matching assets using underflow-checked uint64 arithmetic.
func (m Money) Sub(other Money) (Money, error) {
	if err := m.Validate(); err != nil {
		return Money{}, err
	}
	if err := other.Validate(); err != nil {
		return Money{}, err
	}
	if !m.SameAsset(other) {
		return Money{}, fmt.Errorf("%w: (%s, %s) != (%s, %s)", ErrAssetMismatch, m.Mint, m.Network, other.Mint, other.Network)
	}
	if other.Amount > m.Amount {
		return Money{}, ErrUnderflow
	}
	return Money{Amount: m.Amount - other.Amount, Mint: m.Mint, Network: m.Network}, nil
}

// FormatBaseUnits returns the integer base-unit amount as a decimal string.
func (m Money) FormatBaseUnits() string {
	return strconv.FormatUint(m.Amount, 10)
}

// ParseBaseUnits parses a strictly positive base-10 integer string into uint64 base units.
// Floating-point strings, signs, whitespace, and zero are rejected.
func ParseBaseUnits(raw string) (uint64, error) {
	if raw == "" {
		return 0, ErrInvalidAmount
	}
	if strings.ContainsAny(raw, ".eE") {
		return 0, fmt.Errorf("%w: %q", ErrFloatNotAllowed, raw)
	}
	for i := 0; i < len(raw); i++ {
		if raw[i] < '0' || raw[i] > '9' {
			return 0, fmt.Errorf("%w: %q", ErrInvalidAmount, raw)
		}
	}
	val, err := strconv.ParseUint(raw, 10, 64)
	if err != nil {
		return 0, fmt.Errorf("%w: %v", ErrInvalidAmount, err)
	}
	if val == 0 {
		return 0, ErrInvalidAmount
	}
	return val, nil
}

type moneyWire struct {
	Amount  json.RawMessage `json:"amount"`
	Mint    string          `json:"mint"`
	Network string          `json:"network"`
}

// MarshalJSON encodes Money with amount as a decimal string per ADR 0005.
func (m Money) MarshalJSON() ([]byte, error) {
	if err := m.Validate(); err != nil {
		return nil, err
	}
	type out struct {
		Amount  string `json:"amount"`
		Mint    string `json:"mint"`
		Network string `json:"network"`
	}
	return json.Marshal(out{
		Amount:  m.FormatBaseUnits(),
		Mint:    m.Mint,
		Network: m.Network,
	})
}

// UnmarshalJSON decodes Money from JSON, accepting amount as a decimal integer string
// or integer JSON number while rejecting floats, zero, invalid mints, and mainnet.
func (m *Money) UnmarshalJSON(data []byte) error {
	var wire moneyWire
	if err := json.Unmarshal(data, &wire); err != nil {
		return fmt.Errorf("parse money json: %w", err)
	}
	trimmed := bytes.TrimSpace(wire.Amount)
	if len(trimmed) == 0 || bytes.Equal(trimmed, []byte("null")) {
		return ErrInvalidAmount
	}
	var rawAmount string
	if trimmed[0] == '"' {
		if err := json.Unmarshal(trimmed, &rawAmount); err != nil {
			return fmt.Errorf("%w: %v", ErrInvalidAmount, err)
		}
	} else {
		rawAmount = string(trimmed)
	}
	amount, err := ParseBaseUnits(rawAmount)
	if err != nil {
		return err
	}
	parsed, err := NewMoney(amount, wire.Mint, wire.Network)
	if err != nil {
		return err
	}
	*m = parsed
	return nil
}
