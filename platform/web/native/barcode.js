import { encode } from "./barcode-zxing.js";

let labelFont;

async function measureLabel(context, value, pixels) {
  labelFont ??= new FontFace("Ink Barcode", 'url("fonts/DroidSansMono.woff2")').load()
    .then(font => document.fonts.add(font));
  await labelFont;

  let size = pixels * 0.05;
  context.font = `${size}px "Ink Barcode", monospace`;
  const available = pixels - pixels * 0.04;
  let metrics = context.measureText(value);
  if (metrics.width > available) {
    size *= available / metrics.width;
    context.font = `${size}px "Ink Barcode", monospace`;
    metrics = context.measureText(value);
  }
  const gap = Math.floor(pixels * 0.02);
  const ascent = Math.ceil(metrics.actualBoundingBoxAscent);
  return { font: context.font, height: ascent + Math.ceil(metrics.actualBoundingBoxDescent) + gap * 2, baseline: gap + ascent };
}

export async function renderBarcode({ source, pixelSize: pixels }) {
  const { format, value, size, showValue } = JSON.parse(source);
  if (!value.length || value.length > 8192) throw new Error("Invalid barcode payload length");
  if (!(size > 0 && size <= 1080)) throw new Error("Invalid barcode size");
  if (!Number.isInteger(pixels) || pixels < 1 || pixels > 4096) throw new Error("Barcode image is too large");

  const matrix = encode(format, value);
  if (matrix.error !== undefined) throw new Error(matrix.error);
  const linear = matrix.height === 1;
  const border = format === "aztec" || format === "data-matrix" ? 2 : 0;
  const scale = Math.floor(pixels / (matrix.width + border * 2));
  if (!scale) throw new Error("Barcode does not fit the requested width");

  const width = matrix.width * scale;
  const height = linear ? Math.max(1, Math.floor(width / 3)) : matrix.height * scale;
  const left = Math.floor((pixels - width) / 2);
  const verticalPadding = linear ? 4 * scale : pixels - width;
  const top = Math.floor(verticalPadding / 2);
  const canvas = new OffscreenCanvas(pixels, 1);
  const context = canvas.getContext("2d", { willReadFrequently: true });
  const label = linear && showValue ? await measureLabel(context, value, pixels) : null;
  const barcodeHeight = height + (label ? top : verticalPadding);
  canvas.height = barcodeHeight + (label?.height ?? 0);

  context.fillStyle = "white";
  context.fillRect(0, 0, pixels, canvas.height);
  context.fillStyle = "black";
  const moduleHeight = linear ? height : scale;
  for (let y = 0; y < matrix.height; y++) {
    for (let x = 0; x < matrix.width; x++) {
      if (matrix.modules[y * matrix.width + x]) {
        context.fillRect(left + x * scale, top + y * scale, scale, moduleHeight);
      }
    }
  }
  if (label) {
    context.font = label.font;
    context.textAlign = "center";
    context.fillText(value, pixels / 2, barcodeHeight + label.baseline);
  }
  return canvas;
}
