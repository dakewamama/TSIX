"""Example OpenAI Agents SDK agent with TSIX payment tools.

Configuration is described in sdks/python/README.md. Run from the repository root:

    uv run --all-packages python sdks/python/examples/openai_agents_payments.py "What is the status of pi_123?"
"""

import asyncio
import os
import sys
from collections.abc import Mapping
from urllib.parse import urlsplit

from agents import Agent, RunConfig, Runner
from httpx import Timeout

from tsix._generated.payments import AuthenticatedClient
from tsix.openai_agents import PaymentRequestPolicy, payment_tools

LOOPBACK = {"127.0.0.1", "::1"}
INSTRUCTIONS = (
    "You help a merchant with TSIX payments. Use the tools to read payment status or create "
    "payment requests. Amounts are integer base units of a mint; never convert them to decimals. "
    "If a tool says an outcome is unknown, retry it with the same arguments and idempotency_key."
)


def payments_base_url(value: str) -> str:
    url = urlsplit(value)
    secure = url.scheme == "https" or (url.scheme == "http" and url.hostname in LOOPBACK)
    if not url.hostname or not secure or url.username or url.password or url.query or url.fragment:
        raise ValueError("TSIX_PAYMENTS_BASE_URL must be an HTTPS or loopback HTTP Payments endpoint")
    return value.rstrip("/")


def payment_request_policy(env: Mapping[str, str]) -> PaymentRequestPolicy | None:
    names = ("TSIX_PAYMENT_DESTINATION", "TSIX_PAYMENT_MINT", "TSIX_PAYMENT_MAX_AMOUNT")
    if not any(env.get(name) for name in names):
        return None
    destination, mint, cap = (env.get(name, "") for name in names)
    return PaymentRequestPolicy(destination=destination, max_amounts={mint: cap})


def build_agent(client: AuthenticatedClient, policy: PaymentRequestPolicy | None = None) -> Agent:
    return Agent(
        name="TSIX payments assistant",
        instructions=INSTRUCTIONS,
        tools=payment_tools(client, payment_requests=policy),
    )


async def main(prompt: str) -> None:
    token = os.environ.get("TSIX_PAYMENTS_TOKEN", "")
    if not token or any(char.isspace() for char in token):
        raise SystemExit("Set TSIX_PAYMENTS_TOKEN to a merchant key with intents:read scope.")
    base_url = payments_base_url(os.environ.get("TSIX_PAYMENTS_BASE_URL", ""))
    async with AuthenticatedClient(base_url=base_url, token=token, timeout=Timeout(10.0)) as client:
        agent = build_agent(client, payment_request_policy(os.environ))
        result = await Runner.run(agent, prompt, run_config=RunConfig(tracing_disabled=True))
    print(result.final_output)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        raise SystemExit("Usage: openai_agents_payments.py PROMPT")
    asyncio.run(main(sys.argv[1]))
