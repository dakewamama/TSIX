# Payments Core rate limits and traces

## Rate limits

Authenticated requests are limited per merchant and key mode. Defaults are 10 requests per second with a burst of 20. Set `PAYMENTS_CORE_RATE_LIMIT_PER_SECOND` and `PAYMENTS_CORE_RATE_LIMIT_BURST` to change them. `/healthz` and `/readyz` are not limited.

A limited request gets 429, `Content-Type: application/problem+json` and `Retry-After: <seconds>`. Idempotent replays count against the limit. Limits are per process, so the effective limit is the configured value times the replica count (ADR 0045).

## See traces locally

Tracing is off unless `OTEL_EXPORTER_OTLP_ENDPOINT` (or `OTEL_EXPORTER_OTLP_TRACES_ENDPOINT`) is set. `OTEL_SERVICE_NAME` overrides the default `payments-core`.

1. Start Jaeger and Payments Core. The Compose variable `PAYMENTS_CORE_OTLP_ENDPOINT` becomes the service's `OTEL_EXPORTER_OTLP_ENDPOINT`:

   ```powershell
   $env:PAYMENTS_CORE_OTLP_ENDPOINT = "http://jaeger:4318"
   docker compose -f deploy/compose.yaml --profile tracing up -d --build postgres payments-core jaeger
   ```

2. Send a request, for example `curl http://localhost:8080/healthz`.
3. Open http://localhost:16686, choose service `payments-core` and select Find Traces. Each span is named `METHOD route` and carries `http.route`, `http.request.method` and `http.response.status_code`. No headers or key material are recorded.

Running the binary outside Compose: set `OTEL_EXPORTER_OTLP_ENDPOINT=http://localhost:4318` and start `jaeger` alone with `docker compose -f deploy/compose.yaml --profile tracing up -d jaeger`.

Stop with `docker compose -f deploy/compose.yaml --profile tracing down`.
