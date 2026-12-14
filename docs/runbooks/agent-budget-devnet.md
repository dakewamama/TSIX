# Agent budget on devnet: live `get_budget` for AP-04 and AP-05

Owner: Alex. Agents must not run the devnet steps; the `deploy-guard` hook blocks them. Issues [#84](https://github.com/dakewamama/TSIX/issues/84) (stdio in Claude Desktop and Claude Code) and [#85](https://github.com/dakewamama/TSIX/issues/85) (Streamable HTTP with MCP Inspector).

The chain is authoritative ([ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md)). Agent Control reads the agent's Swig role over JSON-RPC ([ADR 0049](../adr/0049-agent-control-solana-rpc-client.md)) and serves `GET /v1/organizations/{org}/agents/{agent}/budget` to the agent's signed request; the MCP server calls it with the agent's request key ([ADR 0048](../adr/0048-agent-budget-read-and-mcp-agent-credential.md)).

## What `mise run deploy:swig-agent` does

`tools/scripts/swig-agent-devnet.mjs`. Each step checks state first, and a rerun with the same record only tops up what is missing.

1. Refuses mainnet by URL and by genesis hash, checks that `--url devnet` really serves devnet, and asks you to type `devnet` in an interactive terminal.
2. Generates into `--keys-dir` (default `.keys/devnet/`, gitignored), when missing: the Swig root authority `swig-<org>-<agent>-root.json`, the agent's on-chain authority `swig-<org>-<agent>-authority.json` (skip with `--agent-authority <address>`), and the agent's Agent Control request key `<org>-<agent>-request-key.b64` (base64 PKCS#8). `--request-key <path>` puts the request key anywhere outside the repository instead. The script refuses a `--keys-dir` or `--request-key` inside the repository other than under `.keys/`, and a `--record` that is not a `.json` file inside `deploy/devnet/`. Key contents are never printed.
3. Sends 0.05 SOL from your wallet to the root authority with `solana transfer` when it holds less than 0.03 SOL. Your wallet is passed to the Agave CLIs only and the script never opens it, so `usb://ledger` and `prompt://` work.
4. Writes `deploy/devnet/swig-agent.json` with `"status": "pending"`, the Swig id, the Swig and wallet addresses, the mint, the role and the limit, before anything is sent.
5. In one transaction signed by the root key: creates the Swig wallet, adds the agent role (role id 1) with the limit and use of the mint's token program, and creates the Swig wallet's token account for the mint.
6. Transfers from your wallet's token account (`spl-token transfer`) whatever is missing for the Swig token account to hold `--fund` base units (default `1000000`).
7. Rewrites the record with `"status": "ready"` (public values only) and prints the binding, the environment for Agent Control and the MCP server, the registration calls and the expected `get_budget` result.

If a run stops after step 4 (a failed or unresolved create, a failed transfer), rerun the same command. It reuses the recorded Swig id, so it lands on the same Swig address: when the Swig exists it skips the create, and it funds only the shortfall. Before reusing an existing Swig it checks that the account is owned by the Swig program, that role 1 is held by the recorded agent authority, and that the role holds exactly one limit, on the recorded mint, of the recorded kind (a `TokenRecurringLimit` must match the recorded window and amount; a `TokenLimit` stores only what is left, so it must not exceed the recorded amount). A `ready` record whose Swig does not exist is refused.

Limits are integer base units of the mint. Pass `--limit <units>` for a `TokenLimit` (lifetime cap, `window_slots: null`) or `--recurring-limit <units> --window-slots <slots>` for a `TokenRecurringLimit`. Not both: Agent Control refuses a role with two limits on one mint. The mint defaults to the capstone test mint in `deploy/devnet/capstone.json` (`7vCfh4uS6pr8G5GmoMJ7XXFAhk2KdebGtuJ17pEPSpJ3`, 6 decimals); its tokens sit with the capstone deploy wallet. With any other wallet, pass `--mint` for a mint you hold.

## Prerequisites

- Agave 3.1.14 CLI on PATH (`solana`, `solana-keygen`, `spl-token`), cargo (the script builds the `swig-encode` bridge), Node 22 and `pnpm install`, then `pnpm --filter @tsix/sdk build`.
- A devnet wallet with about 0.06 SOL (<https://faucet.solana.com>) and at least `--fund` base units of the mint.
- Postgres for Agent Control: `docker compose -f deploy/compose.yaml up -d postgres` (database `agents`, `postgres://tsix:tsix-local-only@127.0.0.1:5432/agents`) or any local Postgres with an `agents` database.

PowerShell works for every step below. The same commands work in WSL with `export` instead of `$env:`.

## 1. Create and fund the Swig agent wallet

```powershell
mise run deploy:swig-agent -- --organization acme --agent worker --limit 25000000 --fund 1000000 --wallet C:\path\outside\repo\devnet-wallet.json
# or a recurring limit: --recurring-limit 7000000 --window-slots 216000   (216000 slots is about one day)
```

Commit `deploy/devnet/swig-agent.json`. Never commit `.keys/`. The output ends with lines like:

```text
AGENT_CONTROL_SOLANA_RPC_URL=https://api.devnet.solana.com
AGENT_CONTROL_SWIG_BINDINGS=acme/worker=<SWIG>#1@<AGENT_AUTHORITY>
TSIX_AGENT_CONTROL_BASE_URL=http://127.0.0.1:8081
TSIX_AGENT_ORGANIZATION_ID=acme
TSIX_AGENT_ID=worker
get_budget should return: {"mint":"7vCf...","limit":"25000000","remaining":"25000000","settled":"0","unresolved":"0","window_slots":null}
```

### Delegated agents (AC-09)

Append `>organization/parent` to a child's binding to make it delegate from a bound parent:

```text
AGENT_CONTROL_SWIG_BINDINGS=acme/worker=<CHILD_SWIG>#1@<CHILD_AUTHORITY>>acme/treasury
```

`treasury` must have its own binding in the same list. Startup refuses an unknown parent, a cycle, or more than three parent links. The child's budget and inspection limit for each mint are the minimum of its own role and every ancestor's window limit and uncommitted amount. A mint the parent does not allow reads `remaining: "0"`, and a revoked or closed parent zeroes the child. The parent is not charged on chain: Swig roles are flat ([ADR 0015](../adr/0015-agent-enforcement-swig-vs-vault.md)), so the child's own on-chain role remains the hard bound.

A revoked or closed role keeps its last finalized `settled` and `unresolved` amounts in the budget response with `remaining: "0"`. Those figures come from an in-memory cache and survive only until Agent Control restarts, until AC-07 persists commitments.

## 2. Start Agent Control against devnet

```powershell
$env:AGENT_CONTROL_DATABASE_URL = "postgres://tsix:tsix-local-only@127.0.0.1:5432/agents"
$env:AGENT_CONTROL_ADDR = "127.0.0.1:8081"
$env:AGENT_CONTROL_REGISTRY_TOKEN = "<a random operator token you choose>"
$env:AGENT_CONTROL_SOLANA_RPC_URL = "https://api.devnet.solana.com"
$env:AGENT_CONTROL_SWIG_BINDINGS = "<binding printed in step 1>"
cargo run -p agent-control
```

Startup prints `policy mirror reads Solana Devnet`. Do not set `AGENT_CONTROL_SOLANA_LOCALNET` for devnet. Then register the organization and the agent, using `wallet` and `requestKey` from `deploy/devnet/swig-agent.json`:

```powershell
$h = @{ Authorization = "Bearer $env:AGENT_CONTROL_REGISTRY_TOKEN" }
Invoke-WebRequest -Method Put -Uri http://127.0.0.1:8081/v1/organizations/acme -Headers $h
Invoke-WebRequest -Method Put -Uri http://127.0.0.1:8081/v1/organizations/acme/agents/worker -Headers $h `
  -ContentType application/json -Body '{"wallet":"<record.wallet>","request_key":"<record.requestKey>"}'
```

Both answer `204`. A `409` means the agent is already registered with other keys.

## 3. #84: stdio in Claude Desktop and Claude Code

Point `TSIX_AGENT_REQUEST_KEY_FILE` at the request key file (absolute path) so the key itself never goes into a client configuration file. The server reads the file at startup and refuses to start when both `TSIX_AGENT_REQUEST_KEY_FILE` and `TSIX_AGENT_REQUEST_KEY` are set, or neither; its error messages never include the file contents. Never paste the key into a chat.

Residual risk: the key file is still a plaintext secret on disk. Keep it outside the repository or under `.keys/`, readable only by your user (on Windows, a folder under your profile; on Linux and macOS, `chmod 600`). Any process running as your user, including the MCP client, can read it. `TSIX_AGENT_REQUEST_KEY` still works but puts the key in plaintext in `claude_desktop_config.json` or `~/.claude.json`; use it only for a throwaway key.

Claude Desktop, `%APPDATA%\Claude\claude_desktop_config.json` (macOS: `~/Library/Application Support/Claude/claude_desktop_config.json`), then restart Claude Desktop:

```json
{
  "mcpServers": {
    "tsix": {
      "command": "node",
      "args": ["D:\\Web3\\Turbin3\\Capstone\\TSIX\\apps\\mcp-server\\src\\stdio.js"],
      "env": {
        "TSIX_AGENT_CONTROL_BASE_URL": "http://127.0.0.1:8081",
        "TSIX_AGENT_ORGANIZATION_ID": "acme",
        "TSIX_AGENT_ID": "worker",
        "TSIX_AGENT_REQUEST_KEY_FILE": "C:\\path\\outside\\repo\\acme-worker-request-key.b64"
      }
    }
  }
}
```

Claude Code:

```powershell
claude mcp add tsix --scope user `
  -e TSIX_AGENT_CONTROL_BASE_URL=http://127.0.0.1:8081 -e TSIX_AGENT_ORGANIZATION_ID=acme -e TSIX_AGENT_ID=worker `
  -e TSIX_AGENT_REQUEST_KEY_FILE=C:/path/outside/repo/acme-worker-request-key.b64 `
  -- node D:/Web3/Turbin3/Capstone/TSIX/apps/mcp-server/src/stdio.js
claude mcp list
```

`--scope user` keeps the configuration out of the repository's `.mcp.json`; `~/.claude.json` holds only the key file path. In each client ask "Call the tsix get_budget tool". Pass: the tool result equals the `get_budget should return` line from step 1, with an `as_of_slot`. Record the client, its version and the result on #84.

## 4. #85: Streamable HTTP with MCP Inspector

The HTTP server is an OAuth resource server ([ADR 0044](../adr/0044-mcp-http-oauth-resource-server.md)). It registers `get_budget` only for a token whose `sub` is `<organization_id>/<agent_id>` of the configured agent and that carries the `budget:read` scope; other tokens see no tools.

What the authorization server must provide for "MCP Inspector completes auth":

- Authorization code with PKCE for a public client, with Client ID Metadata Documents (or dynamic client registration) so Inspector can register itself.
- Authorization server metadata (RFC 8414 or OpenID discovery) at the issuer, and a JWKS URL; RS256, PS256, ES256 or EdDSA signatures.
- Resource indicators (RFC 8707): the access token's `aud` is exactly `TSIX_MCP_RESOURCE_URL`, for example `http://127.0.0.1:8787/mcp`.
- JWT access tokens (RFC 9068) with `iss`, `exp`, `sub` equal to `acme/worker` and `scope` containing `budget:read`. Mapping the logged-in user to that subject is the authorization server's job; issuing that subject to any client hands it this agent's budget read (ADR 0048, residual threat).
- HTTPS for the issuer and JWKS, or HTTP on `127.0.0.1`.

TSIX has no such authorization server configured yet, so the full interactive login cannot pass today. Until one exists, `tools/scripts/mcp-dev-issuer.mjs` checks everything after the login with a pre-issued token. It serves a JWKS on loopback and prints a one hour token; it is not an authorization server.

```powershell
node tools/scripts/mcp-dev-issuer.mjs --resource http://127.0.0.1:8787/mcp --subject acme/worker
# leave it running; in a second terminal:
$env:TSIX_MCP_RESOURCE_URL = "http://127.0.0.1:8787/mcp"
$env:TSIX_MCP_OAUTH_ISSUER = "http://127.0.0.1:8788"
$env:TSIX_MCP_OAUTH_JWKS_URL = "http://127.0.0.1:8788/jwks.json"
$env:TSIX_AGENT_CONTROL_BASE_URL = "http://127.0.0.1:8081"
$env:TSIX_AGENT_ORGANIZATION_ID = "acme"
$env:TSIX_AGENT_ID = "worker"
$env:TSIX_AGENT_REQUEST_KEY_FILE = "C:\path\outside\repo\acme-worker-request-key.b64"
pnpm --filter @tsix/mcp-server start:http
# third terminal:
npx @modelcontextprotocol/inspector
```

In Inspector: transport Streamable HTTP, URL `http://127.0.0.1:8787/mcp`, connection type Direct (the server answers browser preflight for loopback origins) or Via Proxy. Without a token, Connect shows the `401` challenge and the protected resource metadata at `/.well-known/oauth-protected-resource/mcp`. Under Authentication, Custom Headers, add `Authorization` with the value `Bearer <token>` (one space, no angle brackets) and switch the header's toggle on; Inspector sends only enabled headers, and a missing header makes it start its own OAuth flow, which the development issuer cannot serve. Then Connect, List Tools (only `get_budget`), Run Tool. Pass: the result matches step 1. With a real authorization server, replace the three `TSIX_MCP_OAUTH_*`/issuer values with its issuer and JWKS URL and use Inspector's OAuth flow instead of a pasted token; that is the #85 acceptance run.

## Rehearsal on a Surfpool fork (no wallet)

`tools/scripts/ap04-budget-surfpool.mjs` runs the same provisioning code with generated throwaway signers in a temporary directory, then the whole read path. It needs a running Surfpool fork of devnet and a throwaway Postgres database:

```powershell
# WSL: surfpool start --network devnet --no-deploy --no-tui --no-studio --ci --host 0.0.0.0 --port 18989 --ws-port 18990
mise run test:ap04-budget -- --rpc http://127.0.0.1:18989 --database-url postgres://ap04@127.0.0.1:55441/agents
```

Recorded 2026-12-10 on Windows 11 against Surfpool 1.6.1 in WSL Ubuntu (forking devnet, genesis `EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG`), a throwaway PostgreSQL 18 on port 55441, and agent-control built from this branch with `AGENT_CONTROL_SOLANA_LOCALNET=true`. The fork reports the devnet genesis, so Agent Control logged `policy mirror reads Solana Devnet`. Mint `23yPe9zJsREa1vUrLxsthFoYUjZUArwx4LquqsWw3diu` (6 decimals) was created on the fork by a generated wallet.

```text
PASS provision worker swig=BxvN2JVMQnTUHF7y3nWjXzVykWQqD741Zz7e14cjQQSH role=1 funded=5000000 (rerun reused it)
PASS provision subscriber swig=FQ9MJbcDebUVrhyK1auGVFGWi9gaLcAj3Vco3Cx6m2Zq role=1 funded=5000000 (rerun reused it)
PASS agent-control up on http://127.0.0.1:18081 with 2 Swig bindings
PASS registered organization ap04-mxhnwaej and agents worker, subscriber
PASS sdk GET budget ap04-mxhnwaej/worker as_of_slot=531574894 [{"mint":"23yPe9zJsREa1vUrLxsthFoYUjZUArwx4LquqsWw3diu","limit":"25000000","remaining":"25000000","settled":"0","unresolved":"0","window_slots":null}]
PASS mcp stdio get_budget ap04-mxhnwaej/worker as_of_slot=531574894 [{"mint":"23yPe9zJsREa1vUrLxsthFoYUjZUArwx4LquqsWw3diu","limit":"25000000","remaining":"25000000","settled":"0","unresolved":"0","window_slots":null}]
PASS sdk GET budget ap04-mxhnwaej/subscriber as_of_slot=531574897 [{"mint":"23yPe9zJsREa1vUrLxsthFoYUjZUArwx4LquqsWw3diu","limit":"7000000","remaining":"7000000","settled":"0","unresolved":"0","window_slots":"216000"}]
PASS mcp stdio get_budget ap04-mxhnwaej/subscriber as_of_slot=531574897 [{"mint":"23yPe9zJsREa1vUrLxsthFoYUjZUArwx4LquqsWw3diu","limit":"7000000","remaining":"7000000","settled":"0","unresolved":"0","window_slots":"216000"}]
PASS mcp http get_budget sub=ap04-mxhnwaej/worker as_of_slot=531574894 [{"mint":"23yPe9zJsREa1vUrLxsthFoYUjZUArwx4LquqsWw3diu","limit":"25000000","remaining":"25000000","settled":"0","unresolved":"0","window_slots":null}]
PASS mcp http hides get_budget from a token for another agent (sub=ap04-mxhnwaej/subscriber)
ALL CHECKS PASSED
```

Not covered by the rehearsal: the devnet RPC itself, the default capstone mint, a Ledger or `prompt://` wallet, Claude Desktop, Claude Code, MCP Inspector and an OAuth login. Those are the human steps above.
