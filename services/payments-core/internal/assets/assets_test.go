package assets

import (
	"encoding/json"
	"errors"
	"math"
	"testing"
)

func TestDefaultDevnetRegistry_CanonicalStablecoins(t *testing.T) {
	reg := DefaultDevnetRegistry()

	tests := []struct {
		name        string
		mint        string
		wantProgram string
		wantSymbol  string
		want2022    bool
	}{
		{
			name:        "devnet USDC (Circle)",
			mint:        DevnetUSDCMint,
			wantProgram: TokenProgramID,
			wantSymbol:  "USDC",
			want2022:    false,
		},
		{
			name:        "devnet settlement mint",
			mint:        DevnetSettlementMint,
			wantProgram: TokenProgramID,
			wantSymbol:  "USDC",
			want2022:    false,
		},
		{
			name:        "devnet USDT mirror (PP-04)",
			mint:        DevnetUSDTMirrorMint,
			wantProgram: TokenProgramID,
			wantSymbol:  "USDT",
			want2022:    false,
		},
		{
			name:        "devnet USDG mirror Token-2022 (PP-04)",
			mint:        DevnetUSDGMirrorMint,
			wantProgram: Token2022ProgramID,
			wantSymbol:  "USDG",
			want2022:    true,
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			got, err := reg.Lookup(tc.mint, NetworkDevnet)
			if err != nil {
				t.Fatalf("Lookup(%s, devnet) unexpected error: %v", tc.mint, err)
			}
			if got.Mint != tc.mint {
				t.Errorf("Mint = %q, want %q", got.Mint, tc.mint)
			}
			if got.Network != NetworkDevnet {
				t.Errorf("Network = %q, want %q", got.Network, NetworkDevnet)
			}
			if got.TokenProgram != tc.wantProgram {
				t.Errorf("TokenProgram = %q, want %q", got.TokenProgram, tc.wantProgram)
			}
			if got.Decimals != DefaultStablecoinDecimals {
				t.Errorf("Decimals = %d, want %d", got.Decimals, DefaultStablecoinDecimals)
			}
			if got.DisplaySymbol != tc.wantSymbol {
				t.Errorf("DisplaySymbol = %q, want %q", got.DisplaySymbol, tc.wantSymbol)
			}
			if got.IsToken2022() != tc.want2022 {
				t.Errorf("IsToken2022() = %v, want %v", got.IsToken2022(), tc.want2022)
			}
		})
	}

	listed, err := reg.List(NetworkDevnet)
	if err != nil {
		t.Fatalf("List(devnet) unexpected error: %v", err)
	}
	if len(listed) != 4 {
		t.Fatalf("List(devnet) returned %d assets, want 4", len(listed))
	}
}

func TestRegistry_LocalnetMirrorRegistrationAndIsolation(t *testing.T) {
	reg := DefaultDevnetRegistry()

	localUSDG := Asset{
		Mint:          DevnetUSDGMirrorMint,
		Network:       NetworkLocalnet,
		TokenProgram:  Token2022ProgramID,
		Decimals:      6,
		DisplaySymbol: "USDG",
	}
	if _, err := reg.Lookup(DevnetUSDGMirrorMint, NetworkLocalnet); !errors.Is(err, ErrAssetNotFound) {
		t.Fatalf("expected ErrAssetNotFound before registration, got %v", err)
	}
	if err := reg.Register(localUSDG); err != nil {
		t.Fatalf("Register localnet USDG failed: %v", err)
	}
	if err := reg.Register(localUSDG); !errors.Is(err, ErrAssetAlreadyExists) {
		t.Fatalf("expected ErrAssetAlreadyExists on duplicate registration, got %v", err)
	}

	got, err := reg.Lookup(DevnetUSDGMirrorMint, NetworkLocalnet)
	if err != nil {
		t.Fatalf("Lookup localnet USDG failed: %v", err)
	}
	if got.Network != NetworkLocalnet || !got.IsToken2022() {
		t.Fatalf("unexpected localnet asset: %+v", got)
	}
}

func TestSymbolOnlyAndInvalidMintRejection(t *testing.T) {
	reg := DefaultDevnetRegistry()

	symbols := []string{"USDC", "USDT", "USDG", "SOL", "usdc"}
	for _, sym := range symbols {
		t.Run("symbol_"+sym, func(t *testing.T) {
			if _, err := reg.Lookup(sym, NetworkDevnet); !errors.Is(err, ErrSymbolNotAllowed) {
				t.Errorf("Lookup(%q) error = %v, want ErrSymbolNotAllowed", sym, err)
			}
			err := reg.Register(Asset{
				Mint:         sym,
				Network:      NetworkDevnet,
				TokenProgram: TokenProgramID,
				Decimals:     6,
			})
			if !errors.Is(err, ErrSymbolNotAllowed) {
				t.Errorf("Register(%q) error = %v, want ErrSymbolNotAllowed", sym, err)
			}
			if _, err := NewMoney(1_000_000, sym, NetworkDevnet); !errors.Is(err, ErrSymbolNotAllowed) {
				t.Errorf("NewMoney(%q) error = %v, want ErrSymbolNotAllowed", sym, err)
			}
		})
	}

	invalidMints := []string{
		"",
		"not-a-valid-base58-pubkey-with-0-and-O-and-I-and-l",
		"1111111111111111111111111111111", // 31 bytes, not 32
	}
	for _, bad := range invalidMints {
		if _, err := reg.Lookup(bad, NetworkDevnet); !errors.Is(err, ErrInvalidMint) {
			t.Errorf("Lookup(%q) error = %v, want ErrInvalidMint", bad, err)
		}
	}
}

func TestMainnetRejection(t *testing.T) {
	reg := DefaultDevnetRegistry()
	networks := []struct {
		network string
		wantErr error
	}{
		{"mainnet", ErrMainnetForbidden},
		{"mainnet-beta", ErrMainnetForbidden},
		{"MAINNET", ErrMainnetForbidden},
		{"Mainnet-Beta", ErrMainnetForbidden},
		{"", ErrInvalidNetwork},
		{"testnet", ErrInvalidNetwork},
	}

	for _, tc := range networks {
		t.Run("network_"+tc.network, func(t *testing.T) {
			if _, err := reg.Lookup(DevnetUSDCMint, tc.network); !errors.Is(err, tc.wantErr) {
				t.Errorf("Lookup network %q error = %v, want %v", tc.network, err, tc.wantErr)
			}
			if _, err := NewMoney(100, DevnetUSDCMint, tc.network); !errors.Is(err, tc.wantErr) {
				t.Errorf("NewMoney network %q error = %v, want %v", tc.network, err, tc.wantErr)
			}
		})
	}
}

func TestValidateTransferChecked_ProgramAndDecimalParity(t *testing.T) {
	reg := DefaultDevnetRegistry()

	tests := []struct {
		name         string
		mint         string
		network      string
		tokenProgram string
		decimals     uint8
		amount       uint64
		wantErr      error
	}{
		{
			name:         "USDC valid SPL Token transfer",
			mint:         DevnetUSDCMint,
			network:      NetworkDevnet,
			tokenProgram: TokenProgramID,
			decimals:     6,
			amount:       1_000_000,
			wantErr:      nil,
		},
		{
			name:         "USDT valid SPL Token transfer",
			mint:         DevnetUSDTMirrorMint,
			network:      NetworkDevnet,
			tokenProgram: TokenProgramID,
			decimals:     6,
			amount:       2_500_000,
			wantErr:      nil,
		},
		{
			name:         "USDG valid Token-2022 transfer",
			mint:         DevnetUSDGMirrorMint,
			network:      NetworkDevnet,
			tokenProgram: Token2022ProgramID,
			decimals:     6,
			amount:       5_000_000,
			wantErr:      nil,
		},
		{
			name:         "USDC rejected with Token-2022 program",
			mint:         DevnetUSDCMint,
			network:      NetworkDevnet,
			tokenProgram: Token2022ProgramID,
			decimals:     6,
			amount:       1_000_000,
			wantErr:      ErrTokenProgramMismatch,
		},
		{
			name:         "USDT rejected with Token-2022 program",
			mint:         DevnetUSDTMirrorMint,
			network:      NetworkDevnet,
			tokenProgram: Token2022ProgramID,
			decimals:     6,
			amount:       1_000_000,
			wantErr:      ErrTokenProgramMismatch,
		},
		{
			name:         "USDG rejected with classic SPL Token program",
			mint:         DevnetUSDGMirrorMint,
			network:      NetworkDevnet,
			tokenProgram: TokenProgramID,
			decimals:     6,
			amount:       1_000_000,
			wantErr:      ErrTokenProgramMismatch,
		},
		{
			name:         "unknown token program rejected",
			mint:         DevnetUSDGMirrorMint,
			network:      NetworkDevnet,
			tokenProgram: "11111111111111111111111111111111",
			decimals:     6,
			amount:       1_000_000,
			wantErr:      ErrInvalidTokenProgram,
		},
		{
			name:         "TransferChecked decimals mismatch rejected (9 vs 6)",
			mint:         DevnetUSDGMirrorMint,
			network:      NetworkDevnet,
			tokenProgram: Token2022ProgramID,
			decimals:     9,
			amount:       1_000_000,
			wantErr:      ErrDecimalsMismatch,
		},
		{
			name:         "TransferChecked decimals mismatch rejected (0 vs 6)",
			mint:         DevnetUSDTMirrorMint,
			network:      NetworkDevnet,
			tokenProgram: TokenProgramID,
			decimals:     0,
			amount:       1_000_000,
			wantErr:      ErrDecimalsMismatch,
		},
		{
			name:         "zero amount rejected",
			mint:         DevnetUSDCMint,
			network:      NetworkDevnet,
			tokenProgram: TokenProgramID,
			decimals:     6,
			amount:       0,
			wantErr:      ErrInvalidAmount,
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			_, err := reg.ValidateTransferChecked(tc.mint, tc.network, tc.tokenProgram, tc.decimals, tc.amount)
			if tc.wantErr == nil {
				if err != nil {
					t.Fatalf("unexpected error: %v", err)
				}
				return
			}
			if !errors.Is(err, tc.wantErr) {
				t.Fatalf("error = %v, want %v", err, tc.wantErr)
			}
		})
	}
}

func TestValidateMintExtensions(t *testing.T) {
	reg := DefaultDevnetRegistry()

	usdc, err := reg.Lookup(DevnetUSDCMint, NetworkDevnet)
	if err != nil {
		t.Fatalf("lookup USDC: %v", err)
	}
	usdt, err := reg.Lookup(DevnetUSDTMirrorMint, NetworkDevnet)
	if err != nil {
		t.Fatalf("lookup USDT: %v", err)
	}
	usdg, err := reg.Lookup(DevnetUSDGMirrorMint, NetworkDevnet)
	if err != nil {
		t.Fatalf("lookup USDG: %v", err)
	}

	tests := []struct {
		name    string
		asset   Asset
		obs     MintObservation
		wantErr error
	}{
		{
			name:  "SPL Token USDC with no extensions passes",
			asset: usdc,
			obs: MintObservation{
				Mint:         usdc.Mint,
				TokenProgram: TokenProgramID,
				Decimals:     6,
			},
			wantErr: nil,
		},
		{
			name:  "SPL Token USDT with no extensions passes",
			asset: usdt,
			obs: MintObservation{
				Mint:         usdt.Mint,
				TokenProgram: TokenProgramID,
				Decimals:     6,
			},
			wantErr: nil,
		},
		{
			name:  "SPL Token USDT with unexpected extension fails closed",
			asset: usdt,
			obs: MintObservation{
				Mint:         usdt.Mint,
				TokenProgram: TokenProgramID,
				Decimals:     6,
				Extensions: []MintExtension{
					{Type: ExtMetadataPointer},
				},
			},
			wantErr: ErrUnsupportedExtension,
		},
		{
			name:  "Token-2022 USDG with safe metadata and immutable owner extensions passes",
			asset: usdg,
			obs: MintObservation{
				Mint:         usdg.Mint,
				TokenProgram: Token2022ProgramID,
				Decimals:     6,
				Extensions: []MintExtension{
					{Type: ExtMetadataPointer},
					{Type: ExtTokenMetadata},
					{Type: ExtImmutableOwner},
				},
			},
			wantErr: nil,
		},
		{
			name:  "Token-2022 USDG with zero-fee TransferFeeConfig passes",
			asset: usdg,
			obs: MintObservation{
				Mint:         usdg.Mint,
				TokenProgram: Token2022ProgramID,
				Decimals:     6,
				Extensions: []MintExtension{
					{Type: ExtMetadataPointer},
					{Type: ExtTokenMetadata},
					{Type: ExtTransferFeeConfig, TransferFeeBasisPoints: 0, MaximumFee: 0},
				},
			},
			wantErr: nil,
		},
		{
			name:  "Token-2022 TransferFeeConfig with non-zero basis points refused",
			asset: usdg,
			obs: MintObservation{
				Mint:         usdg.Mint,
				TokenProgram: Token2022ProgramID,
				Decimals:     6,
				Extensions: []MintExtension{
					{Type: ExtTransferFeeConfig, TransferFeeBasisPoints: 25, MaximumFee: 0},
				},
			},
			wantErr: ErrNonZeroTransferFee,
		},
		{
			name:  "Token-2022 TransferFeeConfig with non-zero max fee refused",
			asset: usdg,
			obs: MintObservation{
				Mint:         usdg.Mint,
				TokenProgram: Token2022ProgramID,
				Decimals:     6,
				Extensions: []MintExtension{
					{Type: ExtTransferFeeConfig, TransferFeeBasisPoints: 0, MaximumFee: 1000},
				},
			},
			wantErr: ErrHazardousExtension,
		},
		{
			name:  "Token-2022 PermanentDelegate refused",
			asset: usdg,
			obs: MintObservation{
				Mint:         usdg.Mint,
				TokenProgram: Token2022ProgramID,
				Decimals:     6,
				Extensions: []MintExtension{
					{Type: ExtMetadataPointer},
					{Type: ExtPermanentDelegate, Delegate: "8jKT7SNagJ84SbMA9e2VFzruG6kw6EXTh58HZomhzWRf"},
				},
			},
			wantErr: ErrHazardousExtension,
		},
		{
			name:  "Token-2022 TransferHook with program ID refused",
			asset: usdg,
			obs: MintObservation{
				Mint:         usdg.Mint,
				TokenProgram: Token2022ProgramID,
				Decimals:     6,
				Extensions: []MintExtension{
					{Type: ExtTransferHook, HookProgramID: "9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1"},
				},
			},
			wantErr: ErrHazardousExtension,
		},
		{
			name:  "Token-2022 TransferHook with empty program ID refused fail-closed",
			asset: usdg,
			obs: MintObservation{
				Mint:         usdg.Mint,
				TokenProgram: Token2022ProgramID,
				Decimals:     6,
				Extensions: []MintExtension{
					{Type: ExtTransferHook, HookProgramID: ""},
				},
			},
			wantErr: ErrHazardousExtension,
		},
		{
			name:  "Token-2022 ConfidentialTransferMint refused",
			asset: usdg,
			obs: MintObservation{
				Mint:         usdg.Mint,
				TokenProgram: Token2022ProgramID,
				Decimals:     6,
				Extensions: []MintExtension{
					{Type: ExtConfidentialTransferMint, AutoApproveNewAccounts: false},
				},
			},
			wantErr: ErrHazardousExtension,
		},
		{
			name:  "Token-2022 unknown extension fails closed",
			asset: usdg,
			obs: MintObservation{
				Mint:         usdg.Mint,
				TokenProgram: Token2022ProgramID,
				Decimals:     6,
				Extensions: []MintExtension{
					{Type: ExtensionType("futureUnknownExtension")},
				},
			},
			wantErr: ErrUnsupportedExtension,
		},
		{
			name:  "Token-2022 NonTransferable extension fails closed",
			asset: usdg,
			obs: MintObservation{
				Mint:         usdg.Mint,
				TokenProgram: Token2022ProgramID,
				Decimals:     6,
				Extensions: []MintExtension{
					{Type: ExtNonTransferable},
				},
			},
			wantErr: ErrUnsupportedExtension,
		},
		{
			name:  "token program parity mismatch refused",
			asset: usdg,
			obs: MintObservation{
				Mint:         usdg.Mint,
				TokenProgram: TokenProgramID,
				Decimals:     6,
			},
			wantErr: ErrTokenProgramMismatch,
		},
		{
			name:  "TransferChecked decimals parity mismatch refused",
			asset: usdg,
			obs: MintObservation{
				Mint:         usdg.Mint,
				TokenProgram: Token2022ProgramID,
				Decimals:     8,
			},
			wantErr: ErrDecimalsMismatch,
		},
		{
			name:  "mint address mismatch refused",
			asset: usdg,
			obs: MintObservation{
				Mint:         usdt.Mint,
				TokenProgram: Token2022ProgramID,
				Decimals:     6,
			},
			wantErr: ErrInvalidMint,
		},
	}

	for _, tc := range tests {
		t.Run(tc.name, func(t *testing.T) {
			err := ValidateMintExtensions(tc.asset, tc.obs)
			if tc.wantErr == nil {
				if err != nil {
					t.Fatalf("unexpected error: %v", err)
				}
				return
			}
			if !errors.Is(err, tc.wantErr) {
				t.Fatalf("error = %v, want %v", err, tc.wantErr)
			}
		})
	}
}

func TestMoney_ValidationArithmeticAndJSON(t *testing.T) {
	reg := DefaultDevnetRegistry()

	a, err := NewMoney(1_500_000, DevnetUSDGMirrorMint, NetworkDevnet)
	if err != nil {
		t.Fatalf("NewMoney valid: %v", err)
	}
	asset, err := a.ValidateAgainst(reg)
	if err != nil {
		t.Fatalf("ValidateAgainst registered USDG: %v", err)
	}
	if !asset.IsToken2022() {
		t.Fatalf("expected Token-2022 asset for USDG")
	}

	b, err := NewMoney(500_000, DevnetUSDGMirrorMint, NetworkDevnet)
	if err != nil {
		t.Fatalf("NewMoney b: %v", err)
	}
	sum, err := a.Add(b)
	if err != nil || sum.Amount != 2_000_000 {
		t.Fatalf("Add = (%+v, %v), want 2000000", sum, err)
	}
	diff, err := a.Sub(b)
	if err != nil || diff.Amount != 1_000_000 {
		t.Fatalf("Sub = (%+v, %v), want 1000000", diff, err)
	}
	if _, err := b.Sub(a); !errors.Is(err, ErrUnderflow) {
		t.Fatalf("expected ErrUnderflow, got %v", err)
	}

	maxMoney, err := NewMoney(math.MaxUint64, DevnetUSDGMirrorMint, NetworkDevnet)
	if err != nil {
		t.Fatalf("NewMoney max: %v", err)
	}
	if _, err := maxMoney.Add(b); !errors.Is(err, ErrOverflow) {
		t.Fatalf("expected ErrOverflow, got %v", err)
	}

	otherMint, err := NewMoney(500_000, DevnetUSDTMirrorMint, NetworkDevnet)
	if err != nil {
		t.Fatalf("NewMoney USDT: %v", err)
	}
	if _, err := a.Add(otherMint); !errors.Is(err, ErrAssetMismatch) {
		t.Fatalf("expected ErrAssetMismatch on cross-mint Add, got %v", err)
	}
	if _, err := a.Sub(otherMint); !errors.Is(err, ErrAssetMismatch) {
		t.Fatalf("expected ErrAssetMismatch on cross-mint Sub, got %v", err)
	}

	encoded, err := json.Marshal(a)
	if err != nil {
		t.Fatalf("MarshalJSON: %v", err)
	}
	wantJSON := `{"amount":"1500000","mint":"CJ8iji2oDGxKyGEtC6i4J3zDXVKQGidPJQQ1KwDowXX9","network":"devnet"}`
	if string(encoded) != wantJSON {
		t.Fatalf("MarshalJSON = %s, want %s", string(encoded), wantJSON)
	}

	var decoded Money
	if err := json.Unmarshal(encoded, &decoded); err != nil {
		t.Fatalf("UnmarshalJSON valid: %v", err)
	}
	if decoded != a {
		t.Fatalf("UnmarshalJSON = %+v, want %+v", decoded, a)
	}

	badPayloads := []struct {
		name    string
		payload string
		wantErr error
	}{
		{
			name:    "float JSON number rejected",
			payload: `{"amount":1.25,"mint":"CJ8iji2oDGxKyGEtC6i4J3zDXVKQGidPJQQ1KwDowXX9","network":"devnet"}`,
			wantErr: ErrFloatNotAllowed,
		},
		{
			name:    "float JSON string rejected",
			payload: `{"amount":"1.25","mint":"CJ8iji2oDGxKyGEtC6i4J3zDXVKQGidPJQQ1KwDowXX9","network":"devnet"}`,
			wantErr: ErrFloatNotAllowed,
		},
		{
			name:    "scientific notation rejected",
			payload: `{"amount":"1e6","mint":"CJ8iji2oDGxKyGEtC6i4J3zDXVKQGidPJQQ1KwDowXX9","network":"devnet"}`,
			wantErr: ErrFloatNotAllowed,
		},
		{
			name:    "zero amount rejected",
			payload: `{"amount":"0","mint":"CJ8iji2oDGxKyGEtC6i4J3zDXVKQGidPJQQ1KwDowXX9","network":"devnet"}`,
			wantErr: ErrInvalidAmount,
		},
		{
			name:    "negative amount rejected",
			payload: `{"amount":"-100","mint":"CJ8iji2oDGxKyGEtC6i4J3zDXVKQGidPJQQ1KwDowXX9","network":"devnet"}`,
			wantErr: ErrInvalidAmount,
		},
		{
			name:    "mainnet rejected in JSON",
			payload: `{"amount":"1000","mint":"CJ8iji2oDGxKyGEtC6i4J3zDXVKQGidPJQQ1KwDowXX9","network":"mainnet"}`,
			wantErr: ErrMainnetForbidden,
		},
		{
			name:    "symbol-only mint rejected in JSON",
			payload: `{"amount":"1000","mint":"USDG","network":"devnet"}`,
			wantErr: ErrSymbolNotAllowed,
		},
	}

	for _, tc := range badPayloads {
		t.Run(tc.name, func(t *testing.T) {
			var m Money
			err := json.Unmarshal([]byte(tc.payload), &m)
			if !errors.Is(err, tc.wantErr) {
				t.Fatalf("UnmarshalJSON(%s) error = %v, want %v", tc.payload, err, tc.wantErr)
			}
		})
	}
}
