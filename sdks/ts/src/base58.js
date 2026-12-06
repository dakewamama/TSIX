const ALPHABET = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";

export function encodeBase58(bytes) {
  let leadingZeros = 0;
  while (bytes[leadingZeros] === 0) leadingZeros++;
  let value = 0n;
  for (const byte of bytes) value = (value << 8n) + BigInt(byte);
  let encoded = "";
  while (value > 0n) {
    encoded = ALPHABET[Number(value % 58n)] + encoded;
    value /= 58n;
  }
  return "1".repeat(leadingZeros) + encoded;
}

export function isSolanaAddress(address) {
  if (typeof address !== "string" || address.length < 32 || address.length > 44) return false;
  let leadingZeros = 0;
  while (address[leadingZeros] === "1") leadingZeros++;
  let value = 0n;
  for (const char of address.slice(leadingZeros)) {
    const digit = ALPHABET.indexOf(char);
    if (digit < 0) return false;
    value = value * 58n + BigInt(digit);
  }
  const significantBytes = value === 0n ? 0 : Math.ceil(value.toString(16).length / 2);
  return leadingZeros + significantBytes === 32;
}
