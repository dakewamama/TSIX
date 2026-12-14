import { generateText, stepCountIs } from "ai";
import { MockLanguageModelV4 } from "ai/test";
import { createTsixTools } from "@tsix/sdk/vercel-ai";

const usage = {
  inputTokens: { total: 0, noCache: 0, cacheRead: 0, cacheWrite: 0 },
  outputTokens: { total: 0, text: 0, reasoning: 0 },
};

function lastToolOutput(prompt) {
  const part = prompt.at(-1)?.role === "tool" ? prompt.at(-1).content.at(-1) : undefined;
  return part?.type === "tool-result" ? part.output : undefined;
}

function scriptedModel({ amount, asset, destination, idempotencyKey }) {
  return new MockLanguageModelV4({
    doGenerate: async ({ prompt }) => {
      const output = lastToolOutput(prompt);
      const step = prompt.filter(({ role }) => role === "tool").length;
      const call = (toolName, input) => ({
        content: [{ type: "tool-call", toolCallId: `call_${step}`, toolName, input: JSON.stringify(input) }],
        finishReason: { unified: "tool-calls", raw: undefined },
        usage,
      });
      if (step === 0) {
        return call("create_payment_intent", { amount, asset, destination, idempotency_key: idempotencyKey });
      }
      if (step === 1 && output?.type === "json") {
        return call("get_payment_status", { intent_id: output.value.intent_id });
      }
      const text = output?.type === "json" ? `Payment intent ${output.value.intent_id} is ${output.value.status}.` : output?.value;
      return { content: [{ type: "text", text: String(text) }], finishReason: { unified: "stop", raw: undefined }, usage };
    },
  });
}

const env = process.env;
const required = ["TSIX_PAYMENTS_BASE_URL", "TSIX_PAYMENTS_READ_TOKEN", "TSIX_PAYMENTS_WRITE_TOKEN", "TSIX_EXAMPLE_MINT", "TSIX_EXAMPLE_DESTINATION"];
const missing = required.filter((name) => !env[name]);
if (missing.length > 0) {
  console.error(`Set ${missing.join(", ")}.`);
  process.exit(1);
}

const amount = env.TSIX_EXAMPLE_AMOUNT ?? "1000";
const tools = createTsixTools({
  baseUrl: env.TSIX_PAYMENTS_BASE_URL,
  token: env.TSIX_PAYMENTS_READ_TOKEN,
  paymentRequests: {
    token: env.TSIX_PAYMENTS_WRITE_TOKEN,
    network: "solana-devnet",
    assets: [{ mint: env.TSIX_EXAMPLE_MINT, maxAmount: amount }],
    destinations: [env.TSIX_EXAMPLE_DESTINATION],
  },
});

const result = await generateText({
  model: scriptedModel({
    amount,
    asset: env.TSIX_EXAMPLE_MINT,
    destination: env.TSIX_EXAMPLE_DESTINATION,
    idempotencyKey: env.TSIX_EXAMPLE_IDEMPOTENCY_KEY ?? crypto.randomUUID(),
  }),
  tools,
  stopWhen: stepCountIs(3),
  prompt: "Request a devnet payment for the configured asset and report its status.",
});
console.log(result.text);
