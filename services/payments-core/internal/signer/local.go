package signer

import (
	"context"
	"crypto/ed25519"
	"fmt"
	"strings"
)

// LocalConfig configures LocalKeypairSigner for localnet or devnet development.
type LocalConfig struct {
	Network    string
	PrivateKey ed25519.PrivateKey
}

// LocalKeypairSigner signs Solana transactions in-process using an Ed25519
// keypair. It is restricted to localnet and devnet and refuses mainnet.
type LocalKeypairSigner struct {
	privateKey ed25519.PrivateKey
	pubkey     [32]byte
}

// NewLocalKeypairSigner constructs a LocalKeypairSigner after validating that
// the target network is not mainnet and the private key is a valid Ed25519 key.
func NewLocalKeypairSigner(cfg LocalConfig) (*LocalKeypairSigner, error) {
	network := strings.ToLower(strings.TrimSpace(cfg.Network))
	if network == "" {
		return nil, fmt.Errorf("%w: network is required", ErrInvalidConfig)
	}
	if strings.Contains(network, "mainnet") {
		return nil, fmt.Errorf("%w: local keypair signer is forbidden on network %q", ErrInvalidConfig, cfg.Network)
	}
	if network != "localnet" && network != "devnet" && network != "solana-localnet" && network != "solana-devnet" {
		return nil, fmt.Errorf("%w: local keypair signer only supports localnet or devnet, got %q", ErrInvalidConfig, cfg.Network)
	}
	if len(cfg.PrivateKey) != ed25519.PrivateKeySize {
		return nil, fmt.Errorf("%w: expected %d-byte ed25519 private key, got %d", ErrInvalidConfig, ed25519.PrivateKeySize, len(cfg.PrivateKey))
	}

	privCopy := make(ed25519.PrivateKey, ed25519.PrivateKeySize)
	copy(privCopy, cfg.PrivateKey)

	var pub [32]byte
	copy(pub[:], privCopy[ed25519.SeedSize:])

	return &LocalKeypairSigner{
		privateKey: privCopy,
		pubkey:     pub,
	}, nil
}

// PublicKey returns the 32-byte Ed25519 public key of this signer.
func (s *LocalKeypairSigner) PublicKey() [32]byte {
	return s.pubkey
}

// SignTransaction parses tx, signs the serialized message bytes with Ed25519,
// writes the signature into this signer's slot, and verifies the result.
func (s *LocalKeypairSigner) SignTransaction(ctx context.Context, tx []byte) (SignedTransaction, error) {
	if err := ctx.Err(); err != nil {
		return SignedTransaction{}, fmt.Errorf("%w: %v", ErrUnresolved, err)
	}

	parsed, err := parseSolanaTx(tx, s.pubkey)
	if err != nil {
		return SignedTransaction{}, err
	}

	sig := ed25519.Sign(s.privateKey, parsed.message)

	signed := make([]byte, len(tx))
	copy(signed, tx)
	copy(signed[parsed.sigStart:parsed.sigEnd], sig)

	return verifySignedTransaction(tx, signed, s.pubkey)
}
