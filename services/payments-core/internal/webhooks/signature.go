package webhooks

import (
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"errors"
	"strconv"
	"strings"
)

// signature is the Standard Webhooks v1 HMAC-SHA256 over "id.timestamp.body".
func signature(key []byte, id, timestamp string, body []byte) []byte {
	mac := hmac.New(sha256.New, key)
	mac.Write([]byte(id + "." + timestamp + "."))
	mac.Write(body)
	return mac.Sum(nil)
}

// Sign returns the webhook-signature header value for one delivery attempt.
func Sign(key []byte, id string, timestamp int64, body []byte) string {
	return "v1," + base64.StdEncoding.EncodeToString(signature(key, id, strconv.FormatInt(timestamp, 10), body))
}

// DecodeSecret returns the key bytes of a whsec_ secret.
func DecodeSecret(secret string) ([]byte, error) {
	encoded, ok := strings.CutPrefix(secret, "whsec_")
	key, err := base64.StdEncoding.DecodeString(encoded)
	if !ok || err != nil || len(key) < 24 {
		return nil, errors.New("invalid webhook signing secret")
	}
	return key, nil
}

// EncodeSecret formats key bytes as a whsec_ secret.
func EncodeSecret(key []byte) string {
	return "whsec_" + base64.StdEncoding.EncodeToString(key)
}
