import assert from "node:assert/strict";
import {
  AccountRole,
  address,
  appendTransactionMessageInstruction,
  createTransactionMessage,
  generateKeyPairSigner,
  getAddressEncoder,
  getBase58Decoder,
  getBase64EncodedWireTransaction,
  getProgramDerivedAddress,
  setTransactionMessageFeePayerSigner,
  setTransactionMessageLifetimeUsingBlockhash,
  signTransactionMessageWithSigners,
} from "@solana/kit";

const tokenProgram = address("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");
const associatedTokenProgram = address("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");

export { generateKeyPairSigner };

export async function associatedTokenAccount(owner, mint) {
  const encoder = getAddressEncoder();
  const [account] = await getProgramDerivedAddress({
    programAddress: associatedTokenProgram,
    seeds: [encoder.encode(owner), encoder.encode(tokenProgram), encoder.encode(mint)],
  });
  return account;
}

export async function runDirectBaseline({ rpc, waitFor, owner, merchant, mint, source, destination, amount, decimals }) {
  const { address: reference } = await generateKeyPairSigner();
  const scale = 10n ** BigInt(decimals);
  const fraction = (amount % scale).toString().padStart(decimals, "0");
  const request = new URL(`solana:${merchant}`);
  request.searchParams.set("amount", `${amount / scale}.${fraction}`);
  request.searchParams.set("spl-token", mint);
  request.searchParams.set("reference", reference);

  const data = Buffer.alloc(10);
  data.writeUInt8(12);
  data.writeBigUInt64LE(amount, 1);
  data.writeUInt8(decimals, 9);
  const instruction = {
    programAddress: tokenProgram,
    accounts: [
      { address: source, role: AccountRole.WRITABLE },
      { address: mint, role: AccountRole.READONLY },
      { address: destination, role: AccountRole.WRITABLE },
      { address: owner.address, role: AccountRole.READONLY_SIGNER, signer: owner },
      { address: reference, role: AccountRole.READONLY },
    ],
    data,
  };

  async function send() {
    const { value: lifetime } = await rpc("getLatestBlockhash", [{ commitment: "confirmed" }]);
    const message = createTransactionMessage({ version: "legacy" });
    const payer = setTransactionMessageFeePayerSigner(owner, message);
    const live = setTransactionMessageLifetimeUsingBlockhash({
      ...lifetime, lastValidBlockHeight: BigInt(lifetime.lastValidBlockHeight),
    }, payer);
    const signed = await signTransactionMessageWithSigners(appendTransactionMessageInstruction(instruction, live));
    const signature = await rpc("sendTransaction", [getBase64EncodedWireTransaction(signed), {
      encoding: "base64", preflightCommitment: "confirmed",
    }]);
    await waitFor(async () => (await rpc("getSignatureStatuses", [[signature]])).value[0]?.confirmationStatus === "finalized", "direct transfer finality");
    const tx = await rpc("getTransaction", [signature, { commitment: "finalized", encoding: "json" }]);
    assert.equal(tx.meta.err, null);
    const { accountKeys, header, instructions } = tx.transaction.message;
    const referenceIndex = accountKeys.indexOf(reference);
    assert.ok(referenceIndex >= accountKeys.length - header.numReadonlyUnsignedAccounts);
    assert.equal(instructions.length, 1);
    assert.equal(accountKeys[instructions[0].programIdIndex], tokenProgram);
    assert.deepEqual(instructions[0].accounts.map((index) => accountKeys[index]),
      [source, mint, destination, owner.address, reference]);
    assert.equal(instructions[0].data, getBase58Decoder().decode(data));
    const tokenBalance = (balances, account, accountOwner) => {
      const found = balances.find((balance) => accountKeys[balance.accountIndex] === account);
      assert.equal(found.mint, mint);
      assert.equal(found.owner, accountOwner);
      return BigInt(found.uiTokenAmount.amount);
    };
    const delta = (account, accountOwner) => tokenBalance(tx.meta.postTokenBalances, account, accountOwner)
      - tokenBalance(tx.meta.preTokenBalances, account, accountOwner);
    const sourceDelta = delta(source, owner.address);
    const destinationDelta = delta(destination, merchant);
    assert.equal(sourceDelta, -amount);
    assert.equal(destinationDelta, amount);
    return {
      signature, slot: tx.slot, outcome: "finalized",
      sourceDelta: sourceDelta.toString(), destinationDelta: destinationDelta.toString(),
    };
  }

  const first = await send();
  const repeated = await send();
  assert.notEqual(first.signature, repeated.signature);
  const history = await rpc("getSignaturesForAddress", [reference, { commitment: "finalized" }]);
  assert.deepEqual(new Set(history.map(({ signature }) => signature)), new Set([first.signature, repeated.signature]));
  return { request: request.href, reference, mint, merchant, source, destination, first, repeated };
}
