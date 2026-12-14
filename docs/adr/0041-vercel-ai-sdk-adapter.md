# 0041. Vercel AI SDK adapter as an optional SDK entry point

- Status: Accepted
- Date: 2026-12-08
- Deciders: Alex
- Owner: Alex
- Roadmap issue: AP-07

## Context

AP-07 asks for Vercel AI SDK tools over TSIX operations and an example agent. The TypeScript SDK currently exposes two Payments operations: `getPaymentIntent` and `createPaymentIntent`. Agent Control does not yet publish budget, inspection or approval endpoints, so the adapter cannot offer those verbs. Most SDK consumers do not use the Vercel AI SDK and should not install it.

## Decision

- Add the adapter as the subpath export `@tsix/sdk/vercel-ai` (`sdks/ts/src/vercel-ai.js`). `ai` 7.0.181 and `zod` 4.6.7 are exact optional peer dependencies of `@tsix/sdk` and exact dev dependencies for its tests. Only the subpath imports them, so the root, `payments` and `agent-control` entry points work without them.
- Pin `ai` 7.0.181, published 2026-11-23. It was the newest release on the `latest` line that was at least two weeks old when the adapter was written. Reuse Zod 4.6.7, the version `apps/mcp-server` pins, inside the `^4.1.8` peer range that `ai` declares.
- `createTsixTools` returns `get_payment_status` (read-only) and, only when the developer passes `paymentRequests`, `create_payment_intent`. The developer fixes the network, the allowed mints with a per-mint maximum in base units, the allowed destinations, the expiry window and a separate write credential. The model chooses only an amount up to that maximum, a listed mint, a listed destination, an optional purpose and an explicit idempotency key.
- Input schemas are strict, so a model cannot add fields such as `network`. `execute` validates its arguments again, so direct calls get the same checks. A repeated key with the same terms resends the identical body. A repeated key with different terms is refused before any request.
- Tool errors carry fixed messages chosen by status code, following the AP-04 MCP tool. Upstream response bodies never reach the model. A dropped connection, a timeout or an unexpected response is reported as an unknown outcome that must be retried with the same key, never as a failure.
- The example agent runs on `MockLanguageModelV4` from `ai/test`. Developers replace the scripted model with any AI SDK provider model. No provider package is added.

## Alternatives considered

- Make `ai` and `zod` regular dependencies of `@tsix/sdk`: every SDK consumer would install them.
- Publish a separate `@tsix/vercel-ai` workspace package: more packaging for one module while the SDK is private and unpublished.
- Let the model supply the network, any mint or an expiry time: this would let the model widen the developer's policy.
- Generate idempotency keys inside the tool: a retry after an ambiguous result would create a second intent.
- Return upstream error messages to the model: they can contain internal details, and responses are untrusted input to the model.

## Consequences

- Budget, inspection, approval and agent-side pay tools wait for their Agent Control and Payments Core endpoints. They will be added to the same entry point.
- The idempotent body cache lives in the tool instance and holds up to 1,000 keys. After a restart, a retry recomputes `expires_at` and Payments Core rejects it as a conflicting replay. Agents that must retry across restarts need a new intent once the earlier one is reconciled.
- Creating an intent requests a payment. It does not move funds. Payment on devnet needs Payments Core intent creation (#53).
- Upgrading `ai` across a major version needs a new ADR.

## References

- docs/adr/0019-mcp-server-design.md
- docs/adr/0021-idempotency-semantics.md
- [AI SDK tool calling](https://ai-sdk.dev/docs/ai-sdk-core/tools-and-tool-calling)
- [ai 7.0.181 on npm](https://www.npmjs.com/package/ai/v/7.0.181)
