import { spawnSync } from "node:child_process";
import { cpSync, mkdirSync, mkdtempSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

export function generatePaymentsQueries(root) {
  const service = join(root, "services", "payments-core");
  const generated = join("internal", "gen", "sqlc");
  const staging = mkdtempSync(join(tmpdir(), "tsix-sqlc-"));
  try {
    mkdirSync(join(staging, "db"));
    for (const path of ["sqlc.yaml", "db/migrations", "db/queries"]) {
      cpSync(join(service, path), join(staging, path), { recursive: true });
    }
    const sqlc = spawnSync("go", [
      "run", "github.com/sqlc-dev/sqlc/cmd/sqlc@v1.30.0",
      "generate", "-f", join(staging, "sqlc.yaml"),
    ], { cwd: root, env: { ...process.env, CGO_ENABLED: "0" }, stdio: "inherit" });
    if (sqlc.error) throw sqlc.error;
    if (sqlc.status !== 0) throw new Error("[gen] Payments Core SQL generation failed");
    rmSync(join(service, generated), { recursive: true, force: true });
    cpSync(join(staging, generated), join(service, generated), { recursive: true });
    console.log("[gen] sqlc: Payments Core migrations and queries -> services/payments-core/internal/gen/sqlc");
  } finally {
    rmSync(staging, { recursive: true, force: true });
  }
}
