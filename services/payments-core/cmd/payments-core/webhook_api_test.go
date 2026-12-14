package main

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"net/http"
	"net/netip"
	"regexp"
	"strings"
	"testing"

	"github.com/dakewamama/TSIX/services/payments-core/internal/gen"
	"github.com/dakewamama/TSIX/services/payments-core/internal/idempotency"
	"github.com/dakewamama/TSIX/services/payments-core/internal/merchants"
	"github.com/dakewamama/TSIX/services/payments-core/internal/webhooks"
	"github.com/go-chi/chi/v5"
	"github.com/riverqueue/river"
	"github.com/riverqueue/river/riverdriver/riverpgxv5"
)

type fixedResolver map[string]string

func (r fixedResolver) LookupNetIP(_ context.Context, _, host string) ([]netip.Addr, error) {
	addr, ok := r[host]
	if !ok {
		return nil, errors.New("no such host")
	}
	return []netip.Addr{netip.MustParseAddr(addr)}, nil
}

func TestWebhookEndpointAPI(t *testing.T) {
	pool := migratedDatabase(t, "payments_webhook_api_test")
	jobs, err := river.NewClient(riverpgxv5.New(pool), &river.Config{})
	if err != nil {
		t.Fatal(err)
	}
	box, err := webhooks.NewSecretBox(base64.StdEncoding.EncodeToString([]byte("0123456789abcdef0123456789abcdef")))
	if err != nil {
		t.Fatal(err)
	}
	principals := map[string]merchants.Principal{
		"a-test": {MerchantID: "merchant-a", Mode: "test"},
		"a-live": {MerchantID: "merchant-a", Mode: "live"},
		"b-test": {MerchantID: "merchant-b", Mode: "test"},
	}
	scopes := map[string]string{}
	authorize := func(_ context.Context, _, token, scope string) (merchants.Principal, error) {
		principal, ok := principals[token]
		if !ok {
			return merchants.Principal{}, merchants.ErrUnauthorized
		}
		scopes[token] = scope
		return principal, nil
	}
	router := chi.NewRouter()
	registerPublicRoutes(router, pool.Ping, "test", authorize, idempotency.NewStore(pool).Run, paymentIntents{
		jobs: jobs, db: pool,
		webhooks: webhooks.NewEndpoints(box, fixedResolver{"hooks.example.com": "93.184.215.14", "internal.example.com": "10.0.0.7"}),
	})
	call := func(method, path, token, key, body string, wantScope string) intentCall {
		t.Helper()
		result := callIntents(t, router, method, path, token, key, body)
		if wantScope != "" && scopes[token] != wantScope {
			t.Fatalf("%s %s authorized scope %q, want %q", method, path, scopes[token], wantScope)
		}
		return result
	}

	body := `{"url":"https://hooks.example.com/tsix","description":"orders"}`
	created := call(http.MethodPost, "/v1/webhook_endpoints", "a-test", "endpoint-1", body, merchants.WebhooksWrite)
	if created.status != http.StatusCreated || strings.Contains(created.body, "whsec_") {
		t.Fatalf("create: %d %s", created.status, created.body)
	}
	var endpoint gen.WebhookEndpoint
	if err := json.Unmarshal([]byte(created.body), &endpoint); err != nil {
		t.Fatal(err)
	}
	if !regexp.MustCompile(`^we_[0-9a-f]{32}$`).MatchString(endpoint.EndpointId) || endpoint.Status != gen.Enabled ||
		endpoint.Url != "https://hooks.example.com/tsix" || endpoint.Description == nil || *endpoint.Description != "orders" {
		t.Fatalf("created endpoint %+v", endpoint)
	}
	if replay := call(http.MethodPost, "/v1/webhook_endpoints", "a-test", "endpoint-1", body, ""); replay != created {
		t.Fatalf("replay = %d %s, want the original response", replay.status, replay.body)
	}
	for _, tc := range []struct {
		name, key, body string
		want            intentCall
	}{
		{"changed body", "endpoint-1", `{"url":"https://hooks.example.com/other"}`,
			intentCall{422, `{"code":"idempotency_mismatch","message":"The key was used with a different request body."}` + "\n"}},
		{"http", "endpoint-2", `{"url":"http://hooks.example.com/tsix"}`,
			intentCall{422, `{"code":"invalid_url","message":"The URL must use https and resolve only to public addresses."}` + "\n"}},
		{"loopback", "endpoint-3", `{"url":"https://127.0.0.1/tsix"}`,
			intentCall{422, `{"code":"invalid_url","message":"The URL must use https and resolve only to public addresses."}` + "\n"}},
		{"private DNS", "endpoint-4", `{"url":"https://internal.example.com/tsix"}`,
			intentCall{422, `{"code":"invalid_url","message":"The URL must use https and resolve only to public addresses."}` + "\n"}},
		{"unknown field", "endpoint-5", `{"url":"https://hooks.example.com/tsix","secret":"whsec_x"}`,
			intentCall{400, `{"code":"invalid_request","message":"The request could not be parsed."}` + "\n"}},
		{"missing key", "", body,
			intentCall{400, `{"code":"invalid_request","message":"The request could not be parsed."}` + "\n"}},
	} {
		if got := call(http.MethodPost, "/v1/webhook_endpoints", "a-test", tc.key, tc.body, ""); got != tc.want {
			t.Fatalf("%s: %d %s", tc.name, got.status, got.body)
		}
	}

	listPath := "/v1/webhook_endpoints"
	for token, want := range map[string]int{"a-test": 1, "a-live": 0, "b-test": 0} {
		listed := call(http.MethodGet, listPath, token, "", "", merchants.WebhooksRead)
		var list gen.WebhookEndpointList
		if listed.status != http.StatusOK || json.Unmarshal([]byte(listed.body), &list) != nil || len(list.Data) != want {
			t.Fatalf("%s listed %d %s, want %d endpoints", token, listed.status, listed.body, want)
		}
	}

	secretPath := "/v1/webhook_endpoints/" + endpoint.EndpointId + "/secret"
	secret := call(http.MethodGet, secretPath, "a-test", "", "", merchants.WebhooksWrite)
	if secret.status != http.StatusOK || !regexp.MustCompile(`^\{"secret":"whsec_[A-Za-z0-9+/]{43}="\}\n$`).MatchString(secret.body) {
		t.Fatalf("secret: %d %s", secret.status, secret.body)
	}
	notFound := intentCall{404, `{"code":"webhook_not_found","message":"The webhook endpoint or delivery was not found."}` + "\n"}
	for _, tc := range []struct{ method, path, token, key string }{
		{http.MethodGet, secretPath, "b-test", ""},
		{http.MethodGet, secretPath, "a-live", ""},
		{http.MethodGet, "/v1/webhook_endpoints/we_zz/secret", "a-test", ""},
		{http.MethodGet, "/v1/webhook_endpoints/" + endpoint.EndpointId + "/deliveries", "b-test", ""},
		{http.MethodPost, "/v1/webhook_endpoints/" + endpoint.EndpointId + "/disable", "b-test", "disable-b"},
		{http.MethodPost, "/v1/webhook_deliveries/123/replay", "a-test", "replay-1"},
		{http.MethodPost, "/v1/webhook_deliveries/0x1/replay", "a-test", "replay-2"},
	} {
		if got := call(tc.method, tc.path, tc.token, tc.key, "", ""); got != notFound {
			t.Fatalf("%s %s as %s: %d %s", tc.method, tc.path, tc.token, got.status, got.body)
		}
	}
	if deliveries := call(http.MethodGet, "/v1/webhook_endpoints/"+endpoint.EndpointId+"/deliveries", "a-test", "", "", merchants.WebhooksRead); deliveries != (intentCall{200, `{"data":[]}` + "\n"}) {
		t.Fatalf("deliveries: %d %s", deliveries.status, deliveries.body)
	}

	disablePath := "/v1/webhook_endpoints/" + endpoint.EndpointId + "/disable"
	disabled := call(http.MethodPost, disablePath, "a-test", "disable-1", "", merchants.WebhooksWrite)
	var after gen.WebhookEndpoint
	if disabled.status != http.StatusOK || json.Unmarshal([]byte(disabled.body), &after) != nil || after.Status != gen.Disabled || after.DisabledAt == nil {
		t.Fatalf("disable: %d %s", disabled.status, disabled.body)
	}
	if again := call(http.MethodPost, disablePath, "a-test", "disable-1", "", ""); again != disabled {
		t.Fatalf("disable replay = %d %s", again.status, again.body)
	}
	other := call(http.MethodPost, "/v1/webhook_endpoints/we_00000000000000000000000000000000/disable", "a-test", "disable-1", "", "")
	if other.status != http.StatusUnprocessableEntity {
		t.Fatalf("a key reused on another endpoint = %d %s", other.status, other.body)
	}

	unconfigured := chi.NewRouter()
	registerPublicRoutes(unconfigured, nil, "test", authorize, nil, paymentIntents{})
	if got := callIntents(t, unconfigured, http.MethodGet, listPath, "a-test", "", ""); got != (intentCall{501,
		`{"code":"webhooks_unavailable","message":"Webhook operations are unavailable in this deployment."}` + "\n"}) {
		t.Fatalf("unconfigured list = %d %s", got.status, got.body)
	}
}
