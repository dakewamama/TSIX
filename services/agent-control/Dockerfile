# Build context: repository root (the Cargo workspace).
FROM rust:1.89-slim AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p agent-control

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /src/target/release/agent-control /agent-control
COPY services/agent-control/migrations /migrations
ENV AGENT_CONTROL_MIGRATIONS_DIR=/migrations
EXPOSE 8081
USER nonroot:nonroot
ENTRYPOINT ["/agent-control"]
