# Build context: repository root (the Cargo workspace).
FROM rust:1.89-slim AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p chain-indexer

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /src/target/release/chain-indexer /chain-indexer
COPY services/chain-indexer/migrations /migrations
ENV CHAIN_INDEXER_MIGRATIONS_DIR=/migrations
EXPOSE 8082
USER nonroot:nonroot
ENTRYPOINT ["/chain-indexer"]
