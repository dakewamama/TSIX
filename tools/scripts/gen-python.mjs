import { spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve, sep } from "node:path";

const generator = "openapi-python-client==0.29.1";
const formatter = "ruff==0.15.7";
const contracts = [
  { source: "agent-control.v1.yaml", module: "agent_control" },
  { source: "payments.v1.yaml", module: "payments" },
];

export function generatePythonClients(root) {
  const target = resolve(root, "sdks/python/src/tsix/_generated");
  if (!target.startsWith(resolve(root) + sep)) {
    throw new Error("[gen] Python SDK target must be inside the workspace");
  }
  const staging = mkdtempSync(join(tmpdir(), "tsix-openapi-python-"));
  try {
    const config = join(staging, "openapi.json");
    const generated = join(staging, "_generated");
    for (const contract of contracts) {
      const source = join("contracts", "openapi", contract.source);
      writeFileSync(config, JSON.stringify({
        package_name_override: contract.module,
        content_type_overrides: { "application/yaml": "text/plain" },
        post_hooks: [
          "ruff check . --isolated --no-cache --fix-only --extend-select=I",
          "ruff format . --isolated --no-cache",
        ],
      }));
      const result = spawnSync(
        "uv",
        [
          "tool", "run", "--python", "3.11", "--no-env-file", "--from", generator, "--with", formatter,
          "openapi-python-client", "generate", "--meta", "none", "--config", config,
          "--path", source, "--output-path", join(generated, contract.module),
        ],
        {
          cwd: root,
          env: { ...process.env, PYTHONHASHSEED: "0" },
          stdio: "inherit",
        },
      );
      if (result.error) throw result.error;
      if (result.status !== 0) throw new Error(`[gen] Python client generation failed for ${source}`);
      console.log(`[gen] openapi-python-client: ${source} -> sdks/python/src/tsix/_generated/${contract.module}`);
    }
    writeFileSync(join(generated, "__init__.py"), '"""Generated API clients. Regenerate with `mise run gen`."""\n');
    for (const entry of readdirSync(generated, { recursive: true, withFileTypes: true })) {
      if (entry.isFile() && entry.name.endsWith(".py")) {
        const path = join(entry.parentPath, entry.name);
        const content = readFileSync(path, "utf8");
        writeFileSync(path, content.replaceAll("\r\n", "\n"));
      }
    }
    rmSync(target, { recursive: true, force: true });
    cpSync(generated, target, { recursive: true });
  } finally {
    rmSync(staging, { recursive: true, force: true });
  }
}
