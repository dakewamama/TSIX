// Pure helpers for tools/scripts/mirror-mints.mjs (PP-04). No I/O, so they are unit tested.

export const TOKEN_PROGRAM = "TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA";
export const TOKEN_2022_PROGRAM = "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb";

// Verified against mainnet on 2026-12-09. USDG uses Token-2022 and carries the
// hook extension with no program id, so a mirror does not need a hook program.
export const MIRROR_SPECS = {
  USDT: {
    label: "USDT",
    source: "Es9vMFrzaCERmJfrF4H2FYD4KCoNkY11McCe8BenwNYB",
    program: TOKEN_PROGRAM,
    decimals: 6,
    freezeAuthority: true,
    extensions: [],
    metadata: null,
  },
  USDG: {
    label: "USDG",
    source: "2u1tszSeqZ3qBWF3uNGPFc8TzMk2tdiwknnRMWGWjGWH",
    program: TOKEN_2022_PROGRAM,
    decimals: 6,
    freezeAuthority: true,
    confidentialApproval: "manual",
    extensions: [
      "mintCloseAuthority",
      "permanentDelegate",
      "transferFeeConfig",
      "confidentialTransferMint",
      "confidentialTransferFeeConfig",
      "transferHook",
      "metadataPointer",
      "tokenMetadata",
    ],
    metadata: {
      name: "Global Dollar",
      symbol: "USDG",
      uri: "https://token-metadata.paxos.com/usdg_metadata/prod/solana/usdg_metadata.json",
    },
  },
};

const asString = (value) => (value === null || value === undefined ? null : String(value));
const fee = (value) => ({
  basisPoints: asString(value?.transferFeeBasisPoints),
  maximumFee: asString(value?.maximumFee),
});

// Extension fields that describe behavior. Authorities and epochs differ between
// a real mint and a mirror, so they are deliberately not compared.
const extensionShape = (extension, state, mintAddress) => {
  switch (extension) {
    case "transferFeeConfig":
      return { older: fee(state.olderTransferFee), newer: fee(state.newerTransferFee) };
    case "confidentialTransferMint":
      return { autoApproveNewAccounts: state.autoApproveNewAccounts === true };
    case "confidentialTransferFeeConfig":
      return { harvestToMintEnabled: state.harvestToMintEnabled === true };
    case "transferHook":
      return { programId: state.programId ?? null };
    case "metadataPointer":
      return { pointsToSelf: state.metadataAddress === mintAddress };
    case "tokenMetadata":
      return {
        name: state.name ?? null,
        symbol: state.symbol ?? null,
        uri: state.uri ?? null,
        additionalMetadata: Array.isArray(state.additionalMetadata) ? state.additionalMetadata.length : 0,
      };
    default:
      return {};
  }
};

/** Normalizes `spl-token display --output json` into the fields that must match. */
export function normalizeMint(display) {
  if (!display || typeof display !== "object") throw new TypeError("mint display must be an object");
  if (typeof display.address !== "string") throw new TypeError("mint display has no address");
  const extensions = (display.extensions ?? []).map(({ extension, state }) => ({
    extension,
    state: extensionShape(extension, state ?? {}, display.address),
  }));
  extensions.sort((a, b) => a.extension.localeCompare(b.extension));
  return {
    address: display.address,
    programId: display.programId,
    decimals: display.decimals,
    mintAuthority: display.mintAuthority !== null && display.mintAuthority !== undefined,
    freezeAuthority: display.freezeAuthority !== null && display.freezeAuthority !== undefined,
    extensions,
  };
}

const sameJson = (a, b) => JSON.stringify(a) === JSON.stringify(b);

/** Returns a list of differences between a source mint and its mirror. Empty means equal. */
export function compareMints(source, mirror) {
  const left = normalizeMint(source);
  const right = normalizeMint(mirror);
  const differences = [];
  for (const field of ["programId", "decimals", "mintAuthority", "freezeAuthority"]) {
    if (!sameJson(left[field], right[field])) {
      differences.push(`${field}: source ${left[field]} != mirror ${right[field]}`);
    }
  }

  const sourceExtensions = new Map(left.extensions.map((entry) => [entry.extension, entry.state]));
  const mirrorExtensions = new Map(right.extensions.map((entry) => [entry.extension, entry.state]));
  for (const name of sourceExtensions.keys()) {
    if (!mirrorExtensions.has(name)) differences.push(`extension ${name}: missing from mirror`);
  }
  for (const name of mirrorExtensions.keys()) {
    if (!sourceExtensions.has(name)) differences.push(`extension ${name}: not in source`);
  }
  for (const [name, state] of sourceExtensions) {
    if (mirrorExtensions.has(name) && !sameJson(state, mirrorExtensions.get(name))) {
      differences.push(`extension ${name}: source ${JSON.stringify(state)} != mirror ${JSON.stringify(mirrorExtensions.get(name))}`);
    }
  }
  return differences;
}

/** Verifies a mint against the PP-04 spec, independent of a live source read. */
export function compareMintToSpec(display, spec) {
  const shape = normalizeMint(display);
  const differences = [];
  if (shape.programId !== spec.program) differences.push(`programId: expected ${spec.program} != ${shape.programId}`);
  if (shape.decimals !== spec.decimals) differences.push(`decimals: expected ${spec.decimals} != ${shape.decimals}`);
  if (spec.freezeAuthority && !shape.freezeAuthority) differences.push("freezeAuthority: expected present");
  const names = shape.extensions.map((entry) => entry.extension).sort();
  const expected = [...spec.extensions].sort();
  if (!sameJson(names, expected)) {
    differences.push(`extensions: expected ${JSON.stringify(expected)} != ${JSON.stringify(names)}`);
  }
  if (spec.metadata) {
    const metadata = shape.extensions.find((entry) => entry.extension === "tokenMetadata")?.state;
    if (!metadata || metadata.name !== spec.metadata.name || metadata.symbol !== spec.metadata.symbol || metadata.uri !== spec.metadata.uri) {
      differences.push(`tokenMetadata: expected ${JSON.stringify(spec.metadata)} != ${JSON.stringify(metadata)}`);
    }
  }
  return differences;
}

export function createTokenArgs(spec, { mintKeypair, owner, wallet, url }) {
  const args = ["create-token"];
  if (spec.program === TOKEN_2022_PROGRAM) args.push("--program-2022");
  args.push("--decimals", String(spec.decimals), "--enable-freeze", "--mint-authority", owner, "--fee-payer", wallet, "--url", url);
  if (spec.program === TOKEN_2022_PROGRAM) {
    args.push(
      "--enable-close",
      "--enable-permanent-delegate",
      "--enable-confidential-transfers",
      spec.confidentialApproval,
      "--enable-metadata",
      "--enable-transfer-hook",
      "--transfer-fee-basis-points",
      "0",
      "--transfer-fee-maximum-fee",
      "0",
    );
  }
  args.push("--output", "json", mintKeypair);
  return args;
}

export function initializeMetadataArgs(spec, { mint, authority, url }) {
  if (!spec.metadata) return null;
  return [
    "initialize-metadata",
    mint,
    spec.metadata.name,
    spec.metadata.symbol,
    spec.metadata.uri,
    "--mint-authority",
    authority,
    "--url",
    url,
    "--output",
    "json",
  ];
}

export function displayArgs(address, url) {
  return ["display", address, "--url", url, "--output", "json"];
}

/** Reads the address from `spl-token --output json` command output. */
export function commandAddress(stdout) {
  const parsed = JSON.parse(stdout);
  return parsed.commandOutput?.address ?? parsed.address ?? null;
}
