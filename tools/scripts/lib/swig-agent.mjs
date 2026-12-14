// Pure helpers for tools/scripts/swig-agent-devnet.mjs (AP-04, AP-05). No I/O, so they are unit tested.
import { isAbsolute, relative, resolve, sep } from "node:path";
import { resolveCluster } from "./devnet.mjs";

export const SWIG_PROGRAM = "swigypWHEksbC64pWKwah1WTeh9JXwx8H1rJHLdbQMB";
export const TOKEN_PROGRAM = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
export const TOKEN_2022_PROGRAM = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";
export const DEVNET_GENESIS = "EtWTRABZaYq6iMfeYKouRu166VU2xqa1wcaWoxPkrZBG";
export const MAINNET_GENESIS = "5eykt4UsFv8P8NJdTREpY1vzqKqZKvdpKuc147dw2N9d";
export const SURFPOOL_URL = "http://127.0.0.1:8899";
export const AGENT_ROLE_ID = 1;

const U64_MAX = (1n << 64n) - 1n;
const ID = /^[a-z0-9][a-z0-9_-]{0,63}$/;
const BASE58 = /^[1-9A-HJ-NP-Za-km-z]{32,44}$/;

/** Resolves devnet, localnet, surfpool or an http URL. Surfpool and localnet must be loopback. */
export function resolveSwigCluster(value = "devnet") {
  if (value === "surfpool") return { name: "surfpool", url: SURFPOOL_URL };
  return resolveCluster(value);
}

/** Refuses mainnet by genesis, and anything but devnet for the devnet cluster name. */
export function checkGenesis(cluster, genesis) {
  if (genesis === MAINNET_GENESIS) throw new Error("the RPC serves mainnet-beta; refusing (AGENTS.md)");
  if (cluster.name === "devnet" && genesis !== DEVNET_GENESIS) {
    throw new Error(`${cluster.url} is not devnet (genesis ${genesis})`);
  }
}

/** Agent Control organization or agent ID. */
export function checkId(value, label) {
  if (typeof value !== "string" || !ID.test(value)) {
    throw new Error(`${label} must match ${ID} (Agent Control IDs)`);
  }
  return value;
}

export function checkAddress(value, label) {
  if (typeof value !== "string" || !BASE58.test(value)) throw new Error(`${label} must be a base58 address`);
  return value;
}

/** Parses a positive integer amount in base units. Rejects decimals, signs and values above u64. */
export function parseUnits(value, label) {
  if (typeof value !== "string" || !/^[1-9][0-9]{0,19}$/.test(value) || BigInt(value) > U64_MAX) {
    throw new Error(`${label} must be a positive integer in base units (no decimals), at most u64`);
  }
  return BigInt(value);
}

/**
 * Exactly one limit per mint: Agent Control fails a budget read closed when one role holds two
 * limits for the same mint (ADR 0049), so a TokenLimit and a TokenRecurringLimit cannot be combined.
 */
export function parseLimit({ limit, recurringLimit, windowSlots }) {
  if (limit !== undefined && recurringLimit !== undefined) {
    throw new Error("pass --limit or --recurring-limit, not both: two limits on one mint make Agent Control refuse the budget read");
  }
  if (limit !== undefined) {
    if (windowSlots !== undefined) throw new Error("--window-slots applies only to --recurring-limit");
    return { kind: "token_limit", amount: parseUnits(limit, "--limit"), windowSlots: null };
  }
  if (recurringLimit !== undefined) {
    if (windowSlots === undefined) throw new Error("--recurring-limit needs --window-slots");
    return {
      kind: "token_recurring_limit",
      amount: parseUnits(recurringLimit, "--recurring-limit"),
      windowSlots: parseUnits(windowSlots, "--window-slots"),
    };
  }
  throw new Error("pass --limit <base units> or --recurring-limit <base units> --window-slots <slots>");
}

/** `swig-encode` actions for the agent role: the spending limit plus use of the mint's token program. */
export function agentActions(mint, tokenProgram, limit) {
  const spend =
    limit.kind === "token_limit"
      ? { kind: "token_limit", mint, amount: limit.amount.toString() }
      : {
          kind: "token_recurring_limit",
          mint,
          window: limit.windowSlots.toString(),
          recurring_amount: limit.amount.toString(),
        };
  return [spend, { kind: "program", program_id: tokenProgram }];
}

/** What GET .../budget must report for a freshly created role. */
export function expectedBudget(mint, limit) {
  return {
    mint,
    limit: limit.amount.toString(),
    remaining: limit.amount.toString(),
    settled: "0",
    unresolved: "0",
    window_slots: limit.windowSlots === null ? null : limit.windowSlots.toString(),
  };
}

/** `AGENT_CONTROL_SWIG_BINDINGS` entry (ADR 0049). */
export function bindingValue({ organizationId, agentId, swig, roleId, agentAuthority }) {
  checkId(organizationId, "organization");
  checkId(agentId, "agent");
  checkAddress(swig, "swig");
  checkAddress(agentAuthority, "agent authority");
  if (!Number.isInteger(roleId) || roleId < 0) throw new Error("role id must be a non-negative integer");
  return `${organizationId}/${agentId}=${swig}#${roleId}@${agentAuthority}`;
}

/** 32-byte Swig id as the 64 hex characters `swig-encode` takes. */
export function swigIdHex(bytes) {
  if (!(bytes instanceof Uint8Array) || bytes.length !== 32) throw new TypeError("swig id must be 32 bytes");
  return Buffer.from(bytes).toString("hex");
}

/** Base units still to transfer so the Swig token account holds `target`. */
export function fundingShortfall(balance, target) {
  return balance >= target ? 0n : target - balance;
}

/** The fields that make a record describe the same wallet and policy as this request. */
const recordKey = (value) => ({
  cluster: value.cluster,
  organizationId: value.organizationId,
  agentId: value.agentId,
  mint: value.mint,
  limit: value.limit,
});

export function limitRecord(limit) {
  return {
    kind: limit.kind,
    amount: limit.amount.toString(),
    windowSlots: limit.windowSlots === null ? null : limit.windowSlots.toString(),
  };
}

/** Lists why a stored record cannot be reused for this request. Empty means reuse it. */
export function recordDifferences(record, request) {
  const want = recordKey({ ...request, limit: limitRecord(request.limit) });
  const have = recordKey(record);
  const differences = [];
  for (const field of Object.keys(want)) {
    if (JSON.stringify(have[field]) !== JSON.stringify(want[field])) {
      differences.push(`${field}: record ${JSON.stringify(have[field])} != requested ${JSON.stringify(want[field])}`);
    }
  }
  if (request.agentAuthority && record.agentAuthority !== request.agentAuthority) {
    differences.push(`agentAuthority: record ${record.agentAuthority} != requested ${request.agentAuthority}`);
  }
  if (request.requestKey && record.requestKey !== request.requestKey) {
    differences.push(`requestKey: record ${record.requestKey} != requested ${request.requestKey}`);
  }
  return differences;
}

/**
 * The request key file lives outside the repository, or under its .keys/ directory.
 * Anywhere else in the tree could be committed.
 */
export function checkRequestKeyPath(path, repoRoot) {
  return checkSecretPath(path, repoRoot, "request key");
}

/** Path segments of `target` inside `repoRoot` ([] for the root itself), or null when it is outside. */
function repoSegments(target, repoRoot) {
  const rel = relative(resolve(repoRoot), target);
  if (rel === "") return [];
  if (rel === ".." || rel.startsWith(`..${sep}`) || rel.startsWith("../") || isAbsolute(rel)) return null;
  return rel.split(/[\\/]/);
}

function checkSecretPath(path, repoRoot, label) {
  const target = resolve(path);
  const segments = repoSegments(target, repoRoot);
  if (segments === null || segments[0] === ".keys") return target;
  throw new Error(`${label} ${path} is inside the repository; keep it outside the repo or under .keys/`);
}

/** --keys-dir: under .keys/ or outside the repository, like the request key. */
export function checkKeysDir(path, repoRoot) {
  return checkSecretPath(path, repoRoot, "--keys-dir");
}

/**
 * --record: a .json file inside deploy/<cluster>/ (deploy/devnet/ on devnet). Only loopback
 * rehearsals may keep it outside the repository, in a temporary directory.
 */
export function checkRecordPath(path, repoRoot, clusterName) {
  const target = resolve(path);
  const segments = repoSegments(target, repoRoot);
  const inDeploy = segments !== null && segments.length >= 3 && segments[0] === "deploy" && segments[1] === clusterName;
  if (inDeploy && target.endsWith(".json")) return target;
  if (segments === null && clusterName !== "devnet") return target;
  throw new Error(`--record ${path} must be a .json file inside deploy/${clusterName}/`);
}

/** Agent Control registration calls for the operator: organization, then the agent. */
export function registrationRequests({ organizationId, agentId, wallet, requestKey }) {
  checkId(organizationId, "organization");
  checkId(agentId, "agent");
  return [
    { method: "PUT", path: `/v1/organizations/${organizationId}`, body: null },
    {
      method: "PUT",
      path: `/v1/organizations/${organizationId}/agents/${agentId}`,
      body: { wallet: checkAddress(wallet, "wallet"), request_key: checkAddress(requestKey, "request key") },
    },
  ];
}

/** Environment for agent-control and for the MCP server. The request key itself is never included. */
export function envLines({ cluster, rpcUrl, binding, organizationId, agentId, agentControlUrl = "http://127.0.0.1:8081" }) {
  const agentControl = [
    `AGENT_CONTROL_SOLANA_RPC_URL=${rpcUrl}`,
    `AGENT_CONTROL_SWIG_BINDINGS=${binding}`,
  ];
  if (cluster !== "devnet") agentControl.push("AGENT_CONTROL_SOLANA_LOCALNET=true");
  const mcp = [
    `TSIX_AGENT_CONTROL_BASE_URL=${agentControlUrl}`,
    `TSIX_AGENT_ORGANIZATION_ID=${organizationId}`,
    `TSIX_AGENT_ID=${agentId}`,
  ];
  return { agentControl, mcp };
}

export const RECORD_PENDING = "pending";
export const RECORD_READY = "ready";

/**
 * What one run does, from the stored record (null when none), whether the recorded Swig account
 * exists, and the Swig token account balance (null when that account does not exist).
 * A pending record is written before the create transaction is sent, so a run that failed after
 * sending resumes with the same Swig id and therefore the same Swig address instead of orphaning it.
 */
export function planProvision({ record, swigExists, balance, fund }) {
  if (typeof fund !== "bigint" || fund <= 0n) throw new TypeError("fund must be a positive bigint");
  let plan;
  if (!record) {
    plan = { writePending: true, create: true, verify: false };
  } else if (swigExists) {
    plan = { writePending: false, create: false, verify: true };
  } else if (record.status === RECORD_PENDING) {
    plan = { writePending: false, create: true, verify: false };
  } else {
    throw new Error(`recorded Swig ${record.swig} does not exist on ${record.cluster}; delete the record to create a new one`);
  }
  const held = plan.create ? 0n : balance ?? 0n;
  return { ...plan, fund: fundingShortfall(held, fund) };
}

const SWIG_HEADER_LEN = 48;
const SWIG_POSITION_LEN = 16;
const PERMISSIONS_UNBOUNDED = new Set([7, 8, 15]);

/**
 * Checks a reused Swig account against the record: owned by the Swig program, the agent role held
 * by `authority` (32 bytes), and exactly one limit, on `mint` (32 bytes), of the recorded kind and
 * size. A TokenLimit stores only what is left, so it must be at most the recorded amount; a
 * TokenRecurringLimit stores its window and limit, which must match exactly. Mirrors the Agent
 * Control decoder (services/agent-control/src/policy_mirror/swig_account.rs) for this one role.
 * Returns the problems; empty means the account matches.
 */
export function swigAccountProblems({ owner, data, roleId = AGENT_ROLE_ID, authority, mint, limit }) {
  if (owner !== SWIG_PROGRAM) return [`owner ${owner} is not the Swig program ${SWIG_PROGRAM}`];
  const bytes = Buffer.from(data);
  if (bytes.length < SWIG_HEADER_LEN) return [`account data is ${bytes.length} bytes, shorter than the Swig header`];
  if (bytes[0] !== 1) return [`discriminator ${bytes[0]} is not a Swig config account`];
  const roleCount = bytes.readUInt16LE(34);
  let cursor = SWIG_HEADER_LEN;
  let role = null;
  for (let i = 0; i < roleCount; i += 1) {
    if (cursor + SWIG_POSITION_LEN > bytes.length) return [`role ${i} is truncated`];
    const boundary = SWIG_HEADER_LEN + bytes.readUInt32LE(cursor + 12);
    const authorityLength = bytes.readUInt16LE(cursor + 2);
    const actionsStart = cursor + SWIG_POSITION_LEN + authorityLength;
    if (boundary < actionsStart || boundary > bytes.length) return [`role ${i} has a bad boundary`];
    if (bytes.readUInt32LE(cursor + 8) === roleId) {
      role = {
        authorityType: bytes.readUInt16LE(cursor),
        authority: bytes.subarray(cursor + SWIG_POSITION_LEN, actionsStart),
        numActions: bytes.readUInt16LE(cursor + 4),
        actions: bytes.subarray(actionsStart, boundary),
      };
    }
    cursor = boundary;
  }
  if (!role) return [`role ${roleId} is not in the Swig account`];
  const problems = [];
  if (role.authorityType !== 1 || role.authority.length !== 32) {
    problems.push(`role ${roleId} authority is type ${role.authorityType} (${role.authority.length} bytes), not Ed25519`);
  } else if (!role.authority.equals(Buffer.from(authority))) {
    problems.push(`role ${roleId} is held by another authority`);
  }
  const limits = [];
  let count = 0;
  for (let at = 0; at < role.actions.length; count += 1) {
    if (at + 8 > role.actions.length) return [...problems, `role ${roleId} action ${count} is truncated`];
    const permission = role.actions.readUInt16LE(at);
    const length = role.actions.readUInt16LE(at + 2);
    const end = at + 8 + length;
    if (role.actions.readUInt32LE(at + 4) !== end || end > role.actions.length) {
      return [...problems, `role ${roleId} action ${count} has a bad boundary`];
    }
    const payload = role.actions.subarray(at + 8, end);
    if (PERMISSIONS_UNBOUNDED.has(permission)) problems.push(`role ${roleId} holds unbounded permission ${permission}`);
    if (permission === 5 && length === 40) {
      limits.push({ kind: "token_limit", mint: payload.subarray(0, 32), current: payload.readBigUInt64LE(32) });
    } else if (permission === 6 && length === 64) {
      limits.push({
        kind: "token_recurring_limit",
        mint: payload.subarray(0, 32),
        windowSlots: payload.readBigUInt64LE(32),
        amount: payload.readBigUInt64LE(40),
        current: payload.readBigUInt64LE(48),
      });
    } else if (permission === 5 || permission === 6) {
      problems.push(`role ${roleId} limit action ${count} has length ${length}`);
    }
    at = end;
  }
  if (count !== role.numActions) problems.push(`role ${roleId} declares ${role.numActions} actions but holds ${count}`);
  if (limits.length !== 1) return [...problems, `role ${roleId} holds ${limits.length} limits, expected exactly one`];
  const [found] = limits;
  if (!found.mint.equals(Buffer.from(mint))) problems.push(`role ${roleId} limits another mint`);
  if (found.kind !== limit.kind) {
    problems.push(`role ${roleId} holds a ${found.kind}, the record says ${limit.kind}`);
  } else if (found.kind === "token_limit") {
    if (found.current > limit.amount) problems.push(`token_limit remaining ${found.current} exceeds the recorded ${limit.amount}`);
  } else {
    if (found.amount !== limit.amount) problems.push(`recurring limit ${found.amount} != recorded ${limit.amount}`);
    if (found.windowSlots !== limit.windowSlots) problems.push(`window ${found.windowSlots} slots != recorded ${limit.windowSlots}`);
  }
  return problems;
}

/** The record written to deploy/<cluster>/swig-agent.json. Public values only. */
export function renderRecord(fields) {
  const record = {
    status: fields.status ?? RECORD_READY,
    cluster: fields.cluster,
    updatedAt: fields.updatedAt,
    organizationId: fields.organizationId,
    agentId: fields.agentId,
    mint: fields.mint,
    tokenProgram: fields.tokenProgram,
    decimals: fields.decimals,
    limit: fields.limit,
    swigProgram: SWIG_PROGRAM,
    swigId: fields.swigId,
    swig: fields.swig,
    wallet: fields.wallet,
    walletTokenAccount: fields.walletTokenAccount,
    rootAuthority: fields.rootAuthority,
    roleId: fields.roleId,
    agentAuthority: fields.agentAuthority,
    requestKey: fields.requestKey,
    fundedUnits: fields.fundedUnits,
    binding: fields.binding,
    signatures: fields.signatures,
  };
  return `${JSON.stringify(record, null, 2)}\n`;
}
