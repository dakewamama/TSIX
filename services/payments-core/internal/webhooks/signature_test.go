package webhooks

import (
	"bytes"
	"encoding/base64"
	"testing"
)

// The Standard Webhooks specification test vector, shared by its reference
// libraries. sdks/ts/test/webhook.test.js verifies the same values with the
// TS SDK helper.
const (
	specSecret    = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw"
	specID        = "msg_p5jXN8AQM9LWM0D4loKWxJek"
	specTimestamp = int64(1614265330)
	specBody      = `{"test": 2432232314}`
	specSignature = "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE="
)

func TestSignMatchesStandardWebhooksVector(t *testing.T) {
	key, err := DecodeSecret(specSecret)
	if err != nil {
		t.Fatal(err)
	}
	if got := Sign(key, specID, specTimestamp, []byte(specBody)); got != specSignature {
		t.Fatalf("signature %q, want %q", got, specSignature)
	}
	if !validSignature(key, specID, "1614265330", "v1,bad "+specSignature, []byte(specBody)) {
		t.Fatal("inbox verifier rejected the specification vector")
	}
	if validSignature(key, specID, "1614265331", specSignature, []byte(specBody)) {
		t.Fatal("inbox verifier accepted a changed timestamp")
	}
	if EncodeSecret(key) != specSecret {
		t.Fatal("secret encoding did not round trip")
	}
}

func TestDecodeSecretRejectsMalformedSecrets(t *testing.T) {
	for _, secret := range []string{"", "MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw", "whsec_!!!!", "whsec_" + base64.StdEncoding.EncodeToString(make([]byte, 23))} {
		if _, err := DecodeSecret(secret); err == nil {
			t.Fatalf("accepted %q", secret)
		}
	}
}

func TestSecretBoxBindsCiphertextToEndpoint(t *testing.T) {
	box, err := NewSecretBox(base64.StdEncoding.EncodeToString(bytes.Repeat([]byte{7}, 32)))
	if err != nil {
		t.Fatal(err)
	}
	key := bytes.Repeat([]byte{42}, signingKeyBytes)
	sealed, err := box.seal("we_00000000000000000000000000000001", key)
	if err != nil {
		t.Fatal(err)
	}
	if len(sealed) != 60 || bytes.Contains(sealed, key) {
		t.Fatalf("ciphertext has %d bytes or contains the key", len(sealed))
	}
	opened, err := box.open("we_00000000000000000000000000000001", sealed)
	if err != nil || !bytes.Equal(opened, key) {
		t.Fatalf("open: %v", err)
	}
	if _, err := box.open("we_00000000000000000000000000000002", sealed); err == nil {
		t.Fatal("ciphertext opened for another endpoint")
	}
	sealed[20] ^= 1
	if _, err := box.open("we_00000000000000000000000000000001", sealed); err == nil {
		t.Fatal("tampered ciphertext opened")
	}
	for _, encoded := range []string{"", "short", base64.StdEncoding.EncodeToString(make([]byte, 16))} {
		if _, err := NewSecretBox(encoded); err == nil {
			t.Fatalf("accepted encryption key %q", encoded)
		}
	}
}
