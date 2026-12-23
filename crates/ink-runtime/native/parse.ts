import { parseSync } from "oxc-parser";
import type { Node } from "./scope";

/** The syntax tree of a classic script or an ES module, without its parentheses. */
export function parse(text: string, sourceType: "script" | "module"): Node {
  const { program, errors } = parseSync("app.js", text, { sourceType, lang: "js", preserveParens: false });
  if (errors.length) throw new SyntaxError(errors[0].codeframe ?? errors[0].message);
  return program;
}
