# 0042. OpenAI Agents SDK adapter for the Python SDK

- Status: Accepted
- Date: 2026-12-08
- Deciders: Alex
- Owner: Alex
- Roadmap issue: AP-08

## Context

AP-08 asks for an OpenAI Agents SDK adapter and an example agent. Most Python agent frameworks build on that SDK (system design section 2). The adapter exposes TSIX operations as Agents SDK function tools, so it depends on the SDK's tool and runner types. The core `tsix` package depends only on `attrs` and `httpx`, and most users do not need an agent framework.

The Python SDK currently supports reading a payment intent and creating one. Budget, inspection, payment and approval reads need Agent Control endpoints that the Python SDK does not expose yet.

## Decision

- Depend on `openai-agents==0.26.0`, pinned exactly. It was the latest release at least two weeks old on 2026-12-08. It is an optional extra, `tsix[openai-agents]`, and a development dependency so CI runs the adapter tests. `uv.lock` records the resolved set.
- `tsix.openai_agents.payment_tools` returns `get_payment_status`, which is read-only and mirrors the MCP tool of the same name. It adds `create_payment_request` only when the developer passes a `PaymentRequestPolicy`.
- The policy fixes the destination, network, expiry and an allowlist of mints with a maximum base-unit amount for each. The model supplies the amount as an integer string, an allowed mint, an optional purpose and an explicit idempotency key. The tool resends the original body for a retry with the same key and refuses the key with different arguments.
- Tool arguments are validated before any request: JSON Schema patterns, Pydantic validation and a check for unknown keys. Tools return fixed messages and never pass upstream error bodies or exceptions to the model. An ambiguous creation result tells the model to retry with the same key.
- The example agent disables Agents SDK tracing so payment data is not exported.

## Alternatives considered

- Required dependency: adds the OpenAI client, Pydantic, MCP and their dependencies to every SDK user.
- Hand-written tool schemas without the SDK: still needs the SDK to run an agent and loses its argument validation and error handling.
- Model-chosen destination, mint or expiry: lets the model redirect funds or widen policy.

## Consequences

- Development installs grow by the Agents SDK dependency set. Users of the core SDK are unaffected.
- Agents SDK releases change often. Upgrades are explicit version bumps that rerun the adapter tests.
- Budget, inspect, pay and approval tools follow when the Python SDK exposes their Agent Control endpoints. Devnet payment needs the Payments Core intent handler (#53).

## References

- docs/architecture/system-design.md sections 2 and 6
- ADR 0019 (MCP server tools), ADR 0021 (idempotency semantics)
- https://pypi.org/project/openai-agents/0.26.0/
