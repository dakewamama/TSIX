// Package signer provides a unified Solana transaction signing interface
// supporting a dev/localnet Ed25519 keypair and Turnkey policy-enforced signing.
package signer

import (
	"context"
	"errors"
)

var (
	// ErrInvalidConfig indicates invalid or disallowed signer configuration.
	ErrInvalidConfig = errors.New("signer: invalid config")
	// ErrInvalidTransaction indicates a malformed Solana wire transaction or
	// one that does not require this signer's public key.
	ErrInvalidTransaction = errors.New("signer: invalid transaction")
	// ErrRejected indicates the signing request was denied (for example by a
	// Turnkey policy rejecting a foreign program or destination).
	ErrRejected = errors.New("signer: signing rejected")
	// ErrRequiresApproval indicates the signing request requires additional
	// consensus or human approval before it can complete.
	ErrRequiresApproval = errors.New("signer: signing requires approval")
	// ErrUnresolved indicates a timeout, network error, or ambiguous remote
	// state. Callers must treat the outcome as unresolved rather than failed.
	ErrUnresolved = errors.New("signer: signing outcome unresolved")
	// ErrInvalidResponse indicates the remote signer returned a malformed,
	// tampered, or cryptographically invalid signed transaction.
	ErrInvalidResponse = errors.New("signer: invalid signer response")
)

// SignedTransaction holds a verified signed Solana wire transaction and the
// signature produced by this signer.
type SignedTransaction struct {
	Raw             []byte
	Signature       [64]byte
	SignatureBase58 string
	Slot            int
	ActivityID      string
}

// Signer signs serialized Solana wire transactions for a single Ed25519 key.
type Signer interface {
	SignTransaction(ctx context.Context, tx []byte) (SignedTransaction, error)
	PublicKey() [32]byte
}
