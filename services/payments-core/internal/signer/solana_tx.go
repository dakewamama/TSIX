package signer

import (
	"bytes"
	"crypto/ed25519"
	"fmt"

	"github.com/dakewamama/TSIX/services/payments-core/internal/settlement"
)

const (
	solanaSigSize    = 64
	solanaPubkeySize = 32
	solanaHashSize   = 32
)

type parsedTx struct {
	slot      int
	sigStart  int
	sigEnd    int
	msgOffset int
	message   []byte
}

// parseSolanaTx parses a serialized Solana wire transaction (legacy or v0),
// validates its structural header and signature table, and locates the exact
// signature slot for signerPubkey.
func parseSolanaTx(tx []byte, signerPubkey [32]byte) (parsedTx, error) {
	if len(tx) == 0 {
		return parsedTx{}, fmt.Errorf("%w: empty transaction", ErrInvalidTransaction)
	}

	numSigs, sigsOffset, err := decodeCompactU16(tx, 0)
	if err != nil {
		return parsedTx{}, fmt.Errorf("%w: signature count: %v", ErrInvalidTransaction, err)
	}
	if numSigs == 0 {
		return parsedTx{}, fmt.Errorf("%w: transaction has zero signature slots", ErrInvalidTransaction)
	}

	sigsBytes := numSigs * solanaSigSize
	msgOffset := sigsOffset + sigsBytes
	if msgOffset >= len(tx) {
		return parsedTx{}, fmt.Errorf("%w: truncated signature array", ErrInvalidTransaction)
	}

	msg := tx[msgOffset:]
	cursor := 0
	if msg[0]&0x80 != 0 {
		version := msg[0] & 0x7f
		if version != 0 {
			return parsedTx{}, fmt.Errorf("%w: unsupported message version %d", ErrInvalidTransaction, version)
		}
		cursor = 1
	}

	if cursor+3 > len(msg) {
		return parsedTx{}, fmt.Errorf("%w: truncated message header", ErrInvalidTransaction)
	}
	numRequiredSignatures := int(msg[cursor])
	cursor += 3

	if numRequiredSignatures == 0 {
		return parsedTx{}, fmt.Errorf("%w: message requires zero signatures", ErrInvalidTransaction)
	}
	if numRequiredSignatures != numSigs {
		return parsedTx{}, fmt.Errorf("%w: signature slot count %d does not match required signatures %d", ErrInvalidTransaction, numSigs, numRequiredSignatures)
	}

	numStaticKeys, next, err := decodeCompactU16(msg, cursor)
	if err != nil {
		return parsedTx{}, fmt.Errorf("%w: static account key count: %v", ErrInvalidTransaction, err)
	}
	cursor = next

	if numStaticKeys < numRequiredSignatures {
		return parsedTx{}, fmt.Errorf("%w: static key count %d is less than required signatures %d", ErrInvalidTransaction, numStaticKeys, numRequiredSignatures)
	}

	keysEnd := cursor + numStaticKeys*solanaPubkeySize
	if keysEnd+solanaHashSize >= len(msg) {
		return parsedTx{}, fmt.Errorf("%w: truncated static account keys or recent blockhash", ErrInvalidTransaction)
	}

	slot := -1
	for i := 0; i < numRequiredSignatures; i++ {
		keyStart := cursor + i*solanaPubkeySize
		if bytes.Equal(msg[keyStart:keyStart+solanaPubkeySize], signerPubkey[:]) {
			slot = i
			break
		}
	}
	if slot < 0 {
		return parsedTx{}, fmt.Errorf("%w: signer pubkey %s not found in required static signer keys", ErrInvalidTransaction, settlement.EncodePubkey(signerPubkey))
	}

	sigStart := sigsOffset + slot*solanaSigSize
	return parsedTx{
		slot:      slot,
		sigStart:  sigStart,
		sigEnd:    sigStart + solanaSigSize,
		msgOffset: msgOffset,
		message:   msg,
	}, nil
}

// verifySignedTransaction verifies that signedTx preserves every byte of
// unsignedTx outside the signer's 64-byte signature slot and contains a valid
// Ed25519 signature over the transaction message bytes.
func verifySignedTransaction(unsignedTx, signedTx []byte, signerPubkey [32]byte) (SignedTransaction, error) {
	parsed, err := parseSolanaTx(unsignedTx, signerPubkey)
	if err != nil {
		return SignedTransaction{}, err
	}

	if len(signedTx) != len(unsignedTx) {
		return SignedTransaction{}, fmt.Errorf("%w: signed transaction length %d does not match unsigned length %d", ErrInvalidResponse, len(signedTx), len(unsignedTx))
	}
	if !bytes.Equal(unsignedTx[:parsed.sigStart], signedTx[:parsed.sigStart]) ||
		!bytes.Equal(unsignedTx[parsed.sigEnd:], signedTx[parsed.sigEnd:]) {
		return SignedTransaction{}, fmt.Errorf("%w: signed transaction modified bytes outside signer slot %d", ErrInvalidResponse, parsed.slot)
	}

	var sig [64]byte
	copy(sig[:], signedTx[parsed.sigStart:parsed.sigEnd])
	if !ed25519.Verify(ed25519.PublicKey(signerPubkey[:]), parsed.message, sig[:]) {
		return SignedTransaction{}, fmt.Errorf("%w: invalid ed25519 signature in slot %d", ErrInvalidResponse, parsed.slot)
	}

	rawCopy := make([]byte, len(signedTx))
	copy(rawCopy, signedTx)

	return SignedTransaction{
		Raw:             rawCopy,
		Signature:       sig,
		SignatureBase58: settlement.EncodeBase58(sig[:]),
		Slot:            parsed.slot,
	}, nil
}

// decodeCompactU16 decodes a canonical Solana compact-u16 integer starting at offset.
func decodeCompactU16(data []byte, offset int) (int, int, error) {
	if offset >= len(data) {
		return 0, offset, fmt.Errorf("unexpected EOF at offset %d", offset)
	}
	b0 := data[offset]
	if b0 < 0x80 {
		return int(b0), offset + 1, nil
	}
	if offset+1 >= len(data) {
		return 0, offset, fmt.Errorf("truncated 2-byte compact-u16 at offset %d", offset)
	}
	b1 := data[offset+1]
	if b1 < 0x80 {
		if b1 == 0 {
			return 0, offset, fmt.Errorf("non-canonical 2-byte compact-u16")
		}
		val := int(b0&0x7f) | (int(b1) << 7)
		return val, offset + 2, nil
	}
	if offset+2 >= len(data) {
		return 0, offset, fmt.Errorf("truncated 3-byte compact-u16 at offset %d", offset)
	}
	b2 := data[offset+2]
	if b2 == 0 || b2 > 0x03 {
		return 0, offset, fmt.Errorf("invalid 3-byte compact-u16 high byte 0x%02x", b2)
	}
	val := int(b0&0x7f) | (int(b1&0x7f) << 7) | (int(b2) << 14)
	return val, offset + 3, nil
}
