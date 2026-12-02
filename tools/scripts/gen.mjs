// Regenerates every client from contracts/ and program IDLs.
// Generators are wired in as their issues land (CP-08 Codama, PC-03 oapi-codegen,
// AP-02 hey-api, AP-03 openapi-python-client). Until then this prints the plan.
import { existsSync } from "node:fs";

const targets = [
  { source: "target/idl/tsix_agent_payments.json", output: "clients/agent-payments/{js,rust}", tool: "Codama", issue: "CP-08" },
  { source: "contracts/openapi/payments.v1.yaml", output: "services/payments-core/internal/gen", tool: "oapi-codegen", issue: "PC-03" },
  { source: "contracts/openapi/*.v1.yaml", output: "sdks/ts/src/generated", tool: "@hey-api/openapi-ts", issue: "AP-02" },
  { source: "contracts/openapi/*.v1.yaml", output: "sdks/python/src/tsix/_generated", tool: "openapi-python-client", issue: "AP-03" },
];

for (const t of targets) {
  const present = t.source.includes("*") || existsSync(t.source);
  console.log(`[gen] ${t.tool}: ${t.source} -> ${t.output} (not wired yet, ${t.issue})${present ? "" : " [source missing]"}`);
}
