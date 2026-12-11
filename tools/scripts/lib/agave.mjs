// Agave version gate for SBPF V3 programs (ADR 0051).
import { spawnSync } from "node:child_process";

export const MIN_AGAVE_MAJOR = 4;
export const AGAVE_PATH_HINT =
  'export PATH="$HOME/.local/share/solana/install/releases/4.5.0-rc.1/solana-release/bin:$HOME/.local/share/solana/install/releases/3.1.14/solana-release/bin:$PATH"';

/** Parses the version from `solana --version` or `solana-test-validator --version` output. */
export function parseAgaveVersion(text) {
  const match = /^\S+ (\d+)\.(\d+)\.(\d+)(-[0-9A-Za-z.]+)?(?:\s|$)/.exec((text ?? "").trim());
  if (!match) return undefined;
  return { major: Number(match[1]), minor: Number(match[2]), patch: Number(match[3]), text: match[0].trim() };
}

/** Throws unless `output` names Agave 4.x or later, which can deploy and run SBPF V3 programs. */
export function checkAgaveForSbpfV3(binary, output) {
  const version = parseAgaveVersion(output);
  if (!version) throw new Error(`could not read the ${binary} version from "${(output ?? "").trim()}"; is Agave on PATH?`);
  if (version.major < MIN_AGAVE_MAJOR) {
    throw new Error(
      `${version.text} cannot deploy or run the SBPF V3 programs this repository builds (ADR 0051). ` +
      `Put Agave 4.5.0-rc.1 first on PATH and keep 3.1.14 after it for cargo build-sbf:\n  ${AGAVE_PATH_HINT}`,
    );
  }
  return version;
}

export function requireAgaveForSbpfV3(binary) {
  const res = spawnSync(binary, ["--version"], { encoding: "utf8", shell: process.platform === "win32" });
  return checkAgaveForSbpfV3(binary, `${res.stdout ?? ""}${res.stderr ?? ""}`);
}
