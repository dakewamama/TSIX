# 0045. Payments Core rate limits and tracing

- Status: Accepted
- Date: 2026-12-09
- Deciders: Dake
- Owner: Dake
- Roadmap issue: PC-19 (#63)

## Context

The design calls for a per-key rate limiter in Payments Core and traces across HTTP requests. Authentication (ADR 0039) already yields a merchant ID, key ID and key mode on the request context. Payments Core runs as one process per environment today, and no shared cache exists in the stack.

## Decision

**Rate limiting.** Add `golang.org/x/time` v0.14.0 and use its token bucket in an in-process limiter keyed by merchant ID and key mode. A token bucket with a steady rate and a burst allows the same traffic as GCRA, so it meets the design's intent without a hand-written limiter. The middleware runs after authentication, so only authenticated merchants are counted and a caller cannot spend another merchant's tokens. Requests with no authenticated principal, which are the `/healthz` and `/readyz` probes, are not limited.

- Over the limit, the service returns 429 with `Content-Type: application/problem+json`, the standard `PaymentError` body with code `rate_limited`, and `Retry-After` as a whole number of seconds, rounded up, never below 1. The contract documents the response on both payment intent operations.
- Defaults are 10 requests per second with a burst of 20. `PAYMENTS_CORE_RATE_LIMIT_PER_SECOND` and `PAYMENTS_CORE_RATE_LIMIT_BURST` override them. Invalid values stop startup.
- Idempotent replays count against the limit. A replay still authenticates, reads the body and queries the idempotency table, so exempting it would leave a free path to the database. A client that is limited retries with the same `Idempotency-Key` after the delay and receives the stored response.
- Idle buckets are dropped after 10 minutes. Bucket count is bounded by the number of merchants and modes.
- With several replicas the effective limit is the configured rate times the replica count. A shared store (Postgres or Redis) is deferred until Payments Core runs more than one replica per environment; the limiter sits behind one `Allow` method so the store can change without touching handlers.

**Tracing.** Add the OpenTelemetry Go SDK at v1.45.0: `go.opentelemetry.io/otel`, `otel/sdk` and `otel/exporters/otlp/otlptrace/otlptracehttp`. The exporter reads the standard `OTEL_EXPORTER_OTLP_*` and `OTEL_SERVICE_NAME` variables. Tracing is off unless `OTEL_EXPORTER_OTLP_ENDPOINT` or `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT` is set, and `OTEL_SDK_DISABLED=true` or `OTEL_TRACES_EXPORTER=none` turn it off again. When off, no provider is created and the middleware is a pass-through.

- A small middleware records one server span per request. The span name and `http.route` use the chi route pattern, never the raw path. Attributes are limited to method, route and status code; 5xx marks the span as an error. Requests that match no route record no `http.route`. No header, query string, path value or body is recorded, so API keys and the `Authorization` header never reach a span. W3C trace context is extracted from incoming headers.
- `otelhttp` is not added. It names spans before routing and records the raw path unless configured, and the middleware above is under 60 lines.
- Local traces use the `jaegertracing/jaeger:2.23.0` image behind the `tracing` Compose profile. Jobs and outbound calls have no code yet; they get spans when they land.

`go.mod` stays at `go 1.25.0`. Later releases of `golang.org/x/time` (v0.16.0) and the OpenTelemetry SDK (v1.47.0 and later) require Go 1.26 or pull in newer gRPC, and the repo pins Go 1.25.4. Moving to those versions needs a toolchain change of its own.

## Alternatives considered

- Hand-written GCRA: more code to test for the same behavior at this scale.
- Redis or Postgres counters: adds a hot-path dependency and a failure mode before there is more than one replica.
- `otelhttp` contrib instrumentation: extra dependency and route naming that needs workarounds under chi.
- Exempting idempotent replays: leaves an unmetered path to the database.

## Consequences

Limits are per process. Operators raise the limit with environment variables and do not need a deploy of code. Exporter failures never block requests because the batch processor exports in the background. A new transitive set of dependencies (gRPC, protobuf, `x/net`) enters the module graph through the OTLP exporter.

## References

- ADR 0039, merchant API keys
- `docs/architecture/system-design.md`, rate limiting
- `docs/runbooks/payments-core-tracing.md`
