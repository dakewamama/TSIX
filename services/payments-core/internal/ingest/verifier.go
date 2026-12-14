package ingest

import (
	"context"
	"crypto/hmac"
	"crypto/sha256"
	"encoding/base64"
	"errors"
	"io"
	"net/http"
	"strconv"
	"strings"
	"time"

	"github.com/dakewamama/TSIX/services/payments-core/internal/intents"
	"github.com/dakewamama/TSIX/services/payments-core/internal/settlement"
	"github.com/dakewamama/TSIX/services/payments-core/internal/webhooks"
)

const (
	maxEventBody   = 64 << 10
	defaultMaxSkew = 5 * time.Minute
)

// DeliveryProcessor ingests a validated chain delivery.
type DeliveryProcessor interface {
	ProcessDelivery(context.Context, Delivery) (Result, error)
}

// HandlerOption customizes an HTTP ingest Handler.
type HandlerOption func(*Handler)

// WithClock overrides the clock used for Standard Webhooks timestamp checks.
func WithClock(clock func() time.Time) HandlerOption {
	return func(h *Handler) {
		if clock != nil {
			h.now = clock
		}
	}
}

// WithMaxSkew overrides the allowed clock skew window for webhook timestamps.
func WithMaxSkew(d time.Duration) HandlerOption {
	return func(h *Handler) {
		if d > 0 {
			h.maxSkew = d
		}
	}
}

// Handler verifies Standard Webhooks v1 signed deliveries from chain-indexer
// and delegates valid events to a DeliveryProcessor.
type Handler struct {
	key       []byte
	processor DeliveryProcessor
	now       func() time.Time
	maxSkew   time.Duration
}

// NewHandler constructs a fail-closed HTTP handler for IX-02 chain deliveries.
func NewHandler(secret string, processor DeliveryProcessor, opts ...HandlerOption) (*Handler, error) {
	key, err := webhooks.DecodeSecret(secret)
	if err != nil {
		return nil, err
	}
	if processor == nil {
		return nil, errors.New("chain event processor is required")
	}
	h := &Handler{
		key:       key,
		processor: processor,
		now:       time.Now,
		maxSkew:   defaultMaxSkew,
	}
	for _, opt := range opts {
		opt(h)
	}
	return h, nil
}

// ServeHTTP verifies headers, timestamp skew, HMAC-SHA256 signature, and JSON
// payload before invoking the ingest processor.
func (h *Handler) ServeHTTP(w http.ResponseWriter, r *http.Request) {
	if r.Method != http.MethodPost {
		w.WriteHeader(http.StatusMethodNotAllowed)
		return
	}
	id := oneHeader(r.Header, "Webhook-Id")
	timestamp := oneHeader(r.Header, "Webhook-Timestamp")
	signatures := oneHeader(r.Header, "Webhook-Signature")

	seconds, err := strconv.ParseInt(timestamp, 10, 64)
	now := h.now().Unix()
	skew := int64(h.maxSkew / time.Second)
	if !deliveryIDPattern.MatchString(id) || err != nil || timestamp != strconv.FormatInt(seconds, 10) ||
		seconds < now-skew || seconds > now+skew || signatures == "" {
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

	if !VerifySignature(h.key, id, timestamp, signatures, body) {
		w.WriteHeader(http.StatusUnauthorized)
		return
	}

	delivery, err := ParseDelivery(id, body)
	if err != nil {
		w.WriteHeader(http.StatusUnprocessableEntity)
		return
	}

	_, err = h.processor.ProcessDelivery(r.Context(), delivery)
	switch {
	case err == nil:
		w.WriteHeader(http.StatusNoContent)
	case errors.Is(err, intents.ErrUnresolved):
		w.WriteHeader(http.StatusAccepted)
	case errors.Is(err, ErrMalformedPayload), errors.Is(err, settlement.ErrInvalidSettlement):
		w.WriteHeader(http.StatusUnprocessableEntity)
	case errors.Is(err, intents.ErrNotFound):
		w.WriteHeader(http.StatusNotFound)
	case errors.Is(err, ErrPayloadConflict),
		errors.Is(err, ErrBreakOpen),
		errors.Is(err, ErrAlreadyFinalized),
		errors.Is(err, intents.ErrInvalidTransition),
		errors.Is(err, intents.ErrSignatureReused):
		w.WriteHeader(http.StatusConflict)
	default:
		w.WriteHeader(http.StatusServiceUnavailable)
	}
}

// VerifySignature checks a Standard Webhooks v1 HMAC-SHA256 header against the
// raw request body. Multiple space-separated signatures are supported for key
// rotation.
func VerifySignature(key []byte, id, timestamp, signatures string, body []byte) bool {
	if len(key) < 24 || id == "" || timestamp == "" || signatures == "" {
		return false
	}
	mac := hmac.New(sha256.New, key)
	mac.Write([]byte(id + "." + timestamp + "."))
	mac.Write(body)
	expected := mac.Sum(nil)

	for _, entry := range strings.Fields(signatures) {
		encoded, ok := strings.CutPrefix(entry, "v1,")
		if !ok {
			continue
		}
		sig, err := base64.StdEncoding.DecodeString(encoded)
		if err == nil && hmac.Equal(sig, expected) {
			return true
		}
	}
	return false
}

func oneHeader(headers http.Header, name string) string {
	values := headers.Values(name)
	if len(values) != 1 {
		return ""
	}
	return values[0]
}
