# syntax=docker/dockerfile:1
# Build context: repository root (the Cargo workspace).

FROM rust:1.89.0-slim-bookworm AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY programs ./programs
COPY clients ./clients
COPY services ./services
RUN cargo build --release --locked -p agent-control

FROM gcr.io/distroless/cc-debian12:nonroot AS runtime
COPY --from=builder /src/target/release/agent-control /agent-control
COPY services/agent-control/migrations /migrations
ENV AGENT_CONTROL_ADDR="0.0.0.0:8081"
ENV AGENT_CONTROL_MIGRATIONS_DIR="/migrations"
ENV AGENT_CONTROL_SOLANA_LOCALNET="false"
EXPOSE 8081
USER nonroot:nonroot
ENTRYPOINT ["/agent-control"]
