import {
  createPaymentIntent as sendPaymentIntent,
  type CreatePaymentIntentData,
  type Options,
} from "./generated/payments/index.js";

export * from "./generated/payments/index.js";

type CreateOptions<ThrowOnError extends boolean> =
  Omit<Options<CreatePaymentIntentData, ThrowOnError>, "headers"> & {
    headers?: Partial<Options<CreatePaymentIntentData, ThrowOnError>["headers"]>;
  };

/** Creates an intent. For retries, supply the same Idempotency-Key and body. */
export function createPaymentIntent<ThrowOnError extends boolean = false>(
  options: CreateOptions<ThrowOnError>,
) {
  const headers = options.headers ?? {};
  const key = Object.entries(headers).find(
    ([name, value]) => name.toLowerCase() === "idempotency-key" && typeof value === "string",
  )?.[1];
  return sendPaymentIntent<ThrowOnError>({
    ...options,
    headers: {
      ...headers,
      "Idempotency-Key": typeof key === "string" ? key : crypto.randomUUID(),
    },
  });
}
