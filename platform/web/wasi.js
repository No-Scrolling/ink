// The few WASI calls Rust's standard library makes in Ink's engine: clocks, randomness,
// environment size and panic output.

export function wasi(memory) {
  const view = () => new DataView(memory().buffer);
  const decoder = new TextDecoder();
  let output = "";
  return {
    clock_time_get(id, _precision, result) {
      const milliseconds = id === 0 ? Date.now() : performance.now();
      view().setBigUint64(result, BigInt(Math.round(milliseconds * 1e6)), true);
      return 0;
    },
    random_get(pointer, length) {
      for (let offset = 0; offset < length; offset += 65536) {
        crypto.getRandomValues(new Uint8Array(memory().buffer, pointer + offset, Math.min(65536, length - offset)));
      }
      return 0;
    },
    environ_sizes_get(count, size) {
      view().setUint32(count, 0, true);
      view().setUint32(size, 0, true);
      return 0;
    },
    environ_get: () => 0,
    // Browsers have no files to open, so there is never one to close: EBADF.
    fd_close: () => 8,
    fd_write(_fd, vectors, count, written) {
      const data = view();
      let total = 0;
      for (let index = 0; index < count; index++) {
        const pointer = data.getUint32(vectors + index * 8, true), length = data.getUint32(vectors + index * 8 + 4, true);
        output += decoder.decode(new Uint8Array(memory().buffer, pointer, length));
        total += length;
      }
      const lines = output.split("\n");
      output = lines.pop();
      for (const line of lines) console.error(line);
      data.setUint32(written, total, true);
      return 0;
    },
    proc_exit(code) {
      throw new Error(`Ink engine exited with code ${code}`);
    },
  };
}
