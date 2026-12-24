// A worker that compiles one script after another, because starting the compiler takes longer than a test needs it for.
import { compile, readLibrary } from "../../crates/ink-runtime/native/compile";

declare const self: Worker;

const library = readLibrary();
self.onmessage = ({ data: { script, name } }) => {
  try {
    self.postMessage({ source: compile(script, [script], name, library) });
  } catch (error) {
    self.postMessage({ failure: String(error).split("\n")[0] });
  }
};
