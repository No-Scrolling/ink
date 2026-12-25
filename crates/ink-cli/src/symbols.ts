// What the symbols of a release say about its code. `trace.ts` reads logs with it.
import fs from "node:fs";

interface Section { name: string; address: number; offset: number; size: number }
/** How far above the stack pointer a function's frame ends, and where in it the address to return to is, at one of its instructions. */
interface Frame { size: number; link?: number; /** The frame ends relative to another register. */ moved: boolean }
interface Unwinding { start: number; end: number; at(address: number): Frame }
/** A place in the source. `others` are functions whose machine code is the same, so that only one of them was kept. */
export interface Name { name: string; file: string; line: number; others: string[] }
/** The address that a call returns to, and how many words into the stack it was. */
export interface Place { address: number; depth: number }

/** What the compiler puts in front of the names of an app's functions. */
const appName = /^(?:known|fn)_\d+(?:_(.*))?$/;

export class Symbols {
  readonly buildId: string;
  #file: Buffer;
  #view: DataView;
  #sections: Section[] = [];
  #code: Section;
  #frames?: Unwinding[];
  #sameCode?: Map<number, string[]>;
  #names = new Map<number, Name[]>();

  constructor(readonly path: string, readonly symbolizer: string) {
    const file = this.#file = fs.readFileSync(path), view = this.#view = new DataView(file.buffer, file.byteOffset, file.byteLength);
    if (file.toString("latin1", 0, 4) !== "\x7fELF") throw new Error(`${path} is not the native library of an app`);
    const headers = Number(view.getBigUint64(0x28, true)), entry = view.getUint16(0x3a, true), count = view.getUint16(0x3c, true);
    const header = (index: number) => {
      const at = headers + index * entry, field = (offset: number) => Number(view.getBigUint64(at + offset, true));
      return { name: view.getUint32(at, true), address: field(16), offset: field(24), size: field(32) };
    };
    const names = header(view.getUint16(0x3e, true)).offset;
    for (let index = 0; index < count; index++) { const each = header(index); this.#sections.push({ ...each, name: this.#text(names + each.name) }); }
    const note = this.#section(".note.gnu.build-id"), code = this.#section(".text");
    if (!note || !code || !this.#section(".symtab")) throw new Error(`${path} has no symbols`);
    this.#code = code;
    this.buildId = file.toString("hex", note.offset + 16, note.offset + note.size);
  }

  #text(at: number) { return this.#file.toString("utf8", at, this.#file.indexOf(0, at)); }
  #section(name: string) { return this.#sections.find(each => each.name === name); }
  #instruction(address: number) { return this.#view.getUint32(address - this.#code.address + this.#code.offset, true); }
  #isCode(address: number) { return address >= this.#code.address && address < this.#code.address + this.#code.size; }

  /** The functions at an address, innermost first. More than one if some were compiled into another. */
  names(address: number): Name[] {
    if (!this.#names.has(address)) this.lookUp([address]);
    return this.#names.get(address)!;
  }

  /** Reads the names at many addresses at once, because each start of the symboliser reads the whole file. */
  lookUp(addresses: number[]) {
    const wanted = [...new Set(addresses)].filter(address => !this.#names.has(address));
    if (!wanted.length) return;
    const { stdout, exitCode, stderr } = Bun.spawnSync([this.symbolizer, `--obj=${this.path}`, "--inlines", "--relativenames", "--output-style=JSON"], { stdin: Buffer.from(wanted.map(address => `0x${address.toString(16)}\n`).join("")) });
    if (exitCode) throw new Error(stderr.toString());
    stdout.toString().trim().split("\n").forEach((line, index) => {
      const symbols: { FunctionName: string; FileName: string; Line: number; StartAddress: string }[] = JSON.parse(line).Symbol ?? [];
      this.#names.set(wanted[index], symbols.filter(each => each.FunctionName).map((each, at) => ({
        name: each.FunctionName, file: shortened(each.FileName), line: each.Line,
        others: at === symbols.length - 1 ? this.#alike(wanted[index], each.FunctionName) : [],
      })));
    });
  }

  /** The app's functions whose code is that of another, at one of its addresses. */
  #alike(address: number, name: string): string[] {
    if (!appName.test(name)) return [];
    if (!this.#sameCode) {
      this.#sameCode = new Map();
      const symbols = this.#section(".symtab")!, texts = this.#section(".strtab")!.offset;
      for (let at = symbols.offset; at < symbols.offset + symbols.size; at += 24) {
        const name = this.#text(texts + this.#view.getUint32(at, true)), start = Number(this.#view.getBigUint64(at + 8, true));
        if (appName.test(name)) this.#sameCode.set(start, [...this.#sameCode.get(start) ?? [], name]);
      }
    }
    const start = this.#unwinding(address)?.start;
    return (start === undefined ? [] : this.#sameCode.get(start) ?? []).filter(each => each !== name);
  }

  /** Whether an address follows a call, as all do that a log gives, unless it is from another build. */
  followsCall({ address }: Place): boolean {
    if (!this.#isCode(address - 4)) return false;
    const before = this.#instruction(address - 4);
    return before >>> 26 === 0x25 || (before & 0xfffffc1f) >>> 0 === 0xd63f0000;
  }

  /** Whether an instruction calls a function, or whatever a register holds. What it calls may end by going to the function. */
  #mayCall(at: number, target: number, tails = 3): boolean {
    const goes = (at: number) => at + (this.#instruction(at) << 6 >> 4), jumps = (at: number) => this.#instruction(at) >>> 26 === 5;
    if (this.#instruction(at) >>> 26 !== 0x25 && !jumps(at)) return true;
    if (goes(at) === target) return true;
    const called = this.#unwinding(goes(at));
    if (!tails || !called || called.start !== goes(at)) return false;
    for (let each = called.start; each < called.end; each += 4) {
      if (jumps(each) && (goes(each) < called.start || goes(each) >= called.end) && this.#mayCall(each, target, tails - 1)) return true;
    }
    return false;
  }

  #unwinding(address: number): Unwinding | undefined {
    const frames = this.#frames ??= this.#readFrames();
    let low = 0, high = frames.length;
    while (low < high) { const middle = low + high >> 1; if (frames[middle].start <= address) low = middle + 1; else high = middle; }
    const found = frames[low - 1];
    return found && address < found.end ? found : undefined;
  }

  /** Reads the DWARF call frame information, which only the symbols have. */
  #readFrames(): Unwinding[] {
    const section = this.#section(".debug_frame"), found: Unwinding[] = [], file = this.#file, view = this.#view;
    if (!section) return found;
    let at = section.offset;
    const leb = (signed = false) => {
      let value = 0, shift = 0, byte;
      do { byte = file[at++]; value |= (byte & 127) << shift; shift += 7; } while (byte & 128);
      return signed && byte & 64 && shift < 32 ? value | -1 << shift : value;
    };
    const common = new Map<number, { align: number; scale: number; from: number; to: number }>();
    while (at < section.offset + section.size) {
      const start = at, next = at + 4 + view.getUint32(at, true), id = view.getUint32(at + 4, true);
      at += 8;
      if (id === 0xffffffff) {
        const version = file[at++];
        while (file[at++]);
        // The sizes of addresses and segments.
        if (version >= 4) at += 2;
        const scale = leb(), align = leb(true);
        leb();
        common.set(start - section.offset, { align, scale, from: at, to: next });
      } else {
        const first = Number(view.getBigUint64(at, true)), size = Number(view.getBigUint64(at + 8, true)), { align, scale, from, to } = common.get(id)!, body = at + 16;
        found.push({ start: first, end: first + size, at: address => {
          let here = first, state: Frame = { size: 0, moved: false };
          const saved: Frame[] = [];
          for (const [begin, end] of [[from, to], [body, next]]) for (at = begin; at < end;) {
            const op = file[at++], low = op & 63;
            let skip = 0;
            // Register 30 holds the address to return to, and 31 is the stack pointer.
            if (op >> 6 === 1) skip = low;
            else if (op >> 6 === 2) { const offset = leb() * align; if (low === 30) state = { ...state, link: offset }; }
            else if (op >> 6 === 3) { if (low === 30) state = { ...state, link: undefined }; }
            else if (op === 2) skip = file[at++];
            else if (op === 3) { skip = view.getUint16(at, true); at += 2; }
            else if (op === 4) { skip = view.getUint32(at, true); at += 4; }
            else if (op === 5 || op === 9) { leb(); leb(); }
            else if (op === 6 || op === 7 || op === 8) { if (leb() === 30) state = { ...state, link: undefined }; }
            else if (op === 10) saved.push(state);
            else if (op === 11) state = saved.pop()!;
            else if (op === 12) { const register = leb(); state = { ...state, size: leb(), moved: register !== 31 }; }
            else if (op === 13) state = { ...state, moved: leb() !== 31 };
            else if (op === 14) state = { ...state, size: leb() };
            else if (op !== 0 && op !== 0x2d) throw new Error(`Cannot read how a function keeps its frame (${op})`);
            here += skip * scale;
            if (here > address) return state;
          }
          return state;
        } });
      }
      at = next;
    }
    // Functions that the linker left out start at 0.
    return found.filter(each => each.start).sort((a, b) => a.start - b.start);
  }

  /** The addresses of the calls that were running, innermost first, out of all the places on the stack that could be one. */
  calls(places: Place[]): number[] {
    this.lookUp(places.map(({ address }) => address - 4));
    const calls: number[] = [];
    const isIn = (address: number, name: string) => this.names(address - 4).at(-1)?.name === name;
    const returnFrom = (top: number, frame: Frame) => places.findIndex(({ depth }, each) => each > 0 && depth === top + (frame.size + frame.link!) / 8);
    let index = 0, top = 0;
    while (places[index]) {
      const running = places[index].address - 4;
      calls.push(running);
      // An async function and a generator have stacks of their own. What goes on with them is on the one below.
      if (isIn(places[index].address, "coroutine_main")) {
        index = places.findIndex((each, at) => at > index && isIn(each.address, "coroutine_resume"));
        if (index < 0) break;
        // Resuming saves 20 registers, of which the second is where to go on.
        top = places[index].depth - 1 + 20;
        continue;
      }
      const inside = this.#unwinding(running), frame = inside?.at(running);
      if (!inside || !frame || frame.link === undefined) break;
      if (!frame.moved) {
        index = returnFrom(top, frame);
        top += frame.size / 8;
        continue;
      }
      // Where this frame ends is in a register that the log does not have. A call of this function that leads to another is the one.
      const link = frame.link;
      index = places.findIndex(({ address, depth }, each) => {
        if (each <= index || !this.#mayCall(address - 4, inside.start)) return false;
        const above = this.#unwinding(address - 4)?.at(address - 4);
        return !above || above.moved || above.link === undefined || returnFrom(depth - link / 8, above) >= 0;
      });
      if (index >= 0) top = places[index].depth - link / 8;
    }
    return calls;
  }
}

/** The path of a file without where it was when the release was built. */
function shortened(file: string): string {
  return file.replace(/^.*\/(?=(?:crates|platform|vendor)\/)/, "").replace(/^.*\/registry\/src\/[^/]*\//, "").replace(/^.*\/(?=library\/\w+\/src\/)/, "");
}

/** What an app calls a function of its program, or `undefined` for a function of Ink's runtime. */
export function ownName(name: string): string | undefined {
  const own = appName.exec(name);
  return own ? own[1] || "<anonymous>" : /^run_(?:program|part_\d+)$/.test(name) ? "<module>" : undefined;
}
