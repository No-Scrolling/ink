import { customAlphabet as insecureAlphabet, nanoid } from "nanoid/non-secure";
import { customRandom } from "nanoid";
import { NIL, parse, stringify, v3, v5, v7, validate, version } from "uuid";

export const checks = {
  named: () => [v5("hello.example.com", v5.DNS), v3("hello.example.com", v3.DNS), v5("http://example.com/hello", v5.URL)],
  parts: () => [validate("fdda765f-fc57-5604-a269-52a7df8164ec"), validate("fdda765f"), version("9125a8dc-52ee-365b-a5aa-81b0b3681cf6"), stringify(parse(NIL))],
  timed: () => {
    const id = v7({ msecs: 0x017f22e279b0, random: new Uint8Array(16).fill(255), seq: 0 });
    return [id.slice(0, 15), version(id)];
  },
  // Random identifiers from `nanoid` and `uuid` need `crypto.getRandomValues`.
  generated: () => [
    /^[\w-]{21}$/.test(nanoid()),
    /^[ab]{8}$/.test(insecureAlphabet("ab", 8)()),
    customRandom("abc", 5, size => new Uint8Array(size))(),
  ],
};
