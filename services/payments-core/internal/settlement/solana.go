// Package settlement implements the direct Solana settlement rail for payment
// intents using the tsix_payments program (ADR 0040) and Solana Pay requests.
package settlement

import (
	"crypto/sha256"
	"encoding/json"
	"errors"
	"fmt"
	"math/big"
	"os"
	"strings"
)

const (
	// DevnetProgramID is the deployed tsix_payments program on Solana devnet.
	DevnetProgramID = "9vXtMjXBXRQBktYQcE2AqeDNSifwc1eMqtFBUdoJ5xS1"
	// DevnetConfigAddress is the canonical ["config"] PDA for DevnetProgramID.
	DevnetConfigAddress = "GQKVqCVQdF6Xew7RaCjg1aig2sNYg4XdANmtNDv5Y7HF"
	// DevnetMint is the allowlisted SPL token mint configured on devnet.
	DevnetMint = "7vCfh4uS6pr8G5GmoMJ7XXFAhk2KdebGtuJ17pEPSpJ3"
	// DevnetTreasury is the fee treasury token account configured on devnet.
	DevnetTreasury = "Ge7y1BboTNdGLi65WU3ZAtvkaLCw9wHbzHPDBM4HgmZu"
	// DevnetTreasuryOwner is the owner of DevnetTreasury.
	DevnetTreasuryOwner = "HsG2hE1rPJCtjkPwrSG1kG45up16GmKnUgBiurnNpmYy"
	// DevnetDecimals is the decimal precision of DevnetMint.
	DevnetDecimals uint8 = 6
	// DevnetFeeBps is the protocol fee in basis points configured on devnet.
	DevnetFeeBps uint16 = 25

	TokenProgramID  = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA"
	SystemProgramID = "11111111111111111111111111111111"

	bpsScale   uint64 = 10_000
	maxSeedLen        = 32
	maxSeeds          = 16
)

const base58Alphabet = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz"

var (
	base58Index [256]int8
	edP         *big.Int
	edD         *big.Int
	edExp       *big.Int
	bigOne      = big.NewInt(1)
	bigZero     = big.NewInt(0)
	pdaMarker   = []byte("ProgramDerivedAddress")
)

func init() {
	for i := range base58Index {
		base58Index[i] = -1
	}
	for i := 0; i < len(base58Alphabet); i++ {
		base58Index[base58Alphabet[i]] = int8(i)
	}
	// p = 2^255 - 19
	edP = new(big.Int).Sub(new(big.Int).Lsh(bigOne, 255), big.NewInt(19))
	// d = -121665 / 121666 mod p
	num := new(big.Int).Mod(big.NewInt(-121665), edP)
	den := new(big.Int).ModInverse(big.NewInt(121666), edP)
	edD = new(big.Int).Mod(new(big.Int).Mul(num, den), edP)
	// (p - 1) / 2 for Euler's criterion quadratic residue test.
	edExp = new(big.Int).Rsh(new(big.Int).Sub(edP, bigOne), 1)
}

// Config mirrors deploy/<cluster>/settlement.json for the tsix_payments rail.
type Config struct {
	Cluster       string `json:"cluster"`
	ProgramID     string `json:"programId"`
	ConfigAddress string `json:"configAddress"`
	Mint          string `json:"mint"`
	Decimals      uint8  `json:"decimals"`
	Treasury      string `json:"treasury"`
	TreasuryOwner string `json:"treasuryOwner"`
	FeeBps        uint16 `json:"feeBps"`
}

// DevnetConfig returns the canonical devnet tsix_payments settlement config.
func DevnetConfig() Config {
	return Config{
		Cluster:       "devnet",
		ProgramID:     DevnetProgramID,
		ConfigAddress: DevnetConfigAddress,
		Mint:          DevnetMint,
		Decimals:      DevnetDecimals,
		Treasury:      DevnetTreasury,
		TreasuryOwner: DevnetTreasuryOwner,
		FeeBps:        DevnetFeeBps,
	}
}

// LoadConfig reads and validates a settlement deployment record JSON file.
func LoadConfig(path string) (Config, error) {
	raw, err := os.ReadFile(path)
	if err != nil {
		return Config{}, fmt.Errorf("read settlement config: %w", err)
	}
	var cfg Config
	if err := json.Unmarshal(raw, &cfg); err != nil {
		return Config{}, fmt.Errorf("parse settlement config: %w", err)
	}
	if err := cfg.Validate(); err != nil {
		return Config{}, err
	}
	return cfg, nil
}

// Validate checks that the settlement config uses a non-mainnet cluster,
// valid Solana addresses, a canonical config PDA, and feeBps < 10000.
func (c Config) Validate() error {
	if c.Cluster != "devnet" && c.Cluster != "localnet" {
		return fmt.Errorf("settlement cluster %q must be devnet or localnet", c.Cluster)
	}
	if _, err := DecodePubkey(c.ProgramID); err != nil {
		return fmt.Errorf("settlement programId: %w", err)
	}
	if _, err := DecodePubkey(c.Mint); err != nil {
		return fmt.Errorf("settlement mint: %w", err)
	}
	if _, err := DecodePubkey(c.Treasury); err != nil {
		return fmt.Errorf("settlement treasury: %w", err)
	}
	if _, err := DecodePubkey(c.TreasuryOwner); err != nil {
		return fmt.Errorf("settlement treasuryOwner: %w", err)
	}
	if uint64(c.FeeBps) >= bpsScale {
		return fmt.Errorf("settlement feeBps %d must be less than %d", c.FeeBps, bpsScale)
	}
	derived, _, err := DeriveConfigPDA(c.ProgramID)
	if err != nil {
		return fmt.Errorf("derive settlement config PDA: %w", err)
	}
	if c.ConfigAddress != derived {
		return fmt.Errorf("settlement configAddress %q does not match derived PDA %q", c.ConfigAddress, derived)
	}
	return nil
}

// DecodeBase58 decodes a canonical Base58 string into raw bytes.
func DecodeBase58(s string) ([]byte, error) {
	if s == "" {
		return nil, errors.New("empty base58 string")
	}
	zeros := 0
	for zeros < len(s) && s[zeros] == '1' {
		zeros++
	}
	// Upper bound on decoded size: len(s) * log(58)/log(256) + 1.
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

// EncodeBase58 encodes raw bytes into canonical Base58.
func EncodeBase58(input []byte) string {
	if len(input) == 0 {
		return ""
	}
	zeros := 0
	for zeros < len(input) && input[zeros] == 0 {
		zeros++
	}
	size := len(input)*138/100 + 1
	buf := make([]byte, size)
	for i := zeros; i < len(input); i++ {
		carry := int(input[i])
		for j := size - 1; j >= 0; j-- {
			carry += 256 * int(buf[j])
			buf[j] = byte(carry % 58)
			carry /= 58
		}
	}
	start := 0
	for start < size && buf[start] == 0 {
		start++
	}
	var out strings.Builder
	out.Grow(zeros + (size - start))
	for i := 0; i < zeros; i++ {
		out.WriteByte('1')
	}
	for i := start; i < size; i++ {
		out.WriteByte(base58Alphabet[buf[i]])
	}
	return out.String()
}

// DecodePubkey parses a Base58 Solana public key into 32 bytes.
func DecodePubkey(s string) ([32]byte, error) {
	var pk [32]byte
	raw, err := DecodeBase58(s)
	if err != nil {
		return pk, err
	}
	if len(raw) != 32 {
		return pk, fmt.Errorf("expected 32-byte pubkey, got %d bytes", len(raw))
	}
	copy(pk[:], raw)
	return pk, nil
}

// EncodePubkey encodes a 32-byte Solana public key to Base58.
func EncodePubkey(pk [32]byte) string {
	return EncodeBase58(pk[:])
}

// DecodeSignature parses a Base58 Solana transaction signature into 64 bytes.
func DecodeSignature(s string) ([64]byte, error) {
	var sig [64]byte
	raw, err := DecodeBase58(s)
	if err != nil {
		return sig, err
	}
	if len(raw) != 64 {
		return sig, fmt.Errorf("expected 64-byte signature, got %d bytes", len(raw))
	}
	copy(sig[:], raw)
	return sig, nil
}

// isOnCurve reports whether b is a valid compressed Edwards25519 point.
// Solana's Pubkey::create_program_address rejects any hash that lies on the curve.
func isOnCurve(b [32]byte) bool {
	// Edwards25519 compressed point: little-endian y in bits 0..254, sign bit in bit 255.
	var le [32]byte
	copy(le[:], b[:])
	signBit := le[31] >> 7
	le[31] &^= 0x80

	// Convert little-endian bytes to big-endian for big.Int.
	var be [32]byte
	for i := 0; i < 32; i++ {
		be[i] = le[31-i]
	}
	y := new(big.Int).SetBytes(be[:])
	if y.Cmp(edP) >= 0 {
		return false
	}
	// x^2 = (y^2 - 1) / (d*y^2 + 1) mod p
	y2 := new(big.Int).Mul(y, y)
	y2.Mod(y2, edP)

	u := new(big.Int).Sub(y2, bigOne)
	u.Mod(u, edP)

	v := new(big.Int).Mul(edD, y2)
	v.Add(v, bigOne)
	v.Mod(v, edP)

	vInv := new(big.Int).ModInverse(v, edP)
	if vInv == nil {
		return false
	}
	x2 := new(big.Int).Mul(u, vInv)
	x2.Mod(x2, edP)

	if x2.Sign() == 0 {
		// x = 0 is valid only when signBit == 0 in strict RFC 8032 / curve25519-dalek.
		return signBit == 0
	}
	// Euler's criterion: x^2 is a quadratic residue mod p iff (x^2)^((p-1)/2) == 1 mod p.
	legendre := new(big.Int).Exp(x2, edExp, edP)
	return legendre.Cmp(bigOne) == 0
}

// FindProgramAddress derives a canonical Solana Program Derived Address matching
// Pubkey::find_program_address.
func FindProgramAddress(seeds [][]byte, programID [32]byte) ([32]byte, uint8, error) {
	if len(seeds) > maxSeeds {
		return [32]byte{}, 0, errors.New("too many PDA seeds")
	}
	for i, s := range seeds {
		if len(s) > maxSeedLen {
			return [32]byte{}, 0, fmt.Errorf("PDA seed %d exceeds %d bytes", i, maxSeedLen)
		}
	}
	for bump := 255; bump >= 0; bump-- {
		h := sha256.New()
		for _, s := range seeds {
			h.Write(s)
		}
		h.Write([]byte{byte(bump)})
		h.Write(programID[:])
		h.Write(pdaMarker)
		var candidate [32]byte
		copy(candidate[:], h.Sum(nil))
		if !isOnCurve(candidate) {
			return candidate, uint8(bump), nil
		}
	}
	return [32]byte{}, 0, errors.New("could not find off-curve program derived address")
}
