package telemetry

import (
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/go-chi/chi/v5"
	"go.opentelemetry.io/otel/codes"
	sdktrace "go.opentelemetry.io/otel/sdk/trace"
	"go.opentelemetry.io/otel/sdk/trace/tracetest"
)

const apiKey = "tsix_test_sk_0123456789abcdef"

func serve(t *testing.T, status int, target string) tracetest.SpanStub {
	t.Helper()
	recorder := tracetest.NewSpanRecorder()
	provider := sdktrace.NewTracerProvider(sdktrace.WithSpanProcessor(recorder))
	router := chi.NewRouter()
	router.Use(Middleware(provider))
	router.Get("/v1/payment_intents/{intent_id}", func(w http.ResponseWriter, _ *http.Request) {
		w.WriteHeader(status)
	})
	request := httptest.NewRequest(http.MethodGet, target, nil)
	request.Header.Set("Authorization", "Bearer "+apiKey)
	request.Header.Set("Idempotency-Key", "retry-key-1")
	router.ServeHTTP(httptest.NewRecorder(), request)
	spans := recorder.Ended()
	if len(spans) != 1 {
		t.Fatalf("%d spans, want 1", len(spans))
	}
	return tracetest.SpanStubFromReadOnlySpan(spans[0])
}

func TestServerSpanUsesRoutePatternAndStatus(t *testing.T) {
	span := serve(t, http.StatusNotFound, "/v1/payment_intents/pi_secret_looking_id?token=abc")
	if span.Name != "GET /v1/payment_intents/{intent_id}" {
		t.Fatalf("span name %q", span.Name)
	}
	if span.SpanKind.String() != "server" {
		t.Fatalf("span kind %v", span.SpanKind)
	}
	attrs := map[string]string{}
	for _, a := range span.Attributes {
		attrs[string(a.Key)] = a.Value.Emit()
	}
	if attrs["http.route"] != "/v1/payment_intents/{intent_id}" || attrs["http.response.status_code"] != "404" || attrs["http.request.method"] != "GET" {
		t.Fatalf("attributes %v", attrs)
	}
	if span.Status.Code != codes.Unset {
		t.Fatalf("a 404 must not mark the span as an error, got %v", span.Status.Code)
	}
}

func TestServerErrorStatusMarksSpan(t *testing.T) {
	span := serve(t, http.StatusServiceUnavailable, "/v1/payment_intents/pi_1")
	if span.Status.Code != codes.Error {
		t.Fatalf("status %v, want Error", span.Status.Code)
	}
}

func TestSpansCarryNoCredentials(t *testing.T) {
	span := serve(t, http.StatusOK, "/v1/payment_intents/pi_1?token=abc")
	for _, a := range span.Attributes {
		text := strings.ToLower(string(a.Key) + "=" + a.Value.Emit())
		for _, banned := range []string{"authorization", "bearer", apiKey, "idempotency", "token=abc", "pi_1"} {
			if strings.Contains(text, strings.ToLower(banned)) {
				t.Fatalf("attribute %q contains %q", text, banned)
			}
		}
	}
	for _, e := range span.Events {
		t.Fatalf("unexpected span event %q", e.Name)
	}
}

func TestUnmatchedRouteOmitsRoute(t *testing.T) {
	recorder := tracetest.NewSpanRecorder()
	router := chi.NewRouter()
	router.Use(Middleware(sdktrace.NewTracerProvider(sdktrace.WithSpanProcessor(recorder))))
	router.Get("/known", func(http.ResponseWriter, *http.Request) {})
	router.ServeHTTP(httptest.NewRecorder(), httptest.NewRequest(http.MethodGet, "/unknown/abc", nil))
	span := recorder.Ended()[0]
	if span.Name() != "GET" {
		t.Fatalf("span name %q", span.Name())
	}
	for _, a := range span.Attributes() {
		if a.Key == "http.route" {
			t.Fatal("unmatched requests must not record a route")
		}
	}
}

func TestEnabledFollowsStandardEnvironment(t *testing.T) {
	for _, tc := range []struct {
		name string
		env  map[string]string
		want bool
	}{
		{"unset", nil, false},
		{"endpoint", map[string]string{"OTEL_EXPORTER_OTLP_ENDPOINT": "http://localhost:4318"}, true},
		{"traces endpoint", map[string]string{"OTEL_EXPORTER_OTLP_TRACES_ENDPOINT": "http://localhost:4318/v1/traces"}, true},
		{"sdk disabled", map[string]string{"OTEL_EXPORTER_OTLP_ENDPOINT": "http://localhost:4318", "OTEL_SDK_DISABLED": "true"}, false},
		{"exporter none", map[string]string{"OTEL_EXPORTER_OTLP_ENDPOINT": "http://localhost:4318", "OTEL_TRACES_EXPORTER": "none"}, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			for _, k := range []string{"OTEL_EXPORTER_OTLP_ENDPOINT", "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", "OTEL_SDK_DISABLED", "OTEL_TRACES_EXPORTER"} {
				t.Setenv(k, "")
			}
			for k, v := range tc.env {
				t.Setenv(k, v)
			}
			if got := Enabled(); got != tc.want {
				t.Fatalf("Enabled() = %v, want %v", got, tc.want)
			}
		})
	}
}

func TestSetupDisabledReturnsNoProvider(t *testing.T) {
	t.Setenv("OTEL_EXPORTER_OTLP_ENDPOINT", "")
	t.Setenv("OTEL_EXPORTER_OTLP_TRACES_ENDPOINT", "")
	provider, shutdown, err := Setup(t.Context())
	if err != nil || provider != nil || shutdown(t.Context()) != nil {
		t.Fatalf("got provider=%v err=%v", provider, err)
	}
}
