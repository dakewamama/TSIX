# syntax=docker/dockerfile:1
# Build context: repository root.

FROM golang:1.25.4-alpine AS builder
WORKDIR /src/services/payments-core
COPY services/payments-core/go.mod services/payments-core/go.sum ./
RUN go mod download
COPY services/payments-core/ ./
RUN CGO_ENABLED=0 GOOS=linux go build -trimpath -ldflags="-s -w" -o /out/payments-core ./cmd/payments-core

FROM gcr.io/distroless/static-debian12:nonroot AS runtime
COPY --from=builder /out/payments-core /payments-core
ENV PAYMENTS_CORE_ADDR=":8080"
ENV PAYMENTS_CORE_KEY_MODE="test"
ENV PAYMENTS_CORE_MIGRATION_MODE="external"
EXPOSE 8080
USER nonroot:nonroot
ENTRYPOINT ["/payments-core"]
