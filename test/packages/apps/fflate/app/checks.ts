import { gunzipSync, gzipSync, strFromU8, strToU8, unzipSync, unzlibSync, zipSync, inflateSync, deflateSync } from "fflate";

// Written by CPython's zlib.
const stream = "\x78\xda\xf3\xcc\xcb\x56\x48\xce\xcf\x2d\x28\x4a\x2d\x2e\x4e\x2d\x56\x28\xc9\xc8\x2c\x56\xc8\xc9\xcc\x4b\xd5\x53\xf0\x1c\x95\x19\x95\x19\x95\x19\x61\x32\x00\xb6\x27\x7a\x30";

export const checks = {
  foreign: () => {
    const text = strFromU8(unzlibSync(Uint8Array.from(stream, c => c.charCodeAt(0))));
    return [text.length, text.slice(0, 26), text === "Ink compresses this line. ".repeat(40)];
  },
  // The trailer of a gzip stream holds the CRC-32 and the length, little-endian.
  trailer: () => Array.from(gzipSync(strToU8("123456789"), { mtime: 0 }).slice(-8)),
  roundTrips: () => {
    const data = Uint8Array.from({ length: 200_000 }, (_, i) => (i * i) % 251 ^ (i >> 9));
    const same = (other: Uint8Array) => other.length === data.length && other.every((byte, i) => byte === data[i]);
    const zipped = gzipSync(data, { level: 9 });
    const files = unzipSync(zipSync({ "a.txt": strToU8("héllo"), dir: { b: data } }));
    return [zipped.length < data.length, same(gunzipSync(zipped)), same(inflateSync(deflateSync(data, { level: 1 }))), strFromU8(files["a.txt"]), same(files["dir/b"]), strToU8("é€😀").length];
  },
};
