package settlement

import (
	"crypto/sha256"
	"errors"
	"net/url"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestDevnetConfigAndPDADerivation(t *testing.T) {
	cfg := DevnetConfig()
	if err := cfg.Validate(); err != nil {
		t.Fatalf("DevnetConfig().Validate() failed: %v", err)
	}
	derived, bump, err := DeriveConfigPDA(DevnetProgramID)
	if err != nil {
		t.Fatalf("DeriveConfigPDA: %v", err)
	}
	if derived != DevnetConfigAddress {
		t.Fatalf("DeriveConfigPDA(%s) = %s (bump %d), want %s", DevnetProgramID, derived, bump, DevnetConfigAddress)
	}
}

func TestLoadConfigFromRepoDeployRecord(t *testing.T) {
	path := filepath.Join("..", "..", "..", "..", "deploy", "devnet", "settlement.json")
	if _, err := os.Stat(path); err != nil {
		t.Skipf("deploy record not present at %s: %v", path, err)
	}
	cfg, err := LoadConfig(path)
	if err != nil {
		t.Fatalf("LoadConfig(%s): %v", path, err)
	}
	if cfg != DevnetConfig() {
		t.Fatalf("loaded config %+v != DevnetConfig() %+v", cfg, DevnetConfig())
	}
}

func TestConfigValidateRefusesMainnetAndBadFields(t *testing.T) {
	base := DevnetConfig()
	cases := []struct {
		name   string
		mutate func(*Config)
	}{
		{"mainnet rejected", func(c *Config) { c.Cluster = "mainnet-beta" }},
		{"bad program id", func(c *Config) { c.ProgramID = "not-base58-0OIl" }},
		{"wrong config address", func(c *Config) { c.ConfigAddress = DevnetMint }},
		{"fee >= 10000", func(c *Config) { c.FeeBps = 10000 }},
		{"bad mint", func(c *Config) { c.Mint = "USDC" }},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			cfg := base
			tc.mutate(&cfg)
			if err := cfg.Validate(); err == nil {
				t.Fatalf("expected validation error for %s", tc.name)
			}
		})
	}
}

func TestComputeFeeSplitExactIntegerMath(t *testing.T) {
	cases := []struct {
		name    string
		gross   uint64
		feeBps  uint16
		wantNet uint64
		wantFee uint64
		wantErr bool
	}{
		{"zero fee", 1_000_000, 0, 1_000_000, 0, false},
		{"25 bps on 1 USDC", 1_000_000, 25, 997_500, 2_500, false},
		{"rounds fee down", 101, 25, 101, 0, false},
		{"400 units at 25 bps", 400, 25, 399, 1, false},
		{"max u64 no overflow", ^uint64(0), 25, ^uint64(0) - 46116860184273879, 46116860184273879, false},
		{"zero gross refused", 0, 25, 0, 0, true},
		{"10000 bps refused", 1_000_000, 10_000, 0, 0, true},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			split, err := ComputeFeeSplit(tc.gross, tc.feeBps)
			if tc.wantErr {
				if err == nil {
					t.Fatalf("expected error, got %+v", split)
				}
				return
			}
			if err != nil {
				t.Fatalf("unexpected error: %v", err)
			}
			if split.Net != tc.wantNet || split.Fee != tc.wantFee || split.Net+split.Fee != tc.gross {
				t.Fatalf("got %+v, want net=%d fee=%d", split, tc.wantNet, tc.wantFee)
			}
		})
	}
}

func TestFormatBaseUnitsDecimalAndSolanaPayURL(t *testing.T) {
	for _, tc := range []struct {
		amount   uint64
		decimals uint8
		want     string
	}{
		{1_000_000, 6, "1"},
		{1_500_000, 6, "1.5"},
		{1, 6, "0.000001"},
		{12_345_678, 6, "12.345678"},
		{42, 0, "42"},
		{18446744073709551615, 6, "18446744073709.551615"},
	} {
		if got := FormatBaseUnitsDecimal(tc.amount, tc.decimals); got != tc.want {
			t.Fatalf("FormatBaseUnitsDecimal(%d, %d) = %q, want %q", tc.amount, tc.decimals, got, tc.want)
		}
	}

	var id [16]byte
	id[0], id[6], id[8] = 0x01, 0x70, 0x80
	ref := DeriveReferenceKey(id)
	rawURL, err := BuildSolanaPayURL(SolanaPayRequest{
		Recipient: "9UMvu1QW8Hqb45LFCu1PRvEWNND84goAeiXTuakBpCWZ",
		Amount:    1_500_000,
		Decimals:  6,
		Mint:      DevnetMint,
		Reference: ref,
		Message:   "invoice 42",
	})
	if err != nil {
		t.Fatalf("BuildSolanaPayURL: %v", err)
	}
	if !strings.HasPrefix(rawURL, "solana:9UMvu1QW8Hqb45LFCu1PRvEWNND84goAeiXTuakBpCWZ?") {
		t.Fatalf("unexpected prefix: %s", rawURL)
	}
	parsed, err := url.Parse(rawURL)
	if err != nil {
		t.Fatalf("parse URL: %v", err)
	}
	q := parsed.Query()
	if q.Get("amount") != "1.5" || q.Get("spl-token") != DevnetMint || q.Get("reference") != ref || q.Get("message") != "invoice 42" {
		t.Fatalf("unexpected query params: %v", q)
	}
}

func TestBuildPayIntentInstructionAndDirectRoute(t *testing.T) {
	cfg := DevnetConfig()
	var intentID [16]byte
	copy(intentID[:], []byte{0x01, 0x96, 0xc9, 0xb0, 0x00, 0x00, 0x70, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01})
	merchantAuthority := "HsG2hE1rPJCtjkPwrSG1kG45up16GmKnUgBiurnNpmYy"
	destination := "9UMvu1QW8Hqb45LFCu1PRvEWNND84goAeiXTuakBpCWZ"
	payer := "11111111111111111111111111111111"
	source := "So11111111111111111111111111111111111111112"

	route, err := BuildDirectRoute(cfg, intentID, merchantAuthority, destination, cfg.Mint, 1_000_000, "order-1")
	if err != nil {
		t.Fatalf("BuildDirectRoute: %v", err)
	}
	if route.Rail != DirectRail || route.ProgramID != DevnetProgramID || route.Split.Net != 997_500 || route.Split.Fee != 2_500 {
		t.Fatalf("unexpected route: %+v", route)
	}

	ix, err := BuildPayIntentInstruction(PayIntentParams{
		Config:            cfg,
		IntentID:          intentID,
		MerchantAuthority: merchantAuthority,
		Payer:             payer,
		Source:            source,
		Destination:       destination,
		Reference:         route.Reference,
	})
	if err != nil {
		t.Fatalf("BuildPayIntentInstruction: %v", err)
	}
	wantDisc := sha256.Sum256([]byte("global:pay_intent"))
	if len(ix.Data) != 8 || string(ix.Data) != string(wantDisc[:8]) {
		t.Fatalf("wrong pay_intent discriminator: %x", ix.Data)
	}
	if len(ix.Accounts) != 12 {
		t.Fatalf("expected 12 accounts (including event_cpi), got %d", len(ix.Accounts))
	}
	if !ix.Accounts[0].IsSigner || ix.Accounts[0].Pubkey != payer {
		t.Fatalf("account 0 must be payer signer: %+v", ix.Accounts[0])
	}
	if ix.Accounts[1].Pubkey != DevnetConfigAddress || ix.Accounts[2].Pubkey != route.MerchantPDA || ix.Accounts[3].Pubkey != route.IntentPDA || !ix.Accounts[3].IsWritable {
		t.Fatalf("unexpected PDA accounts: %+v", ix.Accounts[1:4])
	}
	if ix.Accounts[8].Pubkey != DevnetTreasury || !ix.Accounts[8].IsWritable {
		t.Fatalf("account 8 must be writable treasury: %+v", ix.Accounts[8])
	}
	if ix.Accounts[9].Pubkey != TokenProgramID || ix.Accounts[11].Pubkey != DevnetProgramID {
		t.Fatalf("unexpected token/program accounts: %+v", ix.Accounts[9:])
	}

	// Aliased accounts must be rejected.
	_, err = BuildPayIntentInstruction(PayIntentParams{
		Config:            cfg,
		IntentID:          intentID,
		MerchantAuthority: merchantAuthority,
		Payer:             payer,
		Source:            destination,
		Destination:       destination,
		Reference:         route.Reference,
	})
	if !errors.Is(err, ErrAliasedAccounts) {
		t.Fatalf("expected ErrAliasedAccounts, got %v", err)
	}
}

func TestVerifyEvidenceValidAndUnresolvedPlainTransfer(t *testing.T) {
	cfg := DevnetConfig()
	var intentID [16]byte
	copy(intentID[:], []byte{0x01, 0x96, 0xc9, 0xb0, 0x00, 0x00, 0x70, 0x00, 0x80, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x02})
	merchantAuthority := "HsG2hE1rPJCtjkPwrSG1kG45up16GmKnUgBiurnNpmYy"
	destination := "9UMvu1QW8Hqb45LFCu1PRvEWNND84goAeiXTuakBpCWZ"
	route, err := BuildDirectRoute(cfg, intentID, merchantAuthority, destination, cfg.Mint, 1_000_000, "order-2")
	if err != nil {
		t.Fatal(err)
	}
	now := time.Now().UTC()
	expected := ExpectedSettlement{
		IntentID:          intentID,
		MerchantAuthority: merchantAuthority,
		Network:           "solana-devnet",
		Mint:              cfg.Mint,
		Destination:       destination,
		Gross:             1_000_000,
		ExpiresAt:         now.Add(time.Hour),
	}
	validSig := EncodeBase58(make([]byte, 64))
	validEv := ChainEvidence{
		Network:        "solana-devnet",
		Commitment:     "finalized",
		Signature:      validSig,
		ProgramID:      cfg.ProgramID,
		IntentPDA:      route.IntentPDA,
		MerchantPDA:    route.MerchantPDA,
		Mint:           cfg.Mint,
		Destination:    destination,
		Treasury:       cfg.Treasury,
		Reference:      route.Reference,
		MerchantAmount: 997_500,
		TreasuryAmount: 2_500,
		ExecutedAt:     now,
	}

	verified, err := VerifyEvidence(cfg, expected, validEv)
	if err != nil {
		t.Fatalf("VerifyEvidence valid: %v", err)
	}
	if verified.Split.Net != 997_500 || verified.Split.Fee != 2_500 || verified.IntentPDA != route.IntentPDA {
		t.Fatalf("unexpected verified settlement: %+v", verified)
	}

	// Plain SPL token transfer carrying the intent reference must return ErrUnresolvedMovement.
	plainTransfer := validEv
	plainTransfer.ProgramID = TokenProgramID
	_, err = VerifyEvidence(cfg, expected, plainTransfer)
	if !errors.Is(err, ErrUnresolvedMovement) {
		t.Fatalf("plain transfer error = %v, want ErrUnresolvedMovement", err)
	}

	// Processed commitment is refused.
	processed := validEv
	processed.Commitment = "processed"
	if _, err := VerifyEvidence(cfg, expected, processed); !errors.Is(err, ErrInvalidSettlement) {
		t.Fatalf("processed commitment error = %v, want ErrInvalidSettlement", err)
	}

	// Expired execution is refused.
	expired := validEv
	expired.ExecutedAt = expected.ExpiresAt
	if _, err := VerifyEvidence(cfg, expected, expired); !errors.Is(err, ErrInvalidSettlement) {
		t.Fatalf("expired execution error = %v, want ErrInvalidSettlement", err)
	}

	// Wrong split is refused.
	wrongSplit := validEv
	wrongSplit.MerchantAmount = 1_000_000
	wrongSplit.TreasuryAmount = 0
	if _, err := VerifyEvidence(cfg, expected, wrongSplit); !errors.Is(err, ErrInvalidSettlement) {
		t.Fatalf("wrong split error = %v, want ErrInvalidSettlement", err)
	}
}
