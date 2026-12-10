package webhooks

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"strings"
	"time"
	"unicode/utf8"

	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/outbox"
	"github.com/jackc/pgx/v5"
	"github.com/jackc/pgx/v5/pgconn"
	"github.com/jackc/pgx/v5/pgtype"
)

var (
	ErrNotFound         = errors.New("webhook endpoint or delivery not found")
	ErrDuplicateKey     = errors.New("idempotency key already registered a webhook endpoint")
	ErrInvalidText      = errors.New("description must be at most 500 characters without NUL")
	ErrDeliveryPending  = errors.New("webhook delivery is still pending")
	ErrEndpointDisabled = errors.New("webhook endpoint is disabled")
	ErrReplayPending    = errors.New("a replay of this delivery is still pending")
)

// Tenant scopes every endpoint operation to one merchant and key mode.
type Tenant struct {
	MerchantID string
	KeyMode    string
}

type Endpoint struct {
	ID          string
	URL         string
	Description *string
	CreatedAt   time.Time
	DisabledAt  *time.Time
}

type Delivery = paymentsdb.ListWebhookDeliveriesRow

// Endpoints manages merchant webhook endpoints.
type Endpoints struct {
	box      *SecretBox
	resolver Resolver
}

func NewEndpoints(box *SecretBox, resolver Resolver) *Endpoints {
	return &Endpoints{box: box, resolver: resolver}
}

// Create registers an endpoint with a new random signing secret, stored only
// as ciphertext. It runs in the caller's idempotency transaction.
func (e *Endpoints) Create(ctx context.Context, tx pgx.Tx, tenant Tenant, idempotencyKey, rawURL string, description *string) (Endpoint, error) {
	normalized, err := CheckURL(ctx, e.resolver, rawURL)
	if err != nil {
		return Endpoint{}, err
	}
	var text pgtype.Text
	if description != nil {
		if utf8.RuneCountInString(*description) > 500 || strings.ContainsRune(*description, 0) {
			return Endpoint{}, ErrInvalidText
		}
		text = pgtype.Text{String: *description, Valid: true}
	}
	var random [16 + signingKeyBytes]byte
	if _, err := rand.Read(random[:]); err != nil {
		return Endpoint{}, errors.New("could not generate a webhook endpoint")
	}
	id := "we_" + hex.EncodeToString(random[:16])
	sealed, err := e.box.seal(id, random[16:])
	if err != nil {
		return Endpoint{}, err
	}
	row, err := paymentsdb.New(tx).CreateWebhookEndpoint(ctx, paymentsdb.CreateWebhookEndpointParams{
		EndpointID: id, MerchantID: tenant.MerchantID, KeyMode: tenant.KeyMode, Url: normalized,
		Description: text, SecretCiphertext: sealed, IdempotencyKey: idempotencyKey,
	})
	var pgErr *pgconn.PgError
	if errors.As(err, &pgErr) && pgErr.Code == "23505" && pgErr.ConstraintName == "endpoints_idempotency_key" {
		return Endpoint{}, ErrDuplicateKey
	}
	if err != nil {
		return Endpoint{}, fmt.Errorf("store webhook endpoint: %w", err)
	}
	return endpoint(paymentsdb.ListWebhookEndpointsRow(row)), nil
}

func (e *Endpoints) List(ctx context.Context, db paymentsdb.DBTX, tenant Tenant) ([]Endpoint, error) {
	rows, err := paymentsdb.New(db).ListWebhookEndpoints(ctx, paymentsdb.ListWebhookEndpointsParams{
		MerchantID: tenant.MerchantID, KeyMode: tenant.KeyMode,
	})
	if err != nil {
		return nil, err
	}
	endpoints := make([]Endpoint, 0, len(rows))
	for _, row := range rows {
		endpoints = append(endpoints, endpoint(row))
	}
	return endpoints, nil
}

// Secret decrypts the endpoint's whsec_ signing secret.
func (e *Endpoints) Secret(ctx context.Context, db paymentsdb.DBTX, tenant Tenant, endpointID string) (string, error) {
	sealed, err := paymentsdb.New(db).GetWebhookEndpointSecret(ctx, paymentsdb.GetWebhookEndpointSecretParams{
		EndpointID: endpointID, MerchantID: tenant.MerchantID, KeyMode: tenant.KeyMode,
	})
	if errors.Is(err, pgx.ErrNoRows) {
		return "", ErrNotFound
	}
	if err != nil {
		return "", err
	}
	key, err := e.box.open(endpointID, sealed)
	if err != nil {
		return "", err
	}
	return EncodeSecret(key), nil
}

// Disable stops new deliveries to the endpoint. Its pending deliveries fail
// without another attempt when their jobs next run.
func (e *Endpoints) Disable(ctx context.Context, db paymentsdb.DBTX, tenant Tenant, endpointID string) (Endpoint, error) {
	row, err := paymentsdb.New(db).DisableWebhookEndpoint(ctx, paymentsdb.DisableWebhookEndpointParams{
		EndpointID: endpointID, MerchantID: tenant.MerchantID, KeyMode: tenant.KeyMode,
	})
	if errors.Is(err, pgx.ErrNoRows) {
		return Endpoint{}, ErrNotFound
	}
	if err != nil {
		return Endpoint{}, err
	}
	return endpoint(paymentsdb.ListWebhookEndpointsRow(row)), nil
}

// Deliveries lists the endpoint's 100 most recent deliveries.
func (e *Endpoints) Deliveries(ctx context.Context, db paymentsdb.DBTX, tenant Tenant, endpointID string) ([]Delivery, error) {
	queries := paymentsdb.New(db)
	exists, err := queries.WebhookEndpointExists(ctx, paymentsdb.WebhookEndpointExistsParams{
		EndpointID: endpointID, MerchantID: tenant.MerchantID, KeyMode: tenant.KeyMode,
	})
	if err != nil {
		return nil, err
	}
	if !exists {
		return nil, ErrNotFound
	}
	return queries.ListWebhookDeliveries(ctx, paymentsdb.ListWebhookDeliveriesParams{
		EndpointID: endpointID, MerchantID: tenant.MerchantID, KeyMode: tenant.KeyMode,
	})
}

// Replay queues a completed delivery again with the same webhook-id and body.
// The replay is outside its aggregate's delivery chain and has its own retries.
// An event has at most one pending replay, so a repeated request with a new
// idempotency key does not send it twice.
func (e *Endpoints) Replay(ctx context.Context, tx pgx.Tx, jobs outbox.JobInserter, tenant Tenant, deliveryID int64) (Delivery, error) {
	queries := paymentsdb.New(tx)
	current, err := queries.GetWebhookDeliveryForReplay(ctx, paymentsdb.GetWebhookDeliveryForReplayParams{
		DeliveryID: deliveryID, MerchantID: tenant.MerchantID, KeyMode: tenant.KeyMode,
	})
	switch {
	case errors.Is(err, pgx.ErrNoRows):
		return Delivery{}, ErrNotFound
	case err != nil:
		return Delivery{}, err
	case current.DisabledAt.Valid:
		return Delivery{}, ErrEndpointDisabled
	case current.Status == "pending":
		return Delivery{}, ErrDeliveryPending
	}
	if err := queries.LockWebhookChain(ctx, paymentsdb.LockWebhookChainParams{
		EndpointID: current.EndpointID, AggregateType: current.AggregateType, AggregateID: current.AggregateID,
	}); err != nil {
		return Delivery{}, fmt.Errorf("lock webhook chain: %w", err)
	}
	pending, err := queries.PendingWebhookReplayExists(ctx, current.OriginalID)
	if err != nil {
		return Delivery{}, err
	}
	if pending {
		return Delivery{}, ErrReplayPending
	}
	row, err := queries.ReplayWebhookDelivery(ctx, deliveryID)
	if err != nil {
		return Delivery{}, fmt.Errorf("store webhook replay: %w", err)
	}
	if _, err := jobs.InsertTx(ctx, tx, DeliveryArgs{DeliveryID: row.DeliveryID}, nil); err != nil {
		return Delivery{}, fmt.Errorf("enqueue webhook replay: %w", err)
	}
	return Delivery(row), nil
}

func endpoint(row paymentsdb.ListWebhookEndpointsRow) Endpoint {
	result := Endpoint{ID: row.EndpointID, URL: row.Url, CreatedAt: row.CreatedAt.Time.UTC()}
	if row.Description.Valid {
		result.Description = &row.Description.String
	}
	if row.DisabledAt.Valid {
		disabled := row.DisabledAt.Time.UTC()
		result.DisabledAt = &disabled
	}
	return result
}
