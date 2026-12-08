// Emits inspection fixtures with @solana/kit, an encoder independent of the Rust decoder.
// Run from the repo root after `mise run setup`:
//   node services/agent-control/tests/fixtures/inspection/generate.mjs
import { readFileSync, writeFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { dirname, join } from 'node:path';

const require = createRequire(new URL('../../../../../apps/capstone-cli/package.json', import.meta.url));
const kit = require('@solana/kit');
const {
  AccountRole,
  appendTransactionMessageInstructions,
  compileTransactionMessage,
  compressTransactionMessageUsingAddressLookupTables,
  createTransactionMessage,
  getAddressDecoder,
  getBase58Decoder,
  getBase64Decoder,
  getCompiledTransactionMessageEncoder,
  getStructEncoder,
  getTransactionEncoder,
  getU32Encoder,
  getU64Encoder,
  getU8Encoder,
  pipe,
  setTransactionMessageComputeUnitLimit,
  setTransactionMessageComputeUnitPrice,
  setTransactionMessageFeePayer,
  setTransactionMessageLifetimeUsingBlockhash,
} = kit;

const KIT_VERSION = JSON.parse(
  readFileSync(join(dirname(require.resolve('@solana/kit')), '..', 'package.json'), 'utf8'),
).version;
const TOKEN = 'TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA';
const TOKEN_2022 = 'TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb';
const MEMO = 'MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr';
const COMPUTE_BUDGET = 'ComputeBudget111111111111111111111111111111';

const filled = (byte) => new Uint8Array(32).fill(byte);
const address = (byte) => getAddressDecoder().decode(filled(byte));
const base58 = (bytes) => getBase58Decoder().decode(bytes);
const base64 = (bytes) => getBase64Decoder().decode(bytes);

const PAYER = address(1);
const SOURCE = address(2);
const DESTINATION = address(3);
const MINT = address(4);
const OTHER_MINT = address(5);
const OTHER_DESTINATION = address(6);
const OTHER_AUTHORITY = address(7);
const LOOKUP_TABLE = address(8);
const OTHER_SOURCE = address(9);
const BLOCKHASH = base58(filled(0x11));
const AMOUNT = 2_500_000n;
const DECIMALS = 6;

const transferData = getStructEncoder([['discriminator', getU8Encoder()], ['amount', getU64Encoder()]]);
const transferCheckedData = getStructEncoder([
  ['discriminator', getU8Encoder()],
  ['amount', getU64Encoder()],
  ['decimals', getU8Encoder()],
]);

const u32Data = getStructEncoder([['discriminator', getU8Encoder()], ['value', getU32Encoder()]]);
const u64Data = getStructEncoder([['discriminator', getU8Encoder()], ['value', getU64Encoder()]]);
const budgetInstruction = (data) => ({ programAddress: COMPUTE_BUDGET, accounts: [], data });
const requestHeapFrame = (bytes) => budgetInstruction(u32Data.encode({ discriminator: 1, value: bytes }));
const unitLimit = (units) => budgetInstruction(u32Data.encode({ discriminator: 2, value: units }));
const unitPrice = (microLamports) => budgetInstruction(u64Data.encode({ discriminator: 3, value: microLamports }));

const writable = (a) => ({ address: a, role: AccountRole.WRITABLE });
const readonly = (a) => ({ address: a, role: AccountRole.READONLY });
const signer = (a) => ({ address: a, role: AccountRole.READONLY_SIGNER });

function transfer({ program = TOKEN, source = SOURCE, destination = DESTINATION, authority = PAYER, amount = AMOUNT } = {}) {
  return {
    programAddress: program,
    accounts: [writable(source), writable(destination), signer(authority)],
    data: transferData.encode({ discriminator: 3, amount }),
  };
}

function transferChecked({
  program = TOKEN,
  source = SOURCE,
  mint = MINT,
  destination = DESTINATION,
  authority = PAYER,
  amount = AMOUNT,
  decimals = DECIMALS,
} = {}) {
  return {
    programAddress: program,
    accounts: [writable(source), readonly(mint), writable(destination), signer(authority)],
    data: transferCheckedData.encode({ discriminator: 12, amount, decimals }),
  };
}

function message(version, instructions, budget, feePayer = PAYER) {
  const built = pipe(
    createTransactionMessage({ version }),
    (m) => setTransactionMessageFeePayer(feePayer, m),
    (m) => setTransactionMessageLifetimeUsingBlockhash({ blockhash: BLOCKHASH, lastValidBlockHeight: 0n }, m),
    (m) => appendTransactionMessageInstructions(instructions, m),
  );
  if (!budget) return built;
  return pipe(
    built,
    (m) => setTransactionMessageComputeUnitLimit(40_000, m),
    (m) => setTransactionMessageComputeUnitPrice(1_000n, m),
  );
}

function signatureFor(index) {
  return new Uint8Array(64).map((_, i) => (index * 64 + i + 1) & 0xff);
}

function encode(compiled) {
  const messageBytes = getCompiledTransactionMessageEncoder().encode(compiled);
  const signers = compiled.staticAccounts.slice(0, compiled.header.numSignerAccounts);
  const signatures = Object.fromEntries(signers.map((a, i) => [a, i === 0 ? signatureFor(i) : null]));
  const wire = getTransactionEncoder().encode({ messageBytes, signatures });
  const expectedSignatures = signers.map((_, i) => base64(i === 0 ? signatureFor(i) : new Uint8Array(64)));
  return { wire, expectedSignatures };
}

function describe(compiled) {
  return {
    version: compiled.version,
    header: {
      num_required_signatures: compiled.header.numSignerAccounts,
      num_readonly_signed: compiled.header.numReadonlySignerAccounts,
      num_readonly_unsigned: compiled.header.numReadonlyNonSignerAccounts,
    },
    static_accounts: compiled.staticAccounts,
    recent_blockhash: compiled.lifetimeToken,
    instructions: compiled.instructions.map((ix) => ({
      program_id_index: ix.programAddressIndex,
      accounts: ix.accountIndices ?? [],
      data_base64: base64(ix.data ?? new Uint8Array()),
    })),
    address_table_lookups: (compiled.addressTableLookups ?? []).map((l) => ({
      account_key: l.lookupTableAddress,
      writable_indexes: l.writableIndexes,
      readonly_indexes: l.readonlyIndexes,
    })),
  };
}

const intent = {
  payer: PAYER,
  source_token_account: SOURCE,
  destination_token_account: DESTINATION,
  mint: MINT,
  amount: AMOUNT.toString(),
  decimals: DECIMALS,
};
const MAX_PRIORITY_FEE = '1000';
const policy = { mints: [{ mint: MINT, per_payment_limit: '10000000' }], max_priority_fee_lamports: MAX_PRIORITY_FEE };
const feeCap = (lamports) => ({ ...policy, max_priority_fee_lamports: lamports });

function fixture(name, version, instructions, options = {}) {
  let built = message(version, instructions, options.budget, options.feePayer);
  if (options.lookupTable) {
    built = compressTransactionMessageUsingAddressLookupTables(built, { [LOOKUP_TABLE]: options.lookupTable });
  }
  let compiled = compileTransactionMessage(built);
  if (options.patch) compiled = options.patch(compiled);
  const { wire, expectedSignatures } = encode(compiled);
  return {
    name,
    wire_base64: base64(wire),
    intent: { ...intent, ...options.intent },
    policy: options.policy ?? policy,
    expected: { signatures: expectedSignatures, message: describe(compiled) },
  };
}

function programFromLookupTable(compiled) {
  const lookupIndex = compiled.staticAccounts.length;
  return {
    ...compiled,
    instructions: compiled.instructions.map((ix, i) => (i === 0 ? { ...ix, programAddressIndex: lookupIndex } : ix)),
  };
}

const cases = [
  fixture('allow_legacy_transfer_checked', 'legacy', [transferChecked()], { budget: true }),
  fixture('allow_v0_token_2022_transfer_checked', 0, [transferChecked({ program: TOKEN_2022 })], { budget: true }),
  fixture('deny_unknown_program', 'legacy', [
    transferChecked(),
    { programAddress: MEMO, accounts: [], data: new TextEncoder().encode('memo') },
  ]),
  fixture('deny_program_from_lookup_table', 0, [transferChecked()], {
    budget: true,
    lookupTable: [DESTINATION],
    patch: programFromLookupTable,
  }),
  fixture('deny_account_from_lookup_table', 0, [transferChecked()], { lookupTable: [DESTINATION] }),
  fixture('deny_amount_mismatch', 'legacy', [transferChecked({ amount: AMOUNT + 1n })]),
  fixture('deny_mint_mismatch', 'legacy', [transferChecked({ mint: OTHER_MINT })]),
  fixture('deny_decimals_mismatch', 'legacy', [transferChecked({ decimals: DECIMALS + 1 })]),
  fixture('deny_destination_mismatch', 'legacy', [transferChecked({ destination: OTHER_DESTINATION })]),
  fixture('deny_source_mismatch', 'legacy', [transferChecked({ source: OTHER_SOURCE })]),
  fixture('deny_authority_not_payer', 'legacy', [transferChecked({ authority: OTHER_AUTHORITY })]),
  fixture('deny_multiple_transfers', 'legacy', [transferChecked(), transferChecked({ amount: 1n })]),
  fixture('deny_plain_transfer', 'legacy', [transfer()], { budget: true }),
  fixture('deny_no_transfer', 'legacy', [], { budget: true }),
  fixture('deny_unsupported_token_instruction', 'legacy', [
    {
      programAddress: TOKEN,
      accounts: [writable(SOURCE), readonly(OTHER_AUTHORITY), signer(PAYER)],
      data: transferData.encode({ discriminator: 4, amount: AMOUNT }),
    },
  ]),
  fixture('deny_malformed_transfer_data', 'legacy', [
    { ...transferChecked(), data: transferChecked().data.slice(0, 9) },
  ]),
  fixture('deny_mint_not_allowed', 'legacy', [transferChecked()], {
    policy: { ...policy, mints: [{ mint: OTHER_MINT, per_payment_limit: '10000000' }] },
  }),
  fixture('deny_amount_above_limit', 'legacy', [transferChecked()], {
    policy: { ...policy, mints: [{ mint: MINT, per_payment_limit: (AMOUNT - 1n).toString() }] },
  }),
  fixture('deny_wrong_fee_payer', 'legacy', [transferChecked()], { budget: true, feePayer: OTHER_AUTHORITY }),
  fixture('deny_duplicate_compute_unit_price', 'legacy', [
    unitLimit(40_000),
    unitPrice(1_000n),
    unitPrice(1n),
    transferChecked(),
  ]),
  fixture('deny_request_heap_frame', 'legacy', [requestHeapFrame(64 * 1024), transferChecked()]),
  fixture('allow_priority_fee_at_cap', 'legacy', [transferChecked()], { budget: true, policy: feeCap('40') }),
  fixture('deny_priority_fee_above_cap', 'legacy', [transferChecked()], { budget: true, policy: feeCap('39') }),
  fixture('allow_default_limit_fee_at_cap', 'legacy', [unitPrice(1_000n), transferChecked()], { policy: feeCap('400') }),
  fixture('deny_default_limit_fee_above_cap', 'legacy', [unitPrice(1_000n), transferChecked()], { policy: feeCap('399') }),
  fixture('deny_compute_unit_price_overflow', 'legacy', [
    unitLimit(0xffff_ffff),
    unitPrice(0xffff_ffff_ffff_ffffn),
    transferChecked(),
  ]),
];

const out = new URL('./fixtures.json', import.meta.url);
writeFileSync(out, `${JSON.stringify({ generator: `@solana/kit ${KIT_VERSION}`, cases }, null, 2)}\n`);
console.log(`wrote ${cases.length} cases to ${out.pathname}`);
