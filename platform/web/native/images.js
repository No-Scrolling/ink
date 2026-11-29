// Scene images: fetch, decode and downscale to the slot Ink asked for, then hand straight-alpha
// RGBA to the engine. Like AImageDecoder on Android, images never upscale.

import { proxyFetch } from "./network.js";

async function source(module, payload, target, signal, modules) {
  if (module === "network") {
    const response = await proxyFetch(payload.url, { headers: payload.headers, signal });
    if (response.status < 200 || response.status > 299) throw new Error(`HTTP ${response.status}`);
    return new Response(response.body).blob();
  }
  if (module === "assets") {
    const response = await fetch(`app/${payload.source}`, { signal });
    if (!response.ok) throw new Error(`Missing asset ${payload.source}`);
    return response.blob();
  }
  // As on Android, a module that serves its own images, such as `files` for `ink-media://`
  // sources, does so with an `image` operation. It returns a URL or a Blob.
  const image = modules[module]?.image;
  if (!image) throw new Error(`Images from ${module} are not available in browsers`);
  const value = await image.call(modules[module], payload, { signal, target });
  return typeof value === "string" ? source("network", { url: value }, target, signal, modules) : value;
}

export async function decodeImage(module, payload, target, signal, modules) {
  if (module === "barcode") {
    const { renderBarcode } = await import("./barcode.js");
    signal.throwIfAborted();
    let canvas = await renderBarcode(payload);
    signal.throwIfAborted();
    const { width, height } = imageSize(canvas, target);
    if (width !== canvas.width || height !== canvas.height) {
      const scaled = new OffscreenCanvas(width, height);
      // Android's image decoder uses linear sampling when the slot is smaller than the barcode.
      scaled.getContext("2d", { willReadFrequently: true }).drawImage(canvas, 0, 0, width, height);
      canvas = scaled;
    }
    return { width, height, pixels: canvas.getContext("2d").getImageData(0, 0, width, height).data };
  }
  return decodeBlob(await source(module, payload, target, signal, modules), target);
}

function imageSize(bitmap, target) {
  const scaleX = Math.max(1, target?.width ?? bitmap.width) / bitmap.width;
  const scaleY = Math.max(1, target?.height ?? bitmap.height) / bitmap.height;
  const scale = Math.min(1, target?.fit === "contain" ? Math.min(scaleX, scaleY) : Math.max(scaleX, scaleY));
  return {
    width: Math.max(1, Math.round(bitmap.width * scale)),
    height: Math.max(1, Math.round(bitmap.height * scale)),
  };
}

export async function decodeBlob(blob, target) {
  let bitmap = await createImageBitmap(blob, { premultiplyAlpha: "none", colorSpaceConversion: "none" });
  try {
    const { width, height } = imageSize(bitmap, target);
    if (width !== bitmap.width || height !== bitmap.height) {
      const scaled = await createImageBitmap(bitmap, { resizeWidth: width, resizeHeight: height, resizeQuality: "medium", premultiplyAlpha: "none" });
      bitmap.close();
      bitmap = scaled;
    }
    // Reading pixels back from a canvas takes about 100 ms for a full-screen photo. JPEGs have no
    // alpha to keep straight, so WebCodecs copies theirs out about five times faster.
    if (blob.type === "image/jpeg" && typeof VideoFrame === "function") {
      try {
        const frame = new VideoFrame(bitmap, { timestamp: 0 });
        try {
          // Safari ignores a requested RGBA format and copies BGRA, so copy the frame's own
          // layout and swap red and blue here.
          const bgr = frame.format?.startsWith("BGR");
          if (bgr || frame.format?.startsWith("RGB")) {
            const pixels = new Uint8ClampedArray(width * height * 4);
            await frame.copyTo(pixels);
            for (let index = 0; index < pixels.length; index += 4) {
              if (bgr) {
                const blue = pixels[index];
                pixels[index] = pixels[index + 2];
                pixels[index + 2] = blue;
              }
              pixels[index + 3] = 255;
            }
            return { width, height, pixels };
          }
        } finally {
          frame.close();
        }
      } catch {
        // Browsers that cannot copy the frame use the canvas below.
      }
    }
    const canvas = new OffscreenCanvas(width, height);
    const context = canvas.getContext("2d", { willReadFrequently: true });
    context.drawImage(bitmap, 0, 0);
    return { width, height, pixels: context.getImageData(0, 0, width, height).data };
  } finally {
    bitmap.close();
  }
}

/** Draw an emoji or other system glyph centred in a square, as Android's rasteriser does. */
export function rasteriseGlyph(grapheme, size) {
  const canvas = new OffscreenCanvas(size, size);
  const context = canvas.getContext("2d", { willReadFrequently: true });
  const inset = 1;
  let fontSize = size;
  const font = pixels => `${pixels}px "Apple Color Emoji", "Segoe UI Emoji", "Noto Color Emoji", sans-serif`;
  context.font = font(fontSize);
  let metrics = context.measureText(grapheme);
  const bounds = () => [metrics.actualBoundingBoxLeft + metrics.actualBoundingBoxRight, metrics.actualBoundingBoxAscent + metrics.actualBoundingBoxDescent];
  let [width, height] = bounds();
  if (!width || !height) return null;
  const scale = Math.min(1, (size - inset * 2) / width, (size - inset * 2) / height);
  if (scale < 1) {
    fontSize *= scale;
    context.font = font(fontSize);
    metrics = context.measureText(grapheme);
    [width, height] = bounds();
  }
  const centreX = (metrics.actualBoundingBoxRight - metrics.actualBoundingBoxLeft) / 2;
  const centreY = (metrics.actualBoundingBoxDescent - metrics.actualBoundingBoxAscent) / 2;
  context.fillText(grapheme, size / 2 - centreX, size / 2 - centreY);
  return context.getImageData(0, 0, size, size).data;
}
