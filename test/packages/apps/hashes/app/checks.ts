import { hmac } from "@noble/hashes/hmac.js";
import { pbkdf2 } from "@noble/hashes/pbkdf2.js";
import { sha1 } from "@noble/hashes/legacy.js";
import { sha256, sha512 } from "@noble/hashes/sha2.js";
import { sha3_256 } from "@noble/hashes/sha3.js";
import { blake2b } from "@noble/hashes/blake2.js";
import { bytesToHex, utf8ToBytes } from "@noble/hashes/utils.js";

const abc = utf8ToBytes("abc");

export const checks = {
  digests: () => [sha1(abc), sha256(abc), sha512(abc), sha3_256(abc), blake2b(abc)].map(bytesToHex),
  keyed: () => [
    bytesToHex(hmac(sha256, utf8ToBytes("Jefe"), utf8ToBytes("what do ya want for nothing?"))),
    bytesToHex(pbkdf2(sha256, utf8ToBytes("passwd"), utf8ToBytes("salt"), { c: 1, dkLen: 64 })),
  ],
  // A million letters, fed in uneven pieces.
  long: () => {
    const hash = sha256.create();
    const piece = new Uint8Array(997).fill(97);
    let left = 1_000_000;
    for (; left >= piece.length; left -= piece.length) hash.update(piece);
    hash.update(piece.subarray(0, left));
    return bytesToHex(hash.digest());
  },
};
