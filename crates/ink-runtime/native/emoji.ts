// The properties of strings that a pattern with the `v` flag can name, such as `\p{RGI_Emoji}`. JavaScript
// cannot list them, so `emoji.json` holds the sequences of Unicode 17's `emoji-sequences.txt` and
// `emoji-zwj-sequences.txt` under the properties that those files name.

import sequences from "./emoji.json";

const list = (text: string) => text.split(" ").map(string => Array.from(string, c => c.codePointAt(0)!));

/** The strings of a property, or nothing if it is not one of strings. */
export function emoji(name: string): number[][] | undefined {
  if (name === "RGI_Emoji") return Object.values(sequences).flatMap(list);
  if (Object.hasOwn(sequences, name)) return list(sequences[name as keyof typeof sequences]);
}
