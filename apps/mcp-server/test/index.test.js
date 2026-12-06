import { test } from "node:test";
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { EventEmitter, once } from "node:events";
import { createServer } from "node:http";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { Client } from "@modelcontextprotocol/client";
import { StdioClientTransport } from "@modelcontextprotocol/client/stdio";

const entry = fileURLToPath(new URL("../src/stdio.js", import.meta.url));
const fixtureToken = "payment-read-test-fixture";

test("stdio rejects an insecure remote Payments URL before starting", async () => {
  await assert.rejects(promisify(execFile)(process.execPath, [entry], {
    env: { TSIX_PAYMENTS_BASE_URL: "http://payments.example", TSIX_PAYMENTS_READ_TOKEN: fixtureToken },
    timeout: 5_000,
  }), (error) => {
    assert.equal(error.code, 1);
    assert.equal(error.stdout, "");
    assert.match(error.stderr, /Set TSIX_PAYMENTS_BASE_URL/);
    assert.ok(!error.stderr.includes(fixtureToken));
    return true;
  });
});

for (const era of ["legacy", "modern"]) {
  test(`stdio exposes read-only payment status to a ${era} client`, { timeout: 15_000 }, async (t) => {
    const requests = [];
    const slowRequest = new EventEmitter();
    const payments = createServer((request, response) => {
      requests.push([request.method, request.url, request.headers.authorization]);
      response.setHeader("Content-Type", "application/json");
      if (request.url === "/v1/payment_intents/pi_slow") {
        response.once("close", () => slowRequest.emit("closed"));
        slowRequest.emit("started");
        return;
      }
      if (request.url === "/v1/payment_intents/pi_waiting") {
        response.end(JSON.stringify({
          intent: { intent_id: "pi_waiting", organization_id: "org_private" },
          status: "requires_payment",
        }));
        return;
      }
      response.statusCode = 501;
      response.end(JSON.stringify({ code: "payment_intents_unavailable", message: fixtureToken }));
    }).listen(0, "127.0.0.1");
    t.after(() => payments.close());
    await once(payments, "listening");

    const client = new Client({ name: "tsix-stdio-test", version: "1.0.0" }, {
      versionNegotiation: { mode: era === "legacy" ? "legacy" : { pin: "2026-07-28" } },
    });
    t.after(() => client.close());
    await client.connect(new StdioClientTransport({
      command: process.execPath,
      args: [entry],
      env: {
        TSIX_PAYMENTS_BASE_URL: `http://127.0.0.1:${payments.address().port}`,
        TSIX_PAYMENTS_READ_TOKEN: fixtureToken,
      },
    }));
    assert.equal(client.getProtocolEra(), era);
    const { tools } = await client.listTools();
    assert.deepEqual(tools.map(({ name, annotations }) => [name, annotations.readOnlyHint]), [
      ["get_payment_status", true],
    ]);

    const call = (intent_id, options) => client.callTool({ name: "get_payment_status", arguments: { intent_id } }, options);
    const status = await call("pi_waiting");
    assert.ok(!status.isError, JSON.stringify({ status, paths: requests.map(([, path]) => path) }));
    assert.deepEqual(status.structuredContent, { intent_id: "pi_waiting", status: "requires_payment" });
    assert.deepEqual(JSON.parse(status.content[0].text), status.structuredContent);

    const unavailable = await call("pi_unavailable");
    assert.equal(unavailable.isError, true);
    assert.equal(unavailable.content[0].text, "This Payments deployment does not provide intent status.");

    const invalid = await call("bad id");
    assert.equal(invalid.isError, true);
    assert.deepEqual(requests, [
      ["GET", "/v1/payment_intents/pi_waiting", `Bearer ${fixtureToken}`],
      ["GET", "/v1/payment_intents/pi_unavailable", `Bearer ${fixtureToken}`],
    ]);

    const cancel = new AbortController();
    const started = once(slowRequest, "started");
    const pending = assert.rejects(call("pi_slow", { signal: cancel.signal }));
    await started;
    const closed = once(slowRequest, "closed", { signal: AbortSignal.timeout(3_000) });
    cancel.abort();
    await Promise.all([pending, closed]);
  });
}
