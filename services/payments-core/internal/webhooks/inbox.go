package webhooks

import (
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"regexp"
	"strconv"
	"strings"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/db/migrations"
	"github.com/jackc/pgx/v5/pgxpool"
)

const maxEventBody = 64 << 10

var deliveryID = regexp.MustCompile(`^[a-f0-9]{64}-(confirmed|finalized)$`)

type Inbox struct {
	db  *pgxpool.Pool
	key []byte
}

func OpenInbox(ctx context.Context, databaseURL, secret string) (*Inbox, error) {
	encoded, ok := strings.CutPrefix(secret, "whsec_")
	key, err := base64.StdEncoding.DecodeString(encoded)
	if !ok || err != nil || len(key) < 24 {
		return nil, errors.New("invalid Payments Core chain event secret")
	}
	if databaseURL == "" {
		return nil, errors.New("the Payments Core database is required for chain events")
	}
	db, err := pgxpool.New(ctx, databaseURL)
	if err != nil {
		return nil, errors.New("could not configure the Payments Core database")
	}
	if err := ensureInbox(ctx, db); err != nil {
		db.Close()
		return nil, errors.New("could not prepare the Payments Core event inbox")
	}
	return &Inbox{db: db, key: key}, nil
}

func ensureInbox(ctx context.Context, db *pgxpool.Pool) error {
	tx, err := db.Begin(ctx)
	if err != nil {
		return fmt.Errorf("begin inbox migration: %w", err)
	}
	defer tx.Rollback(ctx)
	if _, err := tx.Exec(ctx, "SELECT pg_advisory_xact_lock(74246191)"); err != nil {
		return fmt.Errorf("lock inbox migration: %w", err)
	}
	if _, err := tx.Exec(ctx, migrations.ChainEventInbox); err != nil {
		return fmt.Errorf("apply inbox migration: %w", err)
	}
	return tx.Commit(ctx)
}

func (i *Inbox) Close() {
	i.db.Close()
}

func (i *Inbox) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	id, timestamp, signatures := oneHeader(r.Header, "Webhook-Id"),
		oneHeader(r.Header, "Webhook-Timestamp"), oneHeader(r.Header, "Webhook-Signature")
	seconds, err := strconv.ParseInt(timestamp, 10, 64)
	now := time.Now().Unix()
	if !deliveryID.MatchString(id) || err != nil || timestamp != strconv.FormatInt(seconds, 10) ||
		seconds < now-300 || seconds > now+300 || signatures == "" {
		w.WriteHeader(http.StatusUnauthorized)
		return
	}
	body, err := io.ReadAll(http.MaxBytesReader(w, r.Body, maxEventBody))
	if err != nil {
		var tooLarge *http.MaxBytesError
		if errors.As(err, &tooLarge) {
			w.WriteHeader(http.StatusRequestEntityTooLarge)
		} else {
			w.WriteHeader(http.StatusBadRequest)
		}
		return
	}
	if !validSignature(i.key, id, timestamp, signatures, body) {
		w.WriteHeader(http.StatusUnauthorized)
		return
	}
	if !validDeliveryBody(id, body) {
		w.WriteHeader(http.StatusUnprocessableEntity)
		return
	}
	tag, err := i.db.Exec(r.Context(),
		"INSERT INTO payments_webhooks.chain_event_inbox (delivery_id, body) VALUES ($1, $2) ON CONFLICT DO NOTHING",
		id, body)
	if err != nil {
		w.WriteHeader(http.StatusServiceUnavailable)
		return
	}
	if tag.RowsAffected() == 0 {
		var matches bool
		err = i.db.QueryRow(r.Context(),
			"SELECT body = $2 FROM payments_webhooks.chain_event_inbox WHERE delivery_id = $1", id, body).Scan(&matches)
		if err != nil {
			w.WriteHeader(http.StatusServiceUnavailable)
			return
		}
		if !matches {
			w.WriteHeader(http.StatusConflict)
			return
		}
	}
	w.WriteHeader(http.StatusNoContent)
}

func oneHeader(headers http.Header, name string) string {
	values := headers.Values(name)
	if len(values) != 1 {
		return ""
	}
	return values[0]
}

func validSignature(key []byte, id, timestamp, signatures string, body []byte) bool {
	mac := hmac.New(sha256.New, key)
	mac.Write([]byte(id + "." + timestamp + "."))
	mac.Write(body)
	expected := mac.Sum(nil)
	for _, entry := range strings.Fields(signatures) {
		encoded, ok := strings.CutPrefix(entry, "v1,")
		if ok {
			sig, err := base64.StdEncoding.DecodeString(encoded)
			if err == nil && hmac.Equal(sig, expected) {
				return true
			}
		}
	}
	return false
}

func validDeliveryBody(id string, body []byte) bool {
	var delivery struct {
		Commitment string `json:"commitment"`
		Event      struct {
			Network string `json:"network"`
			Type    string `json:"type"`
			Version int    `json:"version"`
		} `json:"event"`
	}
	if json.Unmarshal(body, &delivery) != nil {
		return false
	}
	return (delivery.Commitment == "confirmed" || delivery.Commitment == "finalized") &&
		strings.HasSuffix(id, "-"+delivery.Commitment) &&
		delivery.Event.Version == 1 &&
		(delivery.Event.Network == "solana-localnet" || delivery.Event.Network == "solana-devnet") &&
		(delivery.Event.Type == "agent_registered" || delivery.Event.Type == "payment_executed")
}
