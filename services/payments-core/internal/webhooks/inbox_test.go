package webhooks

import (
	"bytes"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"net/http"
	"net/http/httptest"
	"strconv"
	"strings"
	"testing"
	"time"
)

func TestInboxRejectsModifiedAndExpiredDeliveries(t *testing.T) {
	key := bytes.Repeat([]byte{9}, 32)
	id := strings.Repeat("a", 64) + "-confirmed"
	body := []byte(`{"commitment":"confirmed","event":{"network":"solana-devnet","type":"payment_executed","version":1}}`)
	inbox := &Inbox{key: key}
	for _, test := range []struct {
		name string
		when time.Time
		sent []byte
	}{
		{"altered body", time.Now(), append(append([]byte{}, body...), ' ')},
		{"stale timestamp", time.Now().Add(-6 * time.Minute), body},
	} {
		t.Run(test.name, func(t *testing.T) {
			timestamp := strconv.FormatInt(test.when.Unix(), 10)
			mac := hmac.New(sha256.New, key)
			mac.Write([]byte(id + "." + timestamp + "."))
			mac.Write(body)
			signature := "v1," + base64.StdEncoding.EncodeToString(mac.Sum(nil))
			if !validSignature(key, id, timestamp, signature, body) || !validDeliveryBody(id, body) {
				t.Fatal("valid fixture was rejected")
			}
			req := httptest.NewRequest(http.MethodPost, "/internal/chain-events", bytes.NewReader(test.sent))
			req.Header.Set("Webhook-Id", id)
			req.Header.Set("Webhook-Timestamp", timestamp)
			req.Header.Set("Webhook-Signature", signature)
			res := httptest.NewRecorder()
			inbox.ServeHTTP(res, req)
			if res.Code != http.StatusUnauthorized {
				t.Fatalf("got status %d, want %d", res.Code, http.StatusUnauthorized)
			}
		})
	}
}
