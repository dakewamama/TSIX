# apps/mcp-server

TypeScript MCP server that gives agents narrowly scoped TSIX tools. Owner: Alex. Design: `docs/architecture/system-design.md` section 6.

## Rules

- Target the MCP spec version pinned in its ADR. Stateless Streamable HTTP plus stdio.
- The server holds no signing keys and accepts no raw transactions. No tool may edit policy or widen limits.
- Every tool maps to a documented agent-control or payments-core endpoint through the TS SDK (`sdks/ts`), never a hand-rolled HTTP client.
- Mark tools honestly: read-only tools are annotated read-only; `pay` is destructive and requires an idempotency key.
- Amounts are integer strings with a mint. Reject floats at the schema level.
- When approval is required, return the approval handoff; never retry around it.

## Tests

- `pnpm --filter mcp-server test`. Test each tool's input schema and its refusal paths.
