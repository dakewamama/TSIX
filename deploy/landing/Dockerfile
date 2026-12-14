# syntax=docker/dockerfile:1
# Build context: repository root.

FROM node:22-alpine AS builder
WORKDIR /workspace
RUN corepack enable && corepack prepare pnpm@10.18.3 --activate
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
COPY apps/landing/package.json ./apps/landing/package.json
RUN pnpm --filter @tsix/landing install --frozen-lockfile
COPY apps/landing ./apps/landing
RUN pnpm --filter @tsix/landing build

FROM caddy:2-alpine AS runtime
RUN addgroup -S -g 10001 appgroup \
  && adduser -S -D -H -u 10001 -G appgroup appuser \
  && mkdir -p /srv/www /tmp/caddy-data /tmp/caddy-config \
  && chown -R appuser:appgroup /srv/www /tmp/caddy-data /tmp/caddy-config
ENV XDG_DATA_HOME="/tmp/caddy-data"
ENV XDG_CONFIG_HOME="/tmp/caddy-config"
COPY --from=builder --chown=appuser:appgroup /workspace/apps/landing/dist /srv/www
COPY --chown=appuser:appgroup deploy/landing/Caddyfile /etc/caddy/Caddyfile
EXPOSE 8080
USER appuser:appgroup
ENTRYPOINT ["caddy", "run", "--config", "/etc/caddy/Caddyfile", "--adapter", "caddyfile"]
