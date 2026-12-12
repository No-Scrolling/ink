import { dirname, resolve } from "node:path";
import { realpath } from "node:fs/promises";

// Offsets are absolute little-endian u32s. Each column ends at the next
// entry's offset, including a sentinel at count. See collection/packed.rs.
export async function packCollection(path, inputs) {
  inputs.add(await realpath(path));
  const { source, key, searchFields = [] } = await Bun.file(path).json();
  const validField = field => typeof field === "string" && Buffer.byteLength(field) <= 256;
  if (typeof source !== "string" || !validField(key) || !Array.isArray(searchFields) || searchFields.length > 32 || !searchFields.every(validField)) {
    throw Error(`Invalid collection fields in ${path}`);
  }
  const input = await realpath(resolve(dirname(path), source));
  inputs.add(input);
  const rows = await Bun.file(input).json();
  if (!Array.isArray(rows) || rows.length > 1_000_000) throw Error("Expected an array of up to 1,000,000 records");
  const keys = [], search = [], records = [], rich = new Set();
  let size = 0;
  for (const row of rows) {
    if (!row || typeof row !== "object" || Array.isArray(row) || typeof row[key] !== "string") {
      throw Error(`Expected string key ${key} on record ${keys.length + 1}`);
    }
    const text = searchFields.map(field => row[field]).filter(value => typeof value === "string").join(" ").toLowerCase();
    const record = JSON.stringify(row);
    const length = Buffer.byteLength(record);
    if (length > 523_776) throw Error(`Collection record ${keys.length + 1} is too large`);
    size += Buffer.byteLength(row[key]) + Buffer.byteLength(text) + length;
    if (size > 512 * 1024 * 1024) throw Error("Collection data exceeds 512 MiB");
    for (const field of Object.keys(row)) {
      const value = row[field];
      if (value !== null && typeof value === "object" || typeof value === "number" && !Number.isSafeInteger(value)) rich.add(field);
    }
    keys.push(row[key]);
    search.push(text);
    records.push(record);
  }
  const header = Buffer.from(JSON.stringify({ key, fields: searchFields, count: rows.length, rich: [...rich] }));
  if (header.length > 1024 * 1024) throw Error("Collection metadata exceeds 1 MiB");
  const index = 12 + header.length;
  let cursor = index + (rows.length + 1) * 16;
  const file = Buffer.alloc(cursor + size);
  file.write("INKCOL01");
  file.writeUInt32LE(header.length, 8);
  header.copy(file, 12);
  function column(values, offset) {
    for (let i = 0; i < values.length; i++) {
      file.writeUInt32LE(cursor, index + i * 16 + offset);
      cursor += file.write(values[i], cursor);
    }
    file.writeUInt32LE(cursor, index + values.length * 16 + offset);
  }
  column(keys, 0);
  column(search, 4);
  column(records, 8);
  // Compare the encoded bytes so non-BMP keys follow Rust's UTF-8 ordering.
  const order = Uint32Array.from(keys.keys());
  const start = i => file.readUInt32LE(index + i * 16);
  const compare = (a, b) => file.compare(file, start(b), start(b + 1), start(a), start(a + 1));
  order.sort(compare);
  for (let i = 0; i < order.length; i++) {
    if (i && !compare(order[i - 1], order[i])) throw Error(`Duplicate collection key on record ${order[i] + 1}`);
    file.writeUInt32LE(order[i], index + i * 16 + 12);
  }
  return file;
}
