import { ed25519 } from "@noble/curves/ed25519.js";
import { secp256k1 } from "@noble/curves/secp256k1.js";
import { bytesToHex, hexToBytes } from "@noble/curves/utils.js";

// RFC 8032, section 7.1, test 1.
const secret = hexToBytes("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60");

export const checks = {
  ed25519: () => {
    const publicKey = ed25519.getPublicKey(secret);
    const signature = ed25519.sign(new Uint8Array(), secret);
    return [bytesToHex(publicKey), bytesToHex(signature), ed25519.verify(signature, new Uint8Array(), publicKey), ed25519.verify(signature, new TextEncoder().encode("x"), publicKey)];
  },
  // The public key of the private key 1 is the generator of the curve.
  secp256k1: () => {
    const one = new Uint8Array(32);
    one[31] = 1;
    return bytesToHex(secp256k1.getPublicKey(one));
  },
};
