package settlement

import (
	"crypto/sha256"
	"errors"
	"fmt"
	"math/bits"
	"net/url"
	"strconv"
	"strings"
	"time"
)

const DirectRail = "tsix_payments_direct"

var (
	// ErrUnresolvedMovement indicates an on-chain movement carrying the intent's
	// reference that did not execute through the expected settlement program
	// (for example, a bare SPL token transfer). Per ADR 0040 and AGENTS.md,
	// this stays unresolved for reconciliation and must never mark the intent
	// failed or trigger failover.
	ErrUnresolvedMovement = errors.New("unmatched on-chain movement requires reconciliation")
	ErrInvalidSettlement  = errors.New("settlement evidence does not match expected intent terms")
	ErrAliasedAccounts    = errors.New("source, destination, and treasury token accounts must be distinct")
	ErrInvalidFee         = errors.New("fee configuration leaves no positive net settlement amount")
)

// FeeSplit holds exact integer base-unit amounts for a direct settlement.
type FeeSplit struct {
	Gross uint64
	Net   uint64
	Fee   uint64
}

// ComputeFeeSplit computes fee = floor(gross * feeBps / 10000) and net = gross - fee
// using 128-bit integer arithmetic, matching programs/tsix_payments/src/lib.rs.
func ComputeFeeSplit(gross uint64, feeBps uint16) (FeeSplit, error) {
	if gross == 0 {
		return FeeSplit{}, errors.New("gross amount must be positive")
	}
	if uint64(feeBps) >= bpsScale {
		return FeeSplit{}, fmt.Errorf("%w: fee_bps %d >= %d", ErrInvalidFee, feeBps, bpsScale)
	}
	hi, lo := bits.Mul64(gross, uint64(feeBps))
	fee, _ := bits.Div64(hi, lo, bpsScale)
	if fee >= gross {
		return FeeSplit{}, ErrInvalidFee
	}
	net := gross - fee
	if net == 0 {
		return FeeSplit{}, ErrInvalidFee
	}
	return FeeSplit{Gross: gross, Net: net, Fee: fee}, nil
}

// DeriveConfigPDA returns the canonical ["config"] PDA for programID.
func DeriveConfigPDA(programID string) (string, uint8, error) {
	pid, err := DecodePubkey(programID)
	if err != nil {
		return "", 0, fmt.Errorf("program ID: %w", err)
	}
	pda, bump, err := FindProgramAddress([][]byte{[]byte("config")}, pid)
	if err != nil {
		return "", 0, err
	}
	return EncodePubkey(pda), bump, nil
}

// DeriveMerchantPDA returns the canonical ["merchant", authority] PDA.
func DeriveMerchantPDA(programID, merchantAuthority string) (string, uint8, error) {
	pid, err := DecodePubkey(programID)
	if err != nil {
		return "", 0, fmt.Errorf("program ID: %w", err)
	}
	auth, err := DecodePubkey(merchantAuthority)
	if err != nil {
		return "", 0, fmt.Errorf("merchant authority: %w", err)
	}
	pda, bump, err := FindProgramAddress([][]byte{[]byte("merchant"), auth[:]}, pid)
	if err != nil {
		return "", 0, err
	}
	return EncodePubkey(pda), bump, nil
}

// DeriveIntentPDA returns the canonical ["intent", merchantPDA, intentID] PDA.
func DeriveIntentPDA(programID, merchantPDA string, intentID [16]byte) (string, uint8, error) {
	pid, err := DecodePubkey(programID)
	if err != nil {
		return "", 0, fmt.Errorf("program ID: %w", err)
	}
	merchant, err := DecodePubkey(merchantPDA)
	if err != nil {
		return "", 0, fmt.Errorf("merchant PDA: %w", err)
	}
	pda, bump, err := FindProgramAddress([][]byte{[]byte("intent"), merchant[:], intentID[:]}, pid)
	if err != nil {
		return "", 0, err
	}
	return EncodePubkey(pda), bump, nil
}

// DeriveEventAuthorityPDA returns the Anchor #[event_cpi] ["__event_authority"] PDA.
func DeriveEventAuthorityPDA(programID string) (string, uint8, error) {
	pid, err := DecodePubkey(programID)
	if err != nil {
		return "", 0, fmt.Errorf("program ID: %w", err)
	}
	pda, bump, err := FindProgramAddress([][]byte{[]byte("__event_authority")}, pid)
	if err != nil {
		return "", 0, err
	}
	return EncodePubkey(pda), bump, nil
}

// DeriveReferenceKey deterministically derives a non-zero 32-byte Solana
// reference public key from a payment intent UUIDv7.
func DeriveReferenceKey(intentID [16]byte) string {
	h := sha256.New()
	h.Write([]byte("tsix:payment_intent:reference:"))
	h.Write(intentID[:])
	var ref [32]byte
	copy(ref[:], h.Sum(nil))
	return EncodePubkey(ref)
}

// PayIntentDiscriminator returns the 8-byte Anchor discriminator for pay_intent.
func PayIntentDiscriminator() [8]byte {
	sum := sha256.Sum256([]byte("global:pay_intent"))
	var disc [8]byte
	copy(disc[:], sum[:8])
	return disc
}

// AccountMeta describes one Solana instruction account entry.
type AccountMeta struct {
	Pubkey     string
	IsSigner   bool
	IsWritable bool
}

// Instruction is an unsigned Solana instruction ready for transaction assembly.
type Instruction struct {
	ProgramID string
	Accounts  []AccountMeta
	Data      []byte
}

// PayIntentParams holds the inputs needed to build a tsix_payments::pay_intent instruction.
type PayIntentParams struct {
	Config            Config
	IntentID          [16]byte
	MerchantAuthority string
	Payer             string
	Source            string
	Destination       string
	Reference         string
}

// BuildPayIntentInstruction constructs the canonical Anchor pay_intent
// instruction matching programs/tsix_payments/src/lib.rs PayIntent accounts.
func BuildPayIntentInstruction(p PayIntentParams) (Instruction, error) {
	if err := p.Config.Validate(); err != nil {
		return Instruction{}, err
	}
	for name, addr := range map[string]string{
		"payer":       p.Payer,
		"source":      p.Source,
		"destination": p.Destination,
		"reference":   p.Reference,
	} {
		if _, err := DecodePubkey(addr); err != nil {
			return Instruction{}, fmt.Errorf("%s: %w", name, err)
		}
	}
	if p.Source == p.Destination || p.Source == p.Config.Treasury || p.Destination == p.Config.Treasury {
		return Instruction{}, ErrAliasedAccounts
	}
	merchantPDA, _, err := DeriveMerchantPDA(p.Config.ProgramID, p.MerchantAuthority)
	if err != nil {
		return Instruction{}, err
	}
	intentPDA, _, err := DeriveIntentPDA(p.Config.ProgramID, merchantPDA, p.IntentID)
	if err != nil {
		return Instruction{}, err
	}
	eventAuthority, _, err := DeriveEventAuthorityPDA(p.Config.ProgramID)
	if err != nil {
		return Instruction{}, err
	}
	disc := PayIntentDiscriminator()
	return Instruction{
		ProgramID: p.Config.ProgramID,
		Data:      disc[:],
		Accounts: []AccountMeta{
			{Pubkey: p.Payer, IsSigner: true, IsWritable: false},
			{Pubkey: p.Config.ConfigAddress, IsSigner: false, IsWritable: false},
			{Pubkey: merchantPDA, IsSigner: false, IsWritable: false},
			{Pubkey: intentPDA, IsSigner: false, IsWritable: true},
			{Pubkey: p.Config.Mint, IsSigner: false, IsWritable: false},
			{Pubkey: p.Reference, IsSigner: false, IsWritable: false},
			{Pubkey: p.Source, IsSigner: false, IsWritable: true},
			{Pubkey: p.Destination, IsSigner: false, IsWritable: true},
			{Pubkey: p.Config.Treasury, IsSigner: false, IsWritable: true},
			{Pubkey: TokenProgramID, IsSigner: false, IsWritable: false},
			{Pubkey: eventAuthority, IsSigner: false, IsWritable: false},
			{Pubkey: p.Config.ProgramID, IsSigner: false, IsWritable: false},
		},
	}, nil
}

// FormatBaseUnitsDecimal converts integer base units into a canonical decimal
// string without using floating-point arithmetic.
func FormatBaseUnitsDecimal(amount uint64, decimals uint8) string {
	digits := strconv.FormatUint(amount, 10)
	if decimals == 0 {
		return digits
	}
	d := int(decimals)
	if len(digits) <= d {
		frac := strings.Repeat("0", d-len(digits)) + digits
		frac = strings.TrimRight(frac, "0")
		if frac == "" {
			return "0"
		}
		return "0." + frac
	}
	whole := digits[:len(digits)-d]
	frac := strings.TrimRight(digits[len(digits)-d:], "0")
	if frac == "" {
		return whole
	}
	return whole + "." + frac
}

// SolanaPayRequest describes a Solana Pay transfer request URL.
type SolanaPayRequest struct {
	Recipient string
	Amount    uint64
	Decimals  uint8
	Mint      string
	Reference string
	Label     string
	Message   string
	Memo      string
}

// BuildSolanaPayURL builds a canonical Solana Pay transfer request URL
// using exact integer-derived decimal formatting.
func BuildSolanaPayURL(req SolanaPayRequest) (string, error) {
	if req.Amount == 0 {
		return "", errors.New("solana pay amount must be positive")
	}
	if _, err := DecodePubkey(req.Recipient); err != nil {
		return "", fmt.Errorf("recipient: %w", err)
	}
	if _, err := DecodePubkey(req.Mint); err != nil {
		return "", fmt.Errorf("mint: %w", err)
	}
	if _, err := DecodePubkey(req.Reference); err != nil {
		return "", fmt.Errorf("reference: %w", err)
	}
	params := url.Values{}
	params.Set("amount", FormatBaseUnitsDecimal(req.Amount, req.Decimals))
	params.Set("spl-token", req.Mint)
	params.Set("reference", req.Reference)
	if req.Label != "" {
		params.Set("label", req.Label)
	}
	if req.Message != "" {
		params.Set("message", req.Message)
	}
	if req.Memo != "" {
		params.Set("memo", req.Memo)
	}
	return "solana:" + req.Recipient + "?" + params.Encode(), nil
}

// DirectRoute contains the derived direct-rail routing details for an intent.
type DirectRoute struct {
	Rail          string
	ProgramID     string
	ConfigAddress string
	MerchantPDA   string
	IntentPDA     string
	Reference     string
	Mint          string
	Destination   string
	Treasury      string
	Split         FeeSplit
	SolanaPayURL  string
}

// BuildDirectRoute derives the canonical tsix_payments direct route and Solana
// Pay discovery request for a payment intent.
func BuildDirectRoute(cfg Config, intentID [16]byte, merchantAuthority, destination, mint string, gross uint64, purpose string) (DirectRoute, error) {
	if err := cfg.Validate(); err != nil {
		return DirectRoute{}, err
	}
	if mint != cfg.Mint {
		return DirectRoute{}, fmt.Errorf("%w: mint %q does not match settlement config mint %q", ErrInvalidSettlement, mint, cfg.Mint)
	}
	if _, err := DecodePubkey(destination); err != nil {
		return DirectRoute{}, fmt.Errorf("destination: %w", err)
	}
	if destination == cfg.Treasury {
		return DirectRoute{}, ErrAliasedAccounts
	}
	split, err := ComputeFeeSplit(gross, cfg.FeeBps)
	if err != nil {
		return DirectRoute{}, err
	}
	merchantPDA, _, err := DeriveMerchantPDA(cfg.ProgramID, merchantAuthority)
	if err != nil {
		return DirectRoute{}, err
	}
	intentPDA, _, err := DeriveIntentPDA(cfg.ProgramID, merchantPDA, intentID)
	if err != nil {
		return DirectRoute{}, err
	}
	ref := DeriveReferenceKey(intentID)
	payURL, err := BuildSolanaPayURL(SolanaPayRequest{
		Recipient: destination,
		Amount:    gross,
		Decimals:  cfg.Decimals,
		Mint:      mint,
		Reference: ref,
		Message:   purpose,
	})
	if err != nil {
		return DirectRoute{}, err
	}
	return DirectRoute{
		Rail:          DirectRail,
		ProgramID:     cfg.ProgramID,
		ConfigAddress: cfg.ConfigAddress,
		MerchantPDA:   merchantPDA,
		IntentPDA:     intentPDA,
		Reference:     ref,
		Mint:          mint,
		Destination:   destination,
		Treasury:      cfg.Treasury,
		Split:         split,
		SolanaPayURL:  payURL,
	}, nil
}

// ExpectedSettlement describes the terms Payments Core expects an on-chain
// settlement event to satisfy before advancing intent state.
type ExpectedSettlement struct {
	IntentID          [16]byte
	MerchantAuthority string
	Network           string
	Mint              string
	Destination       string
	Gross             uint64
	ExpiresAt         time.Time
}

// ChainEvidence represents an observed on-chain payment event (for example from
// chain-indexer or RPC verification).
type ChainEvidence struct {
	Network        string
	Commitment     string
	Signature      string
	ProgramID      string
	IntentPDA      string
	MerchantPDA    string
	Mint           string
	Destination    string
	Treasury       string
	Reference      string
	MerchantAmount uint64
	TreasuryAmount uint64
	ExecutedAt     time.Time
}

// VerifiedSettlement is the validated direct-rail settlement result.
type VerifiedSettlement struct {
	Commitment  string
	Signature   string
	IntentPDA   string
	MerchantPDA string
	Reference   string
	Split       FeeSplit
	ExecutedAt  time.Time
}

// VerifyEvidence validates chain evidence against the settlement config and
// expected intent terms per ADR 0040.
func VerifyEvidence(cfg Config, expected ExpectedSettlement, ev ChainEvidence) (VerifiedSettlement, error) {
	if err := cfg.Validate(); err != nil {
		return VerifiedSettlement{}, err
	}
	if ev.Commitment != "confirmed" && ev.Commitment != "finalized" {
		return VerifiedSettlement{}, fmt.Errorf("%w: commitment %q must be confirmed or finalized", ErrInvalidSettlement, ev.Commitment)
	}
	if _, err := DecodeSignature(ev.Signature); err != nil {
		return VerifiedSettlement{}, fmt.Errorf("%w: signature: %v", ErrInvalidSettlement, err)
	}
	if ev.Network != expected.Network {
		return VerifiedSettlement{}, fmt.Errorf("%w: network %q != %q", ErrInvalidSettlement, ev.Network, expected.Network)
	}
	expectedRef := DeriveReferenceKey(expected.IntentID)
	// Per ADR 0040: a plain SPL transfer carrying the intent's reference cannot
	// settle a program intent and stays unresolved for reconciliation.
	if ev.ProgramID != cfg.ProgramID {
		if ev.Reference == expectedRef {
			return VerifiedSettlement{}, fmt.Errorf("%w: program %q invoked with intent reference %q", ErrUnresolvedMovement, ev.ProgramID, ev.Reference)
		}
		return VerifiedSettlement{}, fmt.Errorf("%w: program %q != %q", ErrInvalidSettlement, ev.ProgramID, cfg.ProgramID)
	}
	merchantPDA, _, err := DeriveMerchantPDA(cfg.ProgramID, expected.MerchantAuthority)
	if err != nil {
		return VerifiedSettlement{}, err
	}
	intentPDA, _, err := DeriveIntentPDA(cfg.ProgramID, merchantPDA, expected.IntentID)
	if err != nil {
		return VerifiedSettlement{}, err
	}
	if ev.MerchantPDA != merchantPDA {
		return VerifiedSettlement{}, fmt.Errorf("%w: merchant PDA %q != %q", ErrInvalidSettlement, ev.MerchantPDA, merchantPDA)
	}
	if ev.IntentPDA != intentPDA {
		return VerifiedSettlement{}, fmt.Errorf("%w: intent PDA %q != %q", ErrInvalidSettlement, ev.IntentPDA, intentPDA)
	}
	if ev.Reference != expectedRef {
		return VerifiedSettlement{}, fmt.Errorf("%w: reference %q != %q", ErrInvalidSettlement, ev.Reference, expectedRef)
	}
	if ev.Mint != expected.Mint || ev.Mint != cfg.Mint {
		return VerifiedSettlement{}, fmt.Errorf("%w: mint %q != %q", ErrInvalidSettlement, ev.Mint, expected.Mint)
	}
	if ev.Destination != expected.Destination {
		return VerifiedSettlement{}, fmt.Errorf("%w: destination %q != %q", ErrInvalidSettlement, ev.Destination, expected.Destination)
	}
	if ev.Treasury != cfg.Treasury {
		return VerifiedSettlement{}, fmt.Errorf("%w: treasury %q != %q", ErrInvalidSettlement, ev.Treasury, cfg.Treasury)
	}
	split, err := ComputeFeeSplit(expected.Gross, cfg.FeeBps)
	if err != nil {
		return VerifiedSettlement{}, err
	}
	if ev.MerchantAmount != split.Net || ev.TreasuryAmount != split.Fee {
		return VerifiedSettlement{}, fmt.Errorf("%w: split (%d, %d) != expected (%d, %d)",
			ErrInvalidSettlement, ev.MerchantAmount, ev.TreasuryAmount, split.Net, split.Fee)
	}
	if !ev.ExecutedAt.Before(expected.ExpiresAt) {
		return VerifiedSettlement{}, fmt.Errorf("%w: executed_at %s is not before expires_at %s",
			ErrInvalidSettlement, ev.ExecutedAt.UTC().Format(time.RFC3339Nano), expected.ExpiresAt.UTC().Format(time.RFC3339Nano))
	}
	return VerifiedSettlement{
		Commitment:  ev.Commitment,
		Signature:   ev.Signature,
		IntentPDA:   intentPDA,
		MerchantPDA: merchantPDA,
		Reference:   expectedRef,
		Split:       split,
		ExecutedAt:  ev.ExecutedAt,
	}, nil
}
