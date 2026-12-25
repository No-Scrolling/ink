// Takes pairs of a PNG and the path to write it to as a lossless WebP.
const paths = process.argv.slice(2);
while (paths.length) {
  const [source, destination] = paths.splice(0, 2);
  try {
    await Bun.write(destination, await new Bun.Image(await Bun.file(source).bytes()).webp({ lossless: true }).bytes());
  } catch (error) {
    // WebP has no images over 16,383 pixels wide, for example.
    console.error(`${source}: ${error}`);
  }
}
