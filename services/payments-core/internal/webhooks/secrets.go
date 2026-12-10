package webhooks

import (
	"crypto/aes"
	"crypto/cipher"
	"crypto/rand"
	"encoding/base64"
	"errors"
)

const signingKeyBytes = 32

// SecretBox encrypts endpoint signing secrets at rest with AES-256-GCM. The
// endpoint ID is the associated data, so a ciphertext copied to another
// endpoint row does not decrypt.
type SecretBox struct {
	aead cipher.AEAD
}

// NewSecretBox takes the base64 encoding of a 32 byte key.
func NewSecretBox(encoded string) (*SecretBox, error) {
	key, err := base64.StdEncoding.Strict().DecodeString(encoded)
	if err != nil || len(key) != 32 {
		return nil, errors.New("the webhook encryption key must be 32 bytes in base64")
	}
	block, err := aes.NewCipher(key)
	if err != nil {
		return nil, errors.New("could not configure webhook secret encryption")
	}
	aead, err := cipher.NewGCM(block)
	if err != nil {
		return nil, errors.New("could not configure webhook secret encryption")
	}
	return &SecretBox{aead: aead}, nil
}

func (b *SecretBox) seal(endpointID string, key []byte) ([]byte, error) {
	nonce := make([]byte, b.aead.NonceSize(), b.aead.NonceSize()+len(key)+b.aead.Overhead())
	if _, err := rand.Read(nonce); err != nil {
		return nil, errors.New("could not generate a webhook secret nonce")
	}
	return b.aead.Seal(nonce, nonce, key, []byte(endpointID)), nil
}

func (b *SecretBox) open(endpointID string, sealed []byte) ([]byte, error) {
	size := b.aead.NonceSize()
	if len(sealed) < size {
		return nil, errors.New("webhook secret ciphertext is truncated")
	}
	key, err := b.aead.Open(nil, sealed[:size], sealed[size:], []byte(endpointID))
	if err != nil || len(key) != signingKeyBytes {
		return nil, errors.New("could not decrypt the webhook signing secret")
	}
	return key, nil
}
