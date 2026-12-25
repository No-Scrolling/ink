// WebGPU for Ink's renderer. Rust prepares the frame and names resources by handle; this file
// only executes its calls. Ink's WGSL shaders run unchanged apart from a coverage-mask variant,
// because WebGPU has no texture swizzles.

const KINDS = ["quad", "text", "line"];
const STRIDES = { quad: 2, text: 4, line: 4 };

function maskVariant(source) {
  const start = source.indexOf("@fragment\nfn text_fragment");
  const end = source.indexOf("\n}\n", start) + 3;
  return source.slice(start, end)
    .replace("fn text_fragment", "fn text_mask_fragment")
    .replaceAll("textureSample(glyph_atlas, glyph_sampler, ", "mask_sample(");
}

async function requestDevice() {
  const adapter = await navigator.gpu?.requestAdapter({ powerPreference: "low-power" });
  if (!adapter) throw new Error("This browser does not support WebGPU");
  return adapter.requestDevice();
}

export async function createGpu(canvas, shader, memory) {
  const [device, source] = await Promise.all([requestDevice(), shader]);
  device.lost.then(info => { if (info.reason !== "destroyed") console.error("WebGPU device lost:", info.message); });
  const format = navigator.gpu.getPreferredCanvasFormat();
  // Draw through an sRGB view, like the Android swapchain, so blending matches the device.
  const view = `${format}-srgb`;
  const context = canvas.getContext("webgpu");
  context.configure({ device, format, viewFormats: [view], alphaMode: "opaque", usage: GPUTextureUsage.RENDER_ATTACHMENT | GPUTextureUsage.COPY_SRC });

  const code = "diagnostic(off, derivative_uniformity);\n" + source
    + "\nfn mask_sample(uv: vec2<f32>) -> vec4<f32> {\n    return vec4<f32>(1.0, 1.0, 1.0, textureSample(glyph_atlas, glyph_sampler, uv).r);\n}\n"
    + maskVariant(source);
  const module = device.createShaderModule({ code });
  const uniforms = device.createBindGroupLayout({ entries: [
    { binding: 0, visibility: GPUShaderStage.VERTEX | GPUShaderStage.FRAGMENT, buffer: { type: "uniform" } },
  ] });
  const textures = device.createBindGroupLayout({ entries: [
    { binding: 0, visibility: GPUShaderStage.FRAGMENT, texture: { sampleType: "float" } },
    { binding: 1, visibility: GPUShaderStage.FRAGMENT, sampler: { type: "filtering" } },
  ] });
  const sampler = device.createSampler({ magFilter: "linear", minFilter: "linear" });
  const blend = {
    color: { srcFactor: "src-alpha", dstFactor: "one-minus-src-alpha", operation: "add" },
    alpha: { srcFactor: "one", dstFactor: "one-minus-src-alpha", operation: "add" },
  };
  const pipelines = new Map();
  function pipeline(name) {
    let created = pipelines.get(name);
    if (created) return created;
    const kind = name === "mask" ? "text" : name;
    const attributes = STRIDES[kind];
    created = device.createRenderPipeline({
      layout: device.createPipelineLayout({ bindGroupLayouts: kind === "text" ? [uniforms, textures] : [uniforms] }),
      vertex: {
        module, entryPoint: `${kind}_vertex`,
        buffers: [{
          arrayStride: attributes * 16, stepMode: "instance",
          attributes: Array.from({ length: attributes }, (_, location) => ({ shaderLocation: location, offset: location * 16, format: "float32x4" })),
        }],
      },
      fragment: { module, entryPoint: name === "mask" ? "text_mask_fragment" : `${kind}_fragment`, targets: [{ format: view, blend }] },
      primitive: { topology: "triangle-list" },
    });
    pipelines.set(name, created);
    return created;
  }

  const handles = new Map();
  let nextHandle = 1;
  const bytes = (pointer, length) => new Uint8Array(memory().buffer, pointer, length);
  let encoder = null, pass = null, target = null, kind = "quad", masked = false, active = null;
  const captures = [];

  const imports = {
    buffer_create(size, uniform) {
      const buffer = device.createBuffer({
        size: Math.max(16, Math.ceil(size / 16) * 16),
        usage: (uniform ? GPUBufferUsage.UNIFORM : GPUBufferUsage.VERTEX) | GPUBufferUsage.COPY_DST,
      });
      const group = uniform ? device.createBindGroup({ layout: uniforms, entries: [{ binding: 0, resource: { buffer } }] }) : null;
      handles.set(nextHandle, { buffer, group });
      return nextHandle++;
    },
    buffer_write(id, offset, pointer, length) {
      device.queue.writeBuffer(handles.get(id).buffer, offset, memory().buffer, pointer, length);
    },
    texture_create(width, height, mask) {
      const texture = device.createTexture({
        size: [width, height], format: mask ? "r8unorm" : "rgba8unorm-srgb",
        usage: GPUTextureUsage.TEXTURE_BINDING | GPUTextureUsage.COPY_DST,
      });
      const group = device.createBindGroup({ layout: textures, entries: [
        { binding: 0, resource: texture.createView() }, { binding: 1, resource: sampler },
      ] });
      handles.set(nextHandle, { texture, group, mask: !!mask, width, height });
      return nextHandle++;
    },
    texture_write(id, x, y, width, height, pointer, length) {
      const { texture, mask } = handles.get(id);
      device.queue.writeTexture({ texture, origin: [x, y] }, bytes(pointer, length),
        { bytesPerRow: width * (mask ? 1 : 4), rowsPerImage: height }, [width, height]);
    },
    texture_clear(id) {
      const { texture, mask, width, height } = handles.get(id);
      device.queue.writeTexture({ texture }, new Uint8Array(width * height * (mask ? 1 : 4)),
        { bytesPerRow: width * (mask ? 1 : 4), rowsPerImage: height }, [width, height]);
    },
    release(id) {
      const handle = handles.get(id);
      handles.delete(id);
      (handle.buffer ?? handle.texture).destroy();
    },
    frame_begin(light) {
      const clear = light ? 1 : 0;
      encoder = device.createCommandEncoder();
      target = context.getCurrentTexture();
      pass = encoder.beginRenderPass({ colorAttachments: [{
        view: target.createView({ format: view }),
        clearValue: { r: clear, g: clear, b: clear, a: 1 }, loadOp: "clear", storeOp: "store",
      }] });
      active = null;
      return 1;
    },
    frame_pause() {
      pass.end();
      device.queue.submit([encoder.finish()]);
    },
    frame_resume() {
      encoder = device.createCommandEncoder();
      pass = encoder.beginRenderPass({ colorAttachments: [{
        view: target.createView({ format: view }), loadOp: "load", storeOp: "store",
      }] });
      active = null;
    },
    set_pipeline(index) { kind = KINDS[index]; },
    set_bind_group(index, id) {
      const handle = handles.get(id);
      if (index === 1) masked = handle.mask;
      pass.setBindGroup(index, handle.group);
    },
    set_vertex_buffer(id) { pass.setVertexBuffer(0, handles.get(id).buffer); },
    set_scissor(x, y, width, height) {
      const right = Math.min(x + width, canvas.width), bottom = Math.min(y + height, canvas.height);
      x = Math.min(x, canvas.width);
      y = Math.min(y, canvas.height);
      pass.setScissorRect(x, y, Math.max(0, right - x), Math.max(0, bottom - y));
    },
    draw(vertices, instances, firstVertex, firstInstance) {
      const selected = pipeline(kind === "text" && masked ? "mask" : kind);
      if (selected !== active) pass.setPipeline(active = selected);
      pass.draw(vertices, instances, firstVertex, firstInstance);
    },
    frame_end() {
      pass.end();
      const waiting = captures.splice(0);
      let readback = null;
      const row = Math.ceil(target.width * 4 / 256) * 256;
      if (waiting.length) {
        readback = device.createBuffer({ size: row * target.height, usage: GPUBufferUsage.COPY_DST | GPUBufferUsage.MAP_READ });
        encoder.copyTextureToBuffer({ texture: target }, { buffer: readback, bytesPerRow: row }, [target.width, target.height]);
      }
      device.queue.submit([encoder.finish()]);
      if (readback) finishCapture(readback, row, target.width, target.height, waiting);
      encoder = pass = target = null;
    },
  };

  /** Copy the presented frame's exact sRGB pixels out as RGBA. */
  async function finishCapture(buffer, row, width, height, waiting) {
    await buffer.mapAsync(GPUMapMode.READ);
    const source = new Uint8Array(buffer.getMappedRange());
    const pixels = new Uint8ClampedArray(width * height * 4);
    const bgra = format.startsWith("bgra");
    for (let y = 0; y < height; y++) {
      const line = source.subarray(y * row, y * row + width * 4);
      pixels.set(line, y * width * 4);
      if (bgra) for (let x = y * width * 4; x < (y + 1) * width * 4; x += 4) [pixels[x], pixels[x + 2]] = [pixels[x + 2], pixels[x]];
    }
    buffer.destroy();
    for (const resolve of waiting) resolve(new ImageData(pixels, width, height));
  }
  const capture = () => new Promise(resolve => captures.push(resolve));
  return { imports, capture };
}
