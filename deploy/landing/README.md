# Landing Page Deployment

`@tsix/landing` is a static Astro site with zero client JavaScript and zero runtime secrets.

Live deploys are human-only operations (see `AGENTS.md`).

## Artifacts

- `deploy/landing/Dockerfile`: Multi-stage Node 22 + pnpm build serving `apps/landing/dist` from non-root Caddy on port `8080`.
- `deploy/landing/Caddyfile`: Static file server with strict security headers, immutable caching for `/_astro/*`, and `GET /healthz`.
- `deploy/landing/fly.landing.toml`: Fly.io configuration with HTTPS enforcement (`force_https = true`) and `/healthz` checks.
- `deploy/landing/headers.cloudflare`: Equivalent `_headers` file for Cloudflare Pages static edge hosting.

## Secrets

No Fly secrets or runtime environment variables are required for `@tsix/landing`.

## Option A: Fly.io (Human Only)

Run from the repository root:

```sh
fly deploy --config deploy/landing/fly.landing.toml .
```

Attach a custom domain over HTTPS:

```sh
fly certs create example.com --app tsix-landing
fly certs show example.com --app tsix-landing
```

Point the domain DNS `A` and `AAAA` records to the Fly.io app IPs returned by `fly ips list --app tsix-landing`.

## Option B: Cloudflare Pages (Human Only)

Configure the Cloudflare Pages project:

- Build command: `pnpm --filter @tsix/landing build && cp deploy/landing/headers.cloudflare apps/landing/dist/_headers`
- Build output directory: `apps/landing/dist`
- Node version: `22`

Attach the custom domain in the Cloudflare Pages dashboard so HTTPS certificates are provisioned automatically.

## Smoke Checks

Verify health and security headers after deploy:

```sh
curl -fsS https://tsix-landing.fly.dev/healthz
curl -fsSI https://tsix-landing.fly.dev/
```

## Validation

Run the automated landing deployment config test suite locally:

```sh
node --test tools/scripts/test/landing-deploy.test.mjs
```
