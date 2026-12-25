import { beforeAll, expect, test } from "bun:test";
import { resolve } from "node:path";
import { deflateSync, inflateSync } from "node:zlib";
import { build, buildCompiler, withApp } from "./helpers";

beforeAll(buildCompiler, 600_000);

const signature = [137, 80, 78, 71, 13, 10, 26, 10];
const size = 48;

function chunk(kind: string, data: Uint8Array) {
  const bytes = Buffer.concat([Buffer.alloc(4), Buffer.from(kind), data, Buffer.alloc(4)]);
  bytes.writeUInt32BE(data.length);
  bytes.writeUInt32BE(Bun.hash.crc32(bytes.subarray(4, -4)), data.length + 8);
  return bytes;
}

/** A square PNG in straight RGBA. */
function png(pixels: Buffer, bits = 8, ...chunks: Buffer[]) {
  const header = Buffer.from([0, 0, 0, size, 0, 0, 0, size, bits, 6, 0, 0, 0]);
  const stride = pixels.length / size;
  const rows = Array.from({ length: size }, (_, y) => [Buffer.alloc(1), pixels.subarray(y * stride, (y + 1) * stride)]).flat();
  return Buffer.concat([Buffer.from(signature), chunk("IHDR", header), ...chunks, chunk("IDAT", deflateSync(Buffer.concat(rows))), chunk("IEND", Buffer.alloc(0))]);
}

/** Reads the pixels of a WebP, which Bun can only give as a file of another format. */
async function pixelsOf(webp: Uint8Array) {
  const file = Buffer.from(await new Bun.Image(webp).png().bytes());
  const data = [];
  for (let at = 8; at < file.length; at += file.readUInt32BE(at) + 12) {
    const kind = file.toString("latin1", at + 4, at + 8), body = file.subarray(at + 8, at + 8 + file.readUInt32BE(at));
    if (kind === "IHDR") expect([...body.subarray(0, 10)]).toEqual([0, 0, 0, size, 0, 0, 0, size, 8, 6]);
    if (kind === "IDAT") data.push(body);
  }
  const rows = inflateSync(Buffer.concat(data)), stride = size * 4, pixels = Buffer.alloc(stride * size);
  for (let y = 0; y < size; y++) for (let x = 0; x < stride; x++) {
    const at = y * stride + x;
    const left = x < 4 ? 0 : pixels[at - 4], up = y ? pixels[at - stride] : 0, corner = x < 4 || !y ? 0 : pixels[at - stride - 4];
    const nearest = [left, up, corner].sort((a, b) => Math.abs(left + up - corner - a) - Math.abs(left + up - corner - b))[0];
    pixels[at] = rows[y * (stride + 1) + x + 1] + [0, left, up, (left + up) >> 1, nearest][rows[y * (stride + 1)]];
  }
  return pixels;
}

test("a release stores a PNG as a smaller WebP of the same pixels, under the name the app has for it", async () => {
  const pixels = Buffer.alloc(size * size * 4);
  for (let y = 0; y < size; y++) for (let x = 0; x < size; x++) pixels.set([x * 5, y * 5, (x * y) & 255, 1 + ((x * 7 + y) % 255)], (y * size + x) * 4);
  const images = {
    plain: png(pixels),
    // Android reads these colours by the image's own gamma, which a WebP does not keep.
    gamma: png(pixels, 8, chunk("gAMA", Buffer.from([0, 1, 0x86, 0xa0]))),
    deep: png(Buffer.concat([...pixels].map((value, index) => Buffer.from([value, index & 255]))), 16),
  };
  await withApp({
    "app/index.tsx": `import { Image, Stack } from "ink";
import plain from "../plain.png";
import gamma from "../gamma.png";
import deep from "../deep.png";
export default () => <Stack>{[plain, gamma, deep].map(src => <Image key={src} src={src} width={20} height={20} />)}</Stack>;
`,
    ...Object.fromEntries(Object.entries(images).map(([name, bytes]) => [`${name}.png`, bytes])),
  }, async root => {
    const name = (bytes: Uint8Array) => `ink-assets/${new Bun.CryptoHasher("sha256").update(bytes).digest("hex")}.png`;
    const stored = (bytes: Uint8Array) => Bun.file(resolve(root, ".ink/android/assets", name(bytes))).bytes();
    // The second build takes what the first one kept.
    for (let builds = 0; builds < 2; builds++) {
      expect(await build(root)).toEqual({ code: 0, problems: [""] });
      const plain = await stored(images.plain);
      expect(Buffer.from(plain).toString("latin1", 8, 16)).toBe("WEBPVP8L");
      expect(plain.length).toBeLessThan(images.plain.length);
      expect((await pixelsOf(plain)).equals(pixels)).toBe(true);
      expect(images.gamma.equals(await stored(images.gamma))).toBe(true);
      expect(images.deep.equals(await stored(images.deep))).toBe(true);
    }
    expect(await Bun.file(resolve(root, ".ink/bundle/app.js")).text()).toContain(name(images.plain));
  });
}, 60_000);
