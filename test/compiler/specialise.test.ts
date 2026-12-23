import { expect, test } from "bun:test";
import { specialise } from "../../crates/ink-runtime/native/specialise";

/** What a bundle returns once it is specialised, as releases are. */
const run = (source: string) => new Function(`${specialise(source, { modules: new Set(), own: () => false }).text}\nreturn result;`)();

test("a function that is bound again and again keeps its answers", () => {
  // As the classes of io-ts bind their methods, and the wrappers of fp-ts replace themselves.
  expect(run(`// app.js
    function add(a, b) { return this.base + a + b; }
    let call = add.bind({ base: 100 });
    for (let i = 0; i < 3; i++) call = call.bind(null, ...(i ? [] : [20]));
    class Codec { constructor(base) { this.base = base; this.decode = this.decode.bind(this); this.decode = this.decode.bind(this); } decode(value) { return this.base + value; } }
    var result = [call(3), new Codec(5).decode(6)];
  `)).toEqual([123, 11]);
});
