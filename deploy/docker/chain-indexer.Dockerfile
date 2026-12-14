# syntax=docker/dockerfile:1
# Build context: repository root (the Cargo workspace).

FROM rust:1.89.0-slim-bookworm AS builder
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY programs ./programs
COPY clients ./clients
COPY services ./services
RUN cargo build --release --locked -p chain-indexer

FROM gcr.io/distroless/cc-debian12:nonroot AS runtime
COPY --from=builder /src/target/release/chain-indexer /chain-indexer
COPY services/chain-indexer/migrations /migrations
ENV CHAIN_INDEXER_ADDR="0.0.0.0:8082"
ENV CHAIN_INDEXER_NETWORK="solana-devnet"
ENV CHAIN_INDEXER_MIGRATIONS_DIR="/migrations"
EXPOSE 8082
USER nonroot:nonroot
ENTRYPOINT ["/chain-indexer"]
