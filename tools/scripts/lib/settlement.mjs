// Pure helpers for tools/scripts/settlement-devnet.mjs (PP-01). No I/O, so they are unit tested.
import { resolveCluster } from "./devnet.mjs";

export const PROGRAM = "tsix_payments";
export const TOKEN_PROGRAM = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
export const FEE_BPS_MAX = 9999;
// Anchor discriminators: sha256("global:initialize_config") and sha256("account:PayConfig"), first 8 bytes.
export const INITIALIZE_CONFIG_DISCRIMINATOR = [208, 127, 21, 1, 194, 190, 196, 70];
export const PAY_CONFIG_DISCRIMINATOR = [46, 180, 219, 72, 57, 225, 101, 83];
// UpgradeableLoaderState::size_of_programdata_metadata(): tag, slot, authority option and key.
export const PROGRAM_DATA_HEADER = 45;

const ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

export function base58(bytes) {
  let n = 0n;
  for (const b of bytes) n = n * 256n + BigInt(b);
  let out = "";
  while (n > 0n) {
    out = ALPHABET[Number(n % 58n)] + out;
    n /= 58n;
  }
  for (const b of bytes) {
    if (b !== 0) break;
    out = `1${out}`;
  }
  return out;
}

export const isAddress = (value) => typeof value === "string" && /^[1-9A-HJ-NP-Za-km-z]{32,44}$/.test(value);

/** Fee in basis points as the program accepts it: an integer from 0 to 9999, written without sign or leading zeros. */
export function parseFeeBps(value) {
  if (typeof value !== "string" || !/^(0|[1-9]\d{0,3})$/.test(value)) {
    throw new RangeError(`--fee-bps must be an integer from 0 to ${FEE_BPS_MAX}, got ${JSON.stringify(value ?? null)}`);
  }
  return Number(value);
}

/** Validates the command line. Refuses mainnet through resolveCluster. */
export function validateOptions(opts, defaultMint) {
  const cluster = resolveCluster(opts.url);
  const feeBps = parseFeeBps(opts["fee-bps"]);
  const mint = opts.mint ?? defaultMint;
  if (!mint) throw new Error("no --mint given and no capstone test mint recorded for this cluster");
  if (!isAddress(mint)) throw new Error(`--mint ${mint} is not a base58 address`);
  const treasuryOwner = opts["treasury-owner"] ?? null;
  if (treasuryOwner !== null && !isAddress(treasuryOwner)) {
    throw new Error(`--treasury-owner ${treasuryOwner} is not a base58 address`);
  }
  return { cluster, mint, feeBps, treasuryOwner };
}

export const DEVNET_GENESIS = "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG";
export const MAINNET_GENESIS = "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d";
const LOCAL_HOSTS = ["127.0.0.1", "localhost", "[::1]"];
export const UNKNOWN_INIT_SIGNATURE = "unknown (landed after unresolved run)";

/**
 * Refuses wallets that are not keypair files. initialize_config is signed in this process,
 * so a hardware or prompt signer would fail only after deploy and treasury spent SOL.
 */
export function checkWallet(wallet) {
  if (typeof wallet !== "string" || wallet === "") throw new Error("--wallet must be a keypair file path");
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(wallet)) {
    throw new Error(`--wallet ${wallet} is a signer URI; this script needs a keypair file because it signs ` +
      "initialize_config itself (docs/runbooks/settlement-devnet.md, Prerequisites)");
  }
  return wallet;
}

/** Refuses an RPC whose genesis hash is not the cluster it claims to be. Mainnet is refused always. */
export function checkGenesis(cluster, genesisHash) {
  if (genesisHash === MAINNET_GENESIS) throw new Error(`${cluster.url} is mainnet-beta (genesis ${genesisHash}); refused (AGENTS.md)`);
  if (cluster.name === "devnet") {
    if (genesisHash !== DEVNET_GENESIS) throw new Error(`${cluster.url} has genesis ${genesisHash}, not devnet ${DEVNET_GENESIS}`);
    return;
  }
  if (cluster.name === "localnet") {
    let host;
    try {
      host = new URL(cluster.url).hostname;
    } catch {
      throw new Error(`${cluster.url} is not a valid URL`);
    }
    if (!LOCAL_HOSTS.includes(host)) throw new Error(`${cluster.url} is not a local validator (host ${host})`);
    return;
  }
  throw new Error(`unknown cluster ${cluster.name}`);
}

/** The record must name the program whose keypair this run holds. Checked before any file edit or build. */
export function checkRecordProgram(record, programId) {
  if (record?.programId && record.programId !== programId) {
    throw new Error(`the record names program ${record.programId} but the program keypair is ${programId}; restore that keypair or move the record aside`);
  }
}

/** True when the record has no real initialize_config signature for this program. */
export const needsInitSignature = (record, programId) =>
  record?.programId !== programId || !record.initSignature || record.initSignature === UNKNOWN_INIT_SIGNATURE;

/** Successful signatures from getSignaturesForAddress (newest first), oldest first. */
export const successfulOldestFirst = (entries) => entries.filter((e) => e.err === null).map((e) => e.signature).reverse();

/** True when a getTransaction (encoding "json") result is a successful initialize_config call to programId with these fees. */
export function isInitTransaction(tx, programId, feeBps) {
  if (!tx || tx.meta?.err !== null) return false;
  const { accountKeys, instructions } = tx.transaction.message;
  const data = base58(initializeConfigData(feeBps));
  return instructions.some((ix) => accountKeys[ix.programIdIndex] === programId && ix.data === data);
}

/** Rewrites the program's declare_id!, as `anchor keys sync -p tsix_payments` would. */
export function syncDeclareId(source, id) {
  const pattern = /declare_id!\("[1-9A-HJ-NP-Za-km-z]+"\);/g;
  const found = source.match(pattern) ?? [];
  if (found.length !== 1) throw new Error(`expected one declare_id! in lib.rs, found ${found.length}`);
  return source.replace(pattern, `declare_id!("${id}");`);
}

/** Sets `<program> = "<id>"` in each [programs.<cluster>] section, adding the entry or section when missing. */
export function syncAnchorToml(toml, id, program = PROGRAM, clusters = ["devnet", "localnet"]) {
  const lines = toml.replaceAll("\r\n", "\n").split("\n");
  const entry = `${program} = "${id}"`;
  const key = new RegExp(`^\\s*${program}\\s*=`);
  for (const cluster of clusters) {
    const header = lines.indexOf(`[programs.${cluster}]`);
    if (header === -1) {
      while (lines.at(-1) === "") lines.pop();
      lines.push("", `[programs.${cluster}]`, entry, "");
      continue;
    }
    let end = header + 1;
    while (end < lines.length && !lines[end].startsWith("[")) end++;
    const at = lines.slice(header + 1, end).findIndex((line) => key.test(line));
    if (at !== -1) {
      lines[header + 1 + at] = entry;
    } else {
      let last = end;
      while (last > header + 1 && lines[last - 1].trim() === "") last--;
      lines.splice(last, 0, entry);
    }
  }
  return lines.join("\n");
}

/** initialize_config instruction data: discriminator then fee_bps as u16 little endian. */
export function initializeConfigData(feeBps) {
  if (!Number.isInteger(feeBps) || feeBps < 0 || feeBps > FEE_BPS_MAX) throw new RangeError("feeBps out of range");
  return Uint8Array.from([...INITIALIZE_CONFIG_DISCRIMINATOR, feeBps & 0xff, feeBps >> 8]);
}

/** Upgradeable loader Program account: tag 2, then the ProgramData address. */
export function parseProgramAccount(bytes) {
  const view = Buffer.from(bytes);
  if (view.length < 36 || view.readUInt32LE(0) !== 2) throw new Error("not an upgradeable program account");
  return { programData: base58(view.subarray(4, 36)) };
}

/** Upgradeable loader ProgramData account: tag 3, slot, optional upgrade authority, then the ELF padded with zeros. */
export function parseProgramData(bytes) {
  const view = Buffer.from(bytes);
  if (view.length < PROGRAM_DATA_HEADER || view.readUInt32LE(0) !== 3) throw new Error("not a ProgramData account");
  return {
    slot: view.readBigUInt64LE(4),
    authority: view[12] === 1 ? base58(view.subarray(13, 45)) : null,
    elf: view.subarray(PROGRAM_DATA_HEADER),
  };
}

/** True when the deployed bytes are the local .so followed only by zero padding. */
export function programMatches(elf, so) {
  const deployed = Buffer.from(elf);
  const local = Buffer.from(so);
  return deployed.length >= local.length &&
    deployed.subarray(0, local.length).equals(local) &&
    deployed.subarray(local.length).every((b) => b === 0);
}

export function decodePayConfig(bytes) {
  const view = Buffer.from(bytes);
  if (view.length < 107 || !view.subarray(0, 8).equals(Buffer.from(PAY_CONFIG_DISCRIMINATOR))) {
    throw new Error("not a PayConfig account");
  }
  return {
    mint: base58(view.subarray(8, 40)),
    treasury: base58(view.subarray(40, 72)),
    treasuryOwner: base58(view.subarray(72, 104)),
    feeBps: view.readUInt16LE(104),
    bump: view[106],
  };
}

const CONFIG_FIELDS = ["mint", "treasury", "treasuryOwner", "feeBps"];

/** Fields where the on-chain config differs from what this run would initialize. */
export function diffConfig(expected, actual) {
  return CONFIG_FIELDS.filter((field) => expected[field] !== actual[field])
    .map((field) => ({ field, expected: expected[field], actual: actual[field] }));
}

const RECORD_FIELDS = ["programId", "upgradeAuthority", "soSha256", "configAddress", "mint", "treasury", "treasuryOwner", "feeBps"];

/** Record fields whose values this run changes (signatures and timestamps excluded). */
export function diffRecord(previous, next) {
  if (!previous) return RECORD_FIELDS.filter((field) => next[field] !== undefined && next[field] !== null);
  return RECORD_FIELDS.filter((field) => previous[field] !== next[field]);
}

/**
 * Decides which chain steps to run given the previous record and observed chain state.
 * Returns [{ name, action: "run" | "skip", reason }] for deploy, treasury and initialize,
 * and throws when the chain holds something this script must not overwrite.
 */
export function planSteps({ record, programId, wallet, expected, chain }) {
  checkRecordProgram(record, programId);
  if (!chain.mint) throw new Error(`mint ${expected.mint} does not exist on this cluster`);
  if (chain.mint.owner !== TOKEN_PROGRAM) {
    throw new Error(`mint ${expected.mint} is owned by ${chain.mint.owner}; the program supports classic SPL Token mints only (ADR 0040)`);
  }
  const steps = [];
  const program = chain.program;
  if (!program) {
    steps.push({ name: "deploy", action: "run", reason: "program not deployed" });
  } else {
    if (program.authority === null) throw new Error(`program ${programId} is immutable; it cannot be upgraded or initialized`);
    if (program.authority !== wallet) {
      throw new Error(`program ${programId} upgrade authority is ${program.authority}, not the wallet ${wallet}`);
    }
    steps.push(program.matches
      ? { name: "deploy", action: "skip", reason: "deployed program matches the local build" }
      : { name: "deploy", action: "run", reason: "deployed program differs from the local build (upgrade)" });
  }
  const treasury = chain.treasury;
  if (!treasury) {
    steps.push({ name: "treasury", action: "run", reason: "treasury token account missing" });
  } else if (treasury.mint !== expected.mint || treasury.owner !== expected.treasuryOwner) {
    throw new Error(`treasury ${expected.treasury} holds mint ${treasury.mint} for owner ${treasury.owner}`);
  } else {
    steps.push({ name: "treasury", action: "skip", reason: "treasury token account exists" });
  }
  if (!chain.config) {
    steps.push({ name: "initialize", action: "run", reason: "config not initialized" });
  } else {
    const diff = diffConfig(expected, chain.config);
    if (diff.length > 0) {
      const detail = diff.map((d) => `${d.field} is ${d.actual}, wanted ${d.expected}`).join("; ");
      throw new Error(`config is already initialized with other values (${detail}); the program has no instruction to change it`);
    }
    steps.push({ name: "initialize", action: "skip", reason: "config initialized with matching values" });
  }
  return steps;
}

/**
 * deploy/<cluster>/settlement.json. Signatures and timestamps carry over for steps this run skipped.
 * ran.initialize may carry `at` (a recovered block time, or null when unknown) instead of now.
 */
export function nextRecord(previous, facts, ran, now) {
  const same = previous?.programId === facts.programId ? previous : {};
  return {
    cluster: facts.cluster,
    programId: facts.programId,
    upgradeAuthority: facts.upgradeAuthority,
    programDataAddress: facts.programDataAddress,
    soSha256: facts.soSha256,
    configAddress: facts.configAddress,
    mint: facts.mint,
    decimals: facts.decimals,
    treasury: facts.treasury,
    treasuryOwner: facts.treasuryOwner,
    feeBps: facts.feeBps,
    deploySignature: ran.deploy?.signature ?? same.deploySignature ?? null,
    deployedAt: ran.deploy ? now : same.deployedAt ?? null,
    initSignature: ran.initialize?.signature ?? same.initSignature ?? null,
    initializedAt: ran.initialize ? ("at" in ran.initialize ? ran.initialize.at : now) : same.initializedAt ?? null,
    updatedAt: now,
  };
}
