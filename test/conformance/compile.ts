// A worker that compiles one program after another, because starting the compiler takes longer than a test needs it for.
import { compile, readLibrary } from "../../crates/ink-runtime/native/compile";

declare const self: Worker;

const library = readLibrary();

/** The C of a program for each script. Several scripts share one runtime, as the entries of an app do, and each has a program that starts it. */
function programs(scripts: string[], names: string[]): string {
  if (scripts.length === 1) return compile(scripts[0], scripts, names[0], library);
  const shared = compile(scripts[0], scripts, "shared", library);
  const table = shared.match(/^(__attribute__.* const InkProgram ink_program_)shared = \{ INK_PROGRAM_ABI, INK_ENTRIES, program_create, (.*) \};$/m);
  if (!table) throw new Error("The compiler no longer writes the table of a program as this expects.");
  const [whole, start, calls] = table;
  return shared.replace(whole, () => names.map((name, entry) =>
    `static InkInstance* create_${name}(const InkHost* host, uint32_t entry) { return program_create(host, ${entry}); }
${start}${name} = { INK_PROGRAM_ABI, 1, create_${name}, ${calls} };`).join("\n"));
}

self.onmessage = ({ data: { scripts, names } }) => {
  try {
    self.postMessage({ source: programs(scripts, names) });
  } catch (error) {
    self.postMessage({ failure: String(error).split("\n")[0] });
  }
};
