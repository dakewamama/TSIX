package merchants

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/base64"
	"encoding/hex"
	"errors"
	"regexp"
	"slices"
	"strings"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/jackc/pgx/v5"
)

const (
	IntentsRead   = "intents:read"
	IntentsWrite  = "intents:write"
	WebhooksRead  = "webhooks:read"
	WebhooksWrite = "webhooks:write"
)

var (
	ErrUnauthorized = errors.New("invalid merchant credential")
	ErrForbidden    = errors.New("merchant credential lacks the required scope")
	merchantID      = regexp.MustCompile(`^[a-z0-9][a-z0-9_-]{0,63}$`)
	keyID           = regexp.MustCompile(`^[0-9a-f]{32}$`)
)

type Principal struct {
	MerchantID string
	KeyID      string
	Mode       string
}

type principalContextKey struct{}

func WithPrincipal(ctx context.Context, principal Principal) context.Context {
	return context.WithValue(ctx, principalContextKey{}, principal)
}

func FromContext(ctx context.Context) (Principal, bool) {
	principal, ok := ctx.Value(principalContextKey{}).(Principal)
	return principal, ok
}

type Keys struct {
	queries *paymentsdb.Queries
}

func NewKeys(db paymentsdb.DBTX) Keys {
	return Keys{queries: paymentsdb.New(db)}
}

func ValidMode(mode string) bool {
	return mode == "test" || mode == "live"
}

func (k Keys) CreateMerchant(ctx context.Context, id string) error {
	if !merchantID.MatchString(id) {
		return errors.New("invalid merchant ID")
	}
	if err := k.queries.CreateMerchant(ctx, id); err != nil {
		return errors.New("could not create merchant")
	}
	return nil
}

type IssuedKey struct {
	ID     string `json:"key_id"`
	Secret string `json:"api_key"`
}

func (k Keys) Issue(ctx context.Context, id, mode string, scopes []string) (IssuedKey, error) {
	if !merchantID.MatchString(id) || !ValidMode(mode) || !validScopes(scopes) {
		return IssuedKey{}, errors.New("invalid merchant, key mode, or scopes")
	}
	var raw [32]byte
	if _, err := rand.Read(raw[:]); err != nil {
		return IssuedKey{}, errors.New("could not generate a merchant key")
	}
	secret := "sk_" + mode + "_" + base64.RawURLEncoding.EncodeToString(raw[:])
	digest := sha256.Sum256([]byte(secret))
	ref := hex.EncodeToString(digest[:16])
	rows, err := k.queries.IssueMerchantKey(ctx, paymentsdb.IssueMerchantKeyParams{
		MerchantID: id, KeyID: ref, KeyDigest: digest[:], KeyMode: mode, Scopes: scopes,
	})
	if err != nil {
		return IssuedKey{}, errors.New("could not store the merchant key")
	}
	if rows != 1 {
		return IssuedKey{}, errors.New("merchant does not exist")
	}
	return IssuedKey{ID: ref, Secret: secret}, nil
}

func (k Keys) Revoke(ctx context.Context, id, ref string) error {
	if !merchantID.MatchString(id) || !keyID.MatchString(ref) {
		return errors.New("invalid merchant or key ID")
	}
	rows, err := k.queries.RevokeMerchantKey(ctx, paymentsdb.RevokeMerchantKeyParams{MerchantID: id, KeyID: ref})
	if err != nil {
		return errors.New("could not revoke the merchant key")
	}
	if rows == 0 {
		return errors.New("merchant key does not exist")
	}
	return nil
}

func (k Keys) Authorize(ctx context.Context, mode, token, scope string) (Principal, error) {
	encoded, ok := strings.CutPrefix(token, "sk_"+mode+"_")
	if !ValidMode(mode) || !ok || len(encoded) != base64.RawURLEncoding.EncodedLen(32) {
		return Principal{}, ErrUnauthorized
	}
	if decoded, err := base64.RawURLEncoding.Strict().DecodeString(encoded); err != nil || len(decoded) != 32 {
		return Principal{}, ErrUnauthorized
	}
	if k.queries == nil {
		return Principal{}, errors.New("merchant authentication store is unavailable")
	}
	digest := sha256.Sum256([]byte(token))
	row, err := k.queries.FindActiveMerchantKey(ctx, paymentsdb.FindActiveMerchantKeyParams{
		KeyDigest: digest[:], KeyMode: mode,
	})
	if errors.Is(err, pgx.ErrNoRows) {
		return Principal{}, ErrUnauthorized
	}
	if err != nil {
		return Principal{}, errors.New("merchant authentication store is unavailable")
	}
	if !slices.Contains(row.Scopes, scope) {
		return Principal{}, ErrForbidden
	}
	return Principal{MerchantID: row.MerchantID, KeyID: row.KeyID, Mode: mode}, nil
}

func validScopes(scopes []string) bool {
	known := []string{IntentsRead, IntentsWrite, WebhooksRead, WebhooksWrite}
	if len(scopes) == 0 || len(scopes) > len(known) {
		return false
	}
	for i, scope := range scopes {
		if !slices.Contains(known, scope) || slices.Contains(scopes[:i], scope) {
			return false
		}
	}
	return true
}
