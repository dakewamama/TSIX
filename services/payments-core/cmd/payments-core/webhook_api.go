package main

import (
	"context"
	"errors"
	"regexp"
	"strconv"

	"github.com/dakewamama/TSIX/services/payments-core/internal/gen"
	paymentsdb "github.com/dakewamama/TSIX/services/payments-core/internal/gen/sqlc"
	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
	"github.com/dakewamama/TSIX/services/payments-core/internal/webhooks"
	"github.com/jackc/pgx/v5"
)

var (
	webhooksUnavailable = gen.WebhooksUnavailableJSONResponse{
		Code:    "webhooks_unavailable",
		Message: "Webhook operations are unavailable in this deployment.",
	}
	webhookNotFound = gen.WebhookNotFoundJSONResponse{
		Code:    "webhook_not_found",
		Message: "The webhook endpoint or delivery was not found.",
	}
	endpointID = regexp.MustCompile(`^we_[0-9a-f]{32}$`)
	deliveryID = regexp.MustCompile(`^[1-9][0-9]{0,18}$`)
)

// webhookTenant returns the store and the caller's tenant, or false when
// webhook operations are not configured.
func (api publicAPI) webhookTenant(ctx context.Context) (*webhooks.Endpoints, webhooks.Tenant, bool, error) {
	if api.intents.webhooks == nil || api.intents.db == nil {
		return nil, webhooks.Tenant{}, false, nil
	}
	principal, ok := merchants.FromContext(ctx)
	if !ok {
		return nil, webhooks.Tenant{}, false, errors.New("missing merchant principal")
	}
	return api.intents.webhooks, webhooks.Tenant{MerchantID: principal.MerchantID, KeyMode: principal.Mode}, true, nil
}

func (api publicAPI) CreateWebhookEndpoint(ctx context.Context, request gen.CreateWebhookEndpointRequestObject) (gen.CreateWebhookEndpointResponseObject, error) {
	unavailable := gen.CreateWebhookEndpoint501JSONResponse{WebhooksUnavailableJSONResponse: webhooksUnavailable}
	store, tenant, ok, err := api.webhookTenant(ctx)
	if err != nil || !ok {
		return unavailable, err
	}
	tx, ok := ctx.Value(paymentTransactionKey{}).(pgx.Tx)
	if !ok {
		return unavailable, nil
	}
	endpoint, err := store.Create(ctx, tx, tenant, request.Params.IdempotencyKey, request.Body.Url, request.Body.Description)
	switch {
	case errors.Is(err, webhooks.ErrUnsafeURL):
		return gen.CreateWebhookEndpoint422JSONResponse{Code: "invalid_url", Message: "The URL must use https and resolve only to public addresses."}, nil
	case errors.Is(err, webhooks.ErrInvalidText):
		return gen.CreateWebhookEndpoint422JSONResponse{Code: "invalid_description", Message: "The description must be at most 500 characters without NUL."}, nil
	case errors.Is(err, webhooks.ErrDuplicateKey):
		return gen.CreateWebhookEndpoint422JSONResponse{Code: "idempotency_key_reused", Message: "The key already registered a webhook endpoint."}, nil
	case missingRelation(err):
		return unavailable, nil
	case err != nil:
		return nil, err
	}
	return gen.CreateWebhookEndpoint201JSONResponse(endpointResponse(endpoint)), nil
}

func (api publicAPI) ListWebhookEndpoints(ctx context.Context, _ gen.ListWebhookEndpointsRequestObject) (gen.ListWebhookEndpointsResponseObject, error) {
	unavailable := gen.ListWebhookEndpoints501JSONResponse{WebhooksUnavailableJSONResponse: webhooksUnavailable}
	store, tenant, ok, err := api.webhookTenant(ctx)
	if err != nil || !ok {
		return unavailable, err
	}
	endpoints, err := store.List(ctx, api.intents.db, tenant)
	if missingRelation(err) {
		return unavailable, nil
	}
	if err != nil {
		return nil, err
	}
	list := gen.ListWebhookEndpoints200JSONResponse{Data: make([]gen.WebhookEndpoint, 0, len(endpoints))}
	for _, endpoint := range endpoints {
		list.Data = append(list.Data, endpointResponse(endpoint))
	}
	return list, nil
}

func (api publicAPI) GetWebhookEndpointSecret(ctx context.Context, request gen.GetWebhookEndpointSecretRequestObject) (gen.GetWebhookEndpointSecretResponseObject, error) {
	unavailable := gen.GetWebhookEndpointSecret501JSONResponse{WebhooksUnavailableJSONResponse: webhooksUnavailable}
	store, tenant, ok, err := api.webhookTenant(ctx)
	if err != nil || !ok {
		return unavailable, err
	}
	notFound := gen.GetWebhookEndpointSecret404JSONResponse{WebhookNotFoundJSONResponse: webhookNotFound}
	if !endpointID.MatchString(request.EndpointId) {
		return notFound, nil
	}
	secret, err := store.Secret(ctx, api.intents.db, tenant, request.EndpointId)
	switch {
	case errors.Is(err, webhooks.ErrNotFound):
		return notFound, nil
	case missingRelation(err):
		return unavailable, nil
	case err != nil:
		return nil, err
	}
	return gen.GetWebhookEndpointSecret200JSONResponse{Secret: secret}, nil
}

func (api publicAPI) DisableWebhookEndpoint(ctx context.Context, request gen.DisableWebhookEndpointRequestObject) (gen.DisableWebhookEndpointResponseObject, error) {
	unavailable := gen.DisableWebhookEndpoint501JSONResponse{WebhooksUnavailableJSONResponse: webhooksUnavailable}
	store, tenant, ok, err := api.webhookTenant(ctx)
	if err != nil || !ok {
		return unavailable, err
	}
	tx, ok := ctx.Value(paymentTransactionKey{}).(pgx.Tx)
	if !ok {
		return unavailable, nil
	}
	notFound := gen.DisableWebhookEndpoint404JSONResponse{WebhookNotFoundJSONResponse: webhookNotFound}
	if !endpointID.MatchString(request.EndpointId) {
		return notFound, nil
	}
	endpoint, err := store.Disable(ctx, tx, tenant, request.EndpointId)
	switch {
	case errors.Is(err, webhooks.ErrNotFound):
		return notFound, nil
	case missingRelation(err):
		return unavailable, nil
	case err != nil:
		return nil, err
	}
	return gen.DisableWebhookEndpoint200JSONResponse(endpointResponse(endpoint)), nil
}

func (api publicAPI) ListWebhookDeliveries(ctx context.Context, request gen.ListWebhookDeliveriesRequestObject) (gen.ListWebhookDeliveriesResponseObject, error) {
	unavailable := gen.ListWebhookDeliveries501JSONResponse{WebhooksUnavailableJSONResponse: webhooksUnavailable}
	store, tenant, ok, err := api.webhookTenant(ctx)
	if err != nil || !ok {
		return unavailable, err
	}
	notFound := gen.ListWebhookDeliveries404JSONResponse{WebhookNotFoundJSONResponse: webhookNotFound}
	if !endpointID.MatchString(request.EndpointId) {
		return notFound, nil
	}
	deliveries, err := store.Deliveries(ctx, api.intents.db, tenant, request.EndpointId)
	switch {
	case errors.Is(err, webhooks.ErrNotFound):
		return notFound, nil
	case missingRelation(err):
		return unavailable, nil
	case err != nil:
		return nil, err
	}
	list := gen.ListWebhookDeliveries200JSONResponse{Data: make([]gen.WebhookDelivery, 0, len(deliveries))}
	for _, delivery := range deliveries {
		list.Data = append(list.Data, deliveryResponse(delivery))
	}
	return list, nil
}

func (api publicAPI) ReplayWebhookDelivery(ctx context.Context, request gen.ReplayWebhookDeliveryRequestObject) (gen.ReplayWebhookDeliveryResponseObject, error) {
	unavailable := gen.ReplayWebhookDelivery501JSONResponse{WebhooksUnavailableJSONResponse: webhooksUnavailable}
	store, tenant, ok, err := api.webhookTenant(ctx)
	if err != nil || !ok {
		return unavailable, err
	}
	tx, ok := ctx.Value(paymentTransactionKey{}).(pgx.Tx)
	if !ok || api.intents.jobs == nil {
		return unavailable, nil
	}
	notFound := gen.ReplayWebhookDelivery404JSONResponse{WebhookNotFoundJSONResponse: webhookNotFound}
	id, err := strconv.ParseInt(request.DeliveryId, 10, 64)
	if !deliveryID.MatchString(request.DeliveryId) || err != nil {
		return notFound, nil
	}
	delivery, err := store.Replay(ctx, tx, api.intents.jobs, tenant, id)
	switch {
	case errors.Is(err, webhooks.ErrNotFound):
		return notFound, nil
	case errors.Is(err, webhooks.ErrDeliveryPending):
		return gen.ReplayWebhookDelivery409JSONResponse{Code: "delivery_pending", Message: "The delivery is still pending."}, nil
	case errors.Is(err, webhooks.ErrReplayPending):
		return gen.ReplayWebhookDelivery409JSONResponse{Code: "replay_pending", Message: "A replay of this delivery is still pending."}, nil
	case errors.Is(err, webhooks.ErrEndpointDisabled):
		return gen.ReplayWebhookDelivery409JSONResponse{Code: "endpoint_disabled", Message: "The webhook endpoint is disabled."}, nil
	case missingRelation(err):
		return unavailable, nil
	case err != nil:
		return nil, err
	}
	return gen.ReplayWebhookDelivery202JSONResponse(deliveryResponse(delivery)), nil
}

func endpointResponse(endpoint webhooks.Endpoint) gen.WebhookEndpoint {
	status := gen.Enabled
	if endpoint.DisabledAt != nil {
		status = gen.Disabled
	}
	return gen.WebhookEndpoint{
		EndpointId: endpoint.ID, Url: endpoint.URL, Description: endpoint.Description,
		Status: status, CreatedAt: endpoint.CreatedAt, DisabledAt: endpoint.DisabledAt,
	}
}

func deliveryResponse(delivery paymentsdb.ListWebhookDeliveriesRow) gen.WebhookDelivery {
	response := gen.WebhookDelivery{
		DeliveryId: strconv.FormatInt(delivery.DeliveryID, 10), MessageId: delivery.MessageID,
		EventType: delivery.EventType, AggregateType: delivery.AggregateType, AggregateId: delivery.AggregateID,
		Sequence: int(delivery.Sequence), Status: gen.WebhookDeliveryStatus(delivery.Status),
		Attempts: int(delivery.Attempts), CreatedAt: delivery.CreatedAt.Time.UTC(),
	}
	if delivery.ReplayOf.Valid {
		replayOf := strconv.FormatInt(delivery.ReplayOf.Int64, 10)
		response.ReplayOf = &replayOf
	}
	if delivery.LastAttemptAt.Valid {
		at := delivery.LastAttemptAt.Time.UTC()
		response.LastAttemptAt = &at
	}
	if delivery.LastResponseStatus.Valid {
		status := int(delivery.LastResponseStatus.Int32)
		response.LastResponseStatus = &status
	}
	if delivery.CompletedAt.Valid {
		at := delivery.CompletedAt.Time.UTC()
		response.CompletedAt = &at
	}
	return response
}
