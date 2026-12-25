import JSZip from "jszip";

// Made with `printf hi > a.txt && zip -X0 a.zip a.txt`, with the date cleared.
const archive = "UEsDBAoAAAAAAAAAIQCsKpPYAgAAAAIAAAAFAAAAYS50eHRoaVBLAQIeAwoAAAAAAAAAIQCsKpPYAgAAAAIAAAAFAAAAAAAAAAAAAACkgQAAAABhLnR4dFBLBQYAAAAAAQABADMAAAAlAAAAAAA=";

export const checks = {
  read: async () => (await JSZip.loadAsync(archive, { base64: true, checkCRC32: true })).file("a.txt")!.async("string"),
  roundTrip: async () => {
    const zip = new JSZip();
    zip.file("a.txt", "hello ".repeat(200));
    zip.folder("d")!.file("b.bin", new Uint8Array([1, 2, 255]));
    const packed = await zip.generateAsync({ type: "uint8array", compression: "DEFLATE" });
    const read = await JSZip.loadAsync(packed);
    return [Object.keys(read.files).sort(), (await read.file("a.txt")!.async("string")).length, await read.file("d/b.bin")!.async("base64"), packed.length < 600];
  },
  // The text is "hh", which its checksum does not match.
  damaged: async () => JSZip.loadAsync(archive.replace("aVBL", "aFBL"), { base64: true, checkCRC32: true }).then(() => "read", () => "refused"),
};
