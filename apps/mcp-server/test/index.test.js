import { test } from "node:test";
import assert from "node:assert/strict";
import { SERVER_NAME } from "../src/index.js";

test("server name is stable", () => {
  assert.equal(SERVER_NAME, "tsix-mcp");
});
