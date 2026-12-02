# Build context: repository root (the Cargo workspace).
FROM rust:1.89-slim AS build
WORKDIR /src
COPY . .
RUN cargo build --release -p agent-control

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /src/target/release/agent-control /agent-control
EXPOSE 8081
USER nonroot:nonroot
ENTRYPOINT ["/agent-control"]
