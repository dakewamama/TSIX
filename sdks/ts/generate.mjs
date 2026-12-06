import { createClient } from "@hey-api/openapi-ts";
import { join } from "node:path";

export async function generateTypeScriptClients(root) {
  for (const service of ["agent-control", "payments"]) {
    await createClient({
      input: join(root, "contracts", "openapi", `${service}.v1.yaml`),
      output: {
        path: join(root, "sdks", "ts", "src", "generated", service),
        importFileExtension: ".js",
      },
      plugins: ["@hey-api/client-fetch", "@hey-api/typescript", "@hey-api/sdk"],
    });
  }
}
