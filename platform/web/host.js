// Ink's browser host. It plays the part of Android's InkHost: the app runs in a worker, while this
// thread owns the engine, input, frame scheduling and native modules.

import { createGpu } from "./gpu.js";
import { wasi } from "./wasi.js";
import { createModules } from "./native/index.js";
import { NativeError } from "./native/error.js";
import { decodeBlob, decodeImage, rasteriseGlyph } from "./native/images.js";

// Light Phone III's 1080 × 1240 screen is 27:31. The canvas keeps that ratio in whole device
// pixels, so Ink renders natively at the displayed size and the browser never resamples it.
const WIDTH = 1080, HEIGHT = 1240, STEPS = 40;
const MARGIN = 32;
// Light Phone III: 480 dpi, so Android's view configuration (in dp) scales by 3.
const DENSITY = 3;
const TOUCH_SLOP = 8, MIN_FLING = 50, MAX_FLING = 8000;
const LONG_PRESS_MS = 400;
const POINTER_CHANGED = 1, POINTER_CAPTURED = 1 << 2;
const SCROLL_CHANGED = 1, SCROLL_PENDING = 2;

// Fallback fonts for characters Public Sans lacks, in the order Ink's native renderer uses them.
const FONTS = ["NotoSansSymbols-Regular-Subsetted.ttf", "NotoSansSymbols-Regular-Subsetted2.ttf"];

const canvas = document.querySelector("canvas");
const status = document.querySelector("#status");
const fail = error => {
  console.error(error);
  status.textContent = String(error?.message ?? error);
  status.hidden = false;
};

class SplineFling {
  static rate = Math.log(0.78) / Math.log(0.9);
  friction = 0.015;
  finished = true;
  start(velocity, time, density) {
    this.coefficient = 9.80665 * 39.37 * (density * 160) * 0.84;
    this.started = time;
    this.position = 0;
    this.velocity = Math.abs(velocity);
    const deceleration = Math.log(0.35 * this.velocity / (this.friction * this.coefficient));
    this.duration = Math.trunc(1000 * Math.exp(deceleration / (SplineFling.rate - 1)));
    this.distance = Math.trunc(this.friction * this.coefficient
      * Math.exp(SplineFling.rate / (SplineFling.rate - 1) * deceleration) * Math.sign(velocity));
    this.finished = false;
  }
  advance(time) {
    if (this.finished) return false;
    const elapsed = Math.max(0, time - this.started);
    if (elapsed >= this.duration) {
      this.position = this.distance;
      this.velocity = 0;
      this.finished = true;
      return true;
    }
    const t = elapsed / this.duration;
    let low = 0, high = 1;
    for (let step = 0; step < 28; step++) {
      const u = (low + high) / 2;
      if (3 * u * (1 - u) * ((1 - u) * 0.175 + u * 0.35) + u * u * u < t) low = u; else high = u;
    }
    const u = (low + high) / 2;
    this.position = this.distance * (1.5 * u - 0.5 * u * u * u);
    this.velocity = Math.abs(this.distance) * (1.5 * (1 - u * u)) / (0.525 + 1.425 * u * u) * 1000 / this.duration;
    return true;
  }
  stop() { this.finished = true; }
}

async function start(worker) {
  // Place the screen's frame before downloading the app, so it shows while the app loads.
  let width = WIDTH, height = HEIGHT;
  // An app's page can mark an element with data-ink-screen, such as a device's screen in a
  // picture of the device. The canvas then fills that element instead of the window.
  const screen = document.querySelector("[data-ink-screen]");
  function fit() {
    const ratio = devicePixelRatio;
    const area = screen ? screen.getBoundingClientRect() : { left: MARGIN, top: MARGIN, width: innerWidth - MARGIN * 2, height: innerHeight - MARGIN * 2 };
    const step = Math.max(1, Math.min(STEPS,
      Math.floor(area.width * ratio / (WIDTH / STEPS)),
      Math.floor(area.height * ratio / (HEIGHT / STEPS))));
    width = WIDTH / STEPS * step;
    height = HEIGHT / STEPS * step;
    if (canvas.width !== width) canvas.width = width;
    if (canvas.height !== height) canvas.height = height;
    Object.assign(canvas.style, {
      width: `${width / ratio}px`, height: `${height / ratio}px`,
      left: `${Math.round(area.left * ratio + (area.width * ratio - width) / 2) / ratio}px`,
      top: `${Math.round(area.top * ratio + (area.height * ratio - height) / 2) / ratio}px`,
      visibility: "visible",
    });
  }
  const refits = new Set();
  const refit = () => {
    fit();
    for (const listener of refits) listener();
  };
  // Safari shows nothing on a WebGPU canvas resized before its context exists until it is
  // resized again, so create the context before fit() sizes it.
  canvas.getContext("webgpu");
  fit();
  addEventListener("resize", refit);
  if (screen) new ResizeObserver(refit).observe(screen);
  let memory;
  const [module, gpu, { app, icons, appModules, primaryFonts }] = await Promise.all([
    WebAssembly.compileStreaming(fetch("ink.wasm")),
    createGpu(canvas, fetch("shader.wgsl").then(response => response.text()), () => memory),
    loadAppAssets(),
  ]);
  const instance = await WebAssembly.instantiate(module, {
    wasi_snapshot_preview1: wasi(() => memory),
    ink_gpu: gpu.imports,
  });
  const ink = instance.exports;
  memory = ink.memory;
  const encoder = new TextEncoder(), decoder = new TextDecoder();

  function copyBytes(bytes) {
    const pointer = ink.ink_alloc(bytes.length);
    new Uint8Array(memory.buffer, pointer, bytes.length).set(bytes);
    return pointer;
  }

  for (const [weight, font] of primaryFonts) {
    if (!ink.ink_install_primary_font(weight, copyBytes(font), font.length)) {
      throw new Error("Could not install Public Sans");
    }
  }

  /** Copy `data` into wasm memory for the duration of `use`. */
  function withBytes(data, use) {
    const bytes = typeof data === "string" ? encoder.encode(data) : data;
    const pointer = copyBytes(bytes);
    try { return use(pointer, bytes.length); } finally { ink.ink_free(pointer, bytes.length); }
  }

  const slot = ink.ink_alloc(16);
  const glyphs = [];
  let loadingFallbackFonts = false;
  let field = null;
  // Whether the app has committed a scene, a frame of it has been drawn, and the page has been told.
  let committed = false, presented = false, ready = false;
  const deliver = (source, bytes) => worker.postMessage({ type: "receive", source, bytes }, bytes ? [bytes.buffer] : []);
  const requests = new Map();
  const native = createModules({
    namespace: app.package,
    app: appModules,
    captureState(controller, state) {
      if (withBytes(state, (pointer, length) => call("ink_capture_state", controller, pointer, length))) requestFrame();
    },
    audioAnalysis: {
      worklet: new URL("./audio-input.js", import.meta.url),
      activate: (id, pitch, referenceHz) => ink.ink_audio_activate(id, pitch, referenceHz),
      deactivate: id => ink.ink_audio_deactivate(id),
      measure(samples, ids, publish) {
        withBytes(new Uint8Array(samples.buffer), pointer => {
          for (const id of ids) {
            if (!ink.ink_audio_process(id, pointer, samples.length, slot)) continue;
            const [start, length] = new Uint32Array(memory.buffer, slot, 2);
            publish(id, JSON.parse(decoder.decode(new Uint8Array(memory.buffer, start, length))));
          }
        });
      },
    },
    playbackClock(controller, position, duration, playing, speed) {
      if (position === null) return void call("ink_remove_playback_clock", controller);
      if (call("ink_playback_clock", controller, position / 1000, duration / 1000, playing, speed)) requestFrame();
    },
    emit: (controller, value) => deliver(JSON.stringify({ type: "controller", id: controller, value })),
    send: message => deliver(JSON.stringify(message)),
    async storeMediaPreview(src, blob) {
      const { width, height, pixels } = await decodeBlob(blob, { width: 64, height: 64, fit: "cover" });
      return withBytes(src, (url, urlLength) => withBytes(new Uint8Array(pixels.buffer), (pointer, length) =>
        call("ink_store_media_preview", url, urlLength, pointer, length, width, height)));
    },
  });

  function drain() {
    ink.ink_outbox(slot);
    const [pointer, length] = new Uint32Array(memory.buffer, slot, 2);
    if (!length) return;
    const records = decoder.decode(new Uint8Array(memory.buffer, pointer, length));
    ink.ink_outbox_clear();
    for (const record of records.split("\n")) {
      if (!record) continue;
      const body = record.slice(1);
      switch (record[0]) {
        case "J": deliver(body); break;
        case "R": sceneRequest(JSON.parse(body)); break;
        case "F":
          loadingFallbackFonts = true;
          loadFallbackFonts().catch(fail);
          break;
        case "G": glyphs.push(JSON.parse(body)); break;
        case "T": field = body ? JSON.parse(body) : null; break;
        case "C": console.error("React commit rejected:", JSON.parse(body)); break;
        case "E": fail(JSON.parse(body)); break;
      }
    }
  }
  const call = (name, ...args) => {
    const result = ink[name](...args);
    drain();
    return result;
  };
  async function loadFallbackFonts() {
    const [first, second] = await Promise.all(FONTS.map(loadFont));
    // The engine owns the font buffers to avoid a second copy in linear memory.
    if (call("ink_install_fonts", copyBytes(first), first.length, copyBytes(second), second.length)) {
      loadingFallbackFonts = false;
      requestFrame();
    }
  }

  if (!withBytes(new Uint8Array(icons), (pointer, length) => call("ink_start", pointer, length, width, height))) return;
  // Read the next frame's pixels before the browser composites the canvas.
  globalThis.ink = {
    capture() {
      const frame = gpu.capture();
      requestFrame();
      return frame;
    },
  };

  async function sceneRequest(request) {
    if (request.kind === "cancel") {
      requests.get(request.id)?.abort();
      requests.delete(request.id);
      return;
    }
    const controller = new AbortController();
    requests.set(request.id, controller);
    const timeout = request.timeout > 0 ? setTimeout(() => controller.abort(), request.timeout) : 0;
    const payload = JSON.parse(request.payload || "null");
    try {
      if (request.kind === "image") {
        const image = await decodeImage(request.module, payload, request.target, controller.signal, native.modules);
        if (!requests.has(request.id)) return;
        const update = withBytes(new Uint8Array(image.pixels.buffer), (pointer, length) =>
          call("ink_complete_image", request.id, image.width, image.height, pointer, length));
        if (update) {
          // Treat the last blocking image like a commit for the first frame.
          if (!presented && !ink.ink_image_wait()) requestCommitFrame();
          else requestFrame();
        }
      } else {
        await native.call(request.module, request.operation, payload, { signal: controller.signal, controller: request.controller });
        if (call("ink_complete_action", request.id)) requestFrame();
      }
    } catch (error) {
      if (!requests.has(request.id)) return;
      if (request.kind === "image") console.warn("Ink image failed:", payload?.url ?? payload?.source, error);
      if (withBytes(String(error?.message ?? error), (pointer, length) => call("ink_fail_request", request.id, pointer, length))) requestFrame();
    } finally {
      clearTimeout(timeout);
      requests.delete(request.id);
    }
  }

  const calls = new Map();
  async function appCall(message, bytes) {
    const controller = new AbortController();
    calls.set(message.id, controller);
    // As on Android, the host enforces the app's deadline and drops a late result.
    const deadline = setTimeout(() => {
      if (!calls.delete(message.id)) return;
      controller.abort();
      deliver(JSON.stringify({ type: "result", id: message.id, kind: "timeout", message: `${message.module}.${message.operation} timed out`, retryable: true }));
    }, message.timeoutMs);
    let result;
    try {
      const value = await native.call(message.module, message.operation, message.payload, {
        signal: controller.signal, bytes, controller: message.controller,
      });
      result = typeof value === "string" ? { value } : value;
    } catch (error) {
      result = { error: error instanceof NativeError ? error : new NativeError("unexpected", String(error?.message ?? error)) };
    }
    clearTimeout(deadline);
    if (!calls.delete(message.id)) return;
    if (result.error) {
      const { kind, message: text, retryable } = result.error;
      deliver(JSON.stringify({ type: "result", id: message.id, kind, message: text, retryable }));
    } else {
      deliver(JSON.stringify({ type: "result", id: message.id, value: result.value }), result.bytes);
    }
  }

  function onWorkerMessage(data) {
    switch (data.type) {
      case "commit":
        withBytes(data.batch, (pointer, length) => call("ink_commit", pointer, length));
        committed = true;
        requestCommitFrame();
        break;
      case "post": {
        const message = JSON.parse(data.message);
        if (message.type === "call") appCall(message, data.bytes);
        else if (message.type === "cancel") {
          calls.get(message.id)?.abort();
          calls.delete(message.id);
        } else if (message.type === "appearance") {
          if (call("ink_set_colour_scheme", message.colourScheme === "light")) requestFrame();
        } else if (message.type === "log") {
          (message.level === "error" ? console.error : console.log)(message.message);
        } else if (message.type === "error") fail(message.message);
        break;
      }
      case "error": fail(data.message); break;
    }
  }
  if (app.development) {
    // Compatible rebuilds run in the live app, keeping its state, as `ink dev` does on Android.
    new EventSource("__ink/events").onmessage = ({ data }) => {
      const [event, generation] = data.split(" ");
      if (event !== "refresh") return location.reload();
      status.hidden = true;
      worker.postMessage({ type: "refresh", source: new URL(`app/app.js?generation=${generation}`, location.href).href });
    };
  }

  // Frames follow InkHost: present on change, then animate while the scene asks for it.
  let renderPending = false, frameHandle = 0, frameTimer = 0, frameDelayed = false;
  let waitingFlingVelocity = 0, lastFlingY = 0, captured = false, touchActive = false;
  const pendingMoves = new Map();
  const fling = new SplineFling();
  // Android's thresholds are in pixels at the device's density; the canvas may be smaller.
  const density = () => DENSITY * width / WIDTH;

  function requestFrame() {
    renderPending = true;
    postFrame();
  }

  function requestCommitFrame() {
    renderPending = true;
    if (!touchActive && !pendingMoves.size && fling.finished && !waitingFlingVelocity && !ink.ink_has_animations()) {
      cancelFrame();
      queueMicrotask(() => { if (renderPending) frame(performance.now()); });
    } else postFrame();
  }

  function cancelFrame() {
    cancelAnimationFrame(frameHandle);
    clearTimeout(frameTimer);
    frameHandle = frameTimer = 0;
  }

  function postFrame() {
    const delay = renderPending || pendingMoves.size || !fling.finished ? 0 : ink.ink_next_frame();
    const posted = frameHandle || frameTimer;
    if (delay < 0 || (posted && (!frameDelayed || delay > 0))) return;
    cancelFrame();
    frameDelayed = delay > 0;
    if (frameDelayed) frameTimer = setTimeout(() => { frameTimer = 0; frameHandle = requestAnimationFrame(frame); }, delay);
    else frameHandle = requestAnimationFrame(frame);
  }

  let revealTimer = 0;
  // The first frame with the app's content tells the page, which can show a loading state until then.
  function announceReady() {
    if (ready || !committed) return;
    ready = true;
    document.documentElement.dataset.ink = "ready";
    dispatchEvent(new Event("ink:ready"));
  }
  function present() {
    if (loadingFallbackFonts) return;
    clearTimeout(revealTimer);
    const wait = ink.ink_image_wait();
    if (wait > 0) revealTimer = setTimeout(requestFrame, wait);
    for (let attempt = 0; attempt < 8; attempt++) {
      const outcome = call("ink_render");
      if (outcome !== 3) {
        presented ||= committed && outcome === 1;
        // Content that moved under a still mouse changes what it is over.
        showCursor();
        // Only a drawn frame counts: one skipped while the screen's images load would show it blank.
        if (presented) announceReady();
        return;
      }
      for (const { id, grapheme, size } of glyphs.splice(0)) {
        const pixels = rasteriseGlyph(grapheme, size) ?? new Uint8ClampedArray();
        withBytes(new Uint8Array(pixels.buffer), (pointer, length) => call("ink_install_glyph", id, pointer, length));
      }
    }
    requestFrame();
  }

  function frame(time) {
    frameHandle = 0;
    const pending = renderPending;
    renderPending = false;
    let changed = call("ink_animate") || pending;
    changed = flushMoves() || changed;
    if (pending && waitingFlingVelocity) {
      const scrolled = call("ink_scroll_by", 1);
      if (scrolled === SCROLL_CHANGED) {
        startFling(waitingFlingVelocity, time);
        changed = true;
      } else if (!scrolled) waitingFlingVelocity = 0;
    }
    if (fling.advance(time)) {
      const delta = fling.position - lastFlingY;
      lastFlingY = fling.position;
      if (delta) {
        const scrolled = call("ink_scroll_by", delta);
        if (scrolled === SCROLL_CHANGED) changed = true;
        else if (scrolled === SCROLL_PENDING) {
          waitingFlingVelocity = Math.trunc(fling.velocity * Math.sign(delta));
          fling.stop();
        } else fling.stop();
      }
    }
    if (changed) present();
    syncKeyboard();
    postFrame();
  }

  function startFling(velocity, time = performance.now()) {
    lastFlingY = 0;
    waitingFlingVelocity = 0;
    fling.start(velocity, time, density());
    postFrame();
  }

  function stopFling() {
    waitingFlingVelocity = 0;
    fling.stop();
    pendingMoves.clear();
  }

  // Pointer input in screen pixels, with Android's slop, long press and fling thresholds.
  const position = event => {
    const bounds = canvas.getBoundingClientRect();
    return [(event.clientX - bounds.left) * width / bounds.width, (event.clientY - bounds.top) * height / bounds.height];
  };
  const pointerResult = flags => {
    captured ||= (flags & POINTER_CAPTURED) !== 0;
    return (flags & POINTER_CHANGED) !== 0;
  };
  function flushMoves() {
    let changed = false;
    for (const [id, [x, y]] of pendingMoves) changed = pointerResult(call("ink_pointer", 2, id, x, y)) || changed;
    pendingMoves.clear();
    return changed;
  }
  let gesture = null;
  // Like Android's ScaleGestureDetector, a second finger on a zoomable image takes the gesture.
  const fingers = new Map();
  let pinch = null;
  const spread = ids => {
    const [[ax, ay], [bx, by]] = ids.map(id => fingers.get(id));
    return [Math.hypot(ax - bx, ay - by), (ax + bx) / 2, (ay + by) / 2];
  };
  function endPinch() {
    pinch = null;
    call("ink_image_pinch_end");
    touchActive = false;
    requestFrame();
  }
  canvas.addEventListener("pointerdown", event => {
    // A touch stops a wheel glide, as it stops a fling.
    cancelAnimationFrame(wheelFrame);
    wheelFrame = 0;
    wheelPending = 0;
    if (event.pointerType === "touch") fingers.set(event.pointerId, position(event));
    if (fingers.size === 2 && !pinch) {
      const ids = [...fingers.keys()];
      const [distance, x, y] = spread(ids);
      if (distance > 0 && call("ink_image_pinch_begin", x, y)) {
        if (gesture) clearTimeout(gesture.longPress);
        gesture = null;
        pendingMoves.clear();
        stopFling();
        touchActive = true;
        pinch = { ids, distance };
        requestFrame();
      }
    }
    if (event.button !== 0 || gesture || pinch) return;
    // Synthetic pointers have no capture target; drags still track through window events.
    try { canvas.setPointerCapture(event.pointerId); } catch {}
    const [x, y] = position(event);
    stopFling();
    touchActive = true;
    captured = false;
    gesture = { id: event.pointerId, startX: x, startY: y, samples: [[event.timeStamp, y]] };
    gesture.longPress = setTimeout(() => {
      gesture.longPress = 0;
      if (pointerResult(call("ink_pointer", 4, 0, x, y))) requestFrame();
      postFrame();
    }, LONG_PRESS_MS);
    if (pointerResult(call("ink_pointer", 0, 0, x, y))) requestFrame();
    postFrame();
  });
  // A mouse shows what it is over: a hand over controls, a text cursor over fields.
  const CURSORS = ["", "pointer", "text"];
  let hover = null;
  const showCursor = () => {
    if (!hover) return;
    const cursor = CURSORS[ink.ink_cursor(...hover)] ?? "";
    if (canvas.style.cursor !== cursor) canvas.style.cursor = cursor;
  };
  canvas.addEventListener("pointerleave", () => { hover = null; canvas.style.cursor = ""; });
  canvas.addEventListener("pointermove", event => {
    if (event.pointerType === "mouse") {
      hover = position(event);
      showCursor();
    }
    if (fingers.has(event.pointerId)) fingers.set(event.pointerId, position(event));
    if (pinch && fingers.has(event.pointerId)) {
      if (!pinch.ids.includes(event.pointerId)) return;
      const [distance, x, y] = spread(pinch.ids);
      if (distance > 0) {
        if (call("ink_image_pinch_update", distance / pinch.distance, x, y)) requestFrame();
        pinch.distance = distance;
      }
      return;
    }
    if (gesture?.id !== event.pointerId) return;
    const [x, y] = position(event);
    gesture.samples.push([event.timeStamp, y]);
    if (gesture.samples.length > 20) gesture.samples.shift();
    if (gesture.longPress && Math.hypot(x - gesture.startX, y - gesture.startY) > TOUCH_SLOP * density()) {
      clearTimeout(gesture.longPress);
      gesture.longPress = 0;
    }
    pendingMoves.set(0, [x, y]);
    postFrame();
  });
  const finish = cancel => event => {
    fingers.delete(event.pointerId);
    if (pinch?.ids.includes(event.pointerId)) endPinch();
    if (gesture?.id !== event.pointerId) return;
    const [x, y] = position(event);
    clearTimeout(gesture.longPress);
    touchActive = false;
    let velocity = 0;
    if (!cancel) {
      gesture.samples.push([event.timeStamp, y]);
      const recent = gesture.samples.filter(([time]) => event.timeStamp - time <= 100);
      const [firstTime, firstY] = recent[0];
      const elapsed = (event.timeStamp - firstTime) / 1000;
      const limit = MAX_FLING * density();
      const speed = elapsed > 0 ? Math.max(-limit, Math.min(limit, (y - firstY) / elapsed)) : 0;
      if (Math.abs(y - gesture.startY) > TOUCH_SLOP * density() && Math.abs(speed) >= MIN_FLING * density()) velocity = -speed;
    }
    gesture = null;
    const moved = flushMoves();
    const changed = pointerResult(call("ink_pointer", cancel ? 3 : 1, 0, x, y)) || moved;
    if (changed) requestFrame();
    postFrame();
    if (velocity && !captured) startFling(velocity);
    captured = false;
  };
  canvas.addEventListener("pointerup", finish(false));
  canvas.addEventListener("pointercancel", finish(true));
  // A mouse wheel moves in large steps, so each step glides over a few frames, as pages do in the
  // browser. Trackpads send small steps every frame and scroll at once.
  const WHEEL_GLIDE_MS = 80, WHEEL_STEP = HEIGHT / 25;
  let wheelPending = 0, wheelFrame = 0, wheelTime = 0;
  function glide(time) {
    const elapsed = Math.max(1, time - wheelTime);
    wheelTime = time;
    let delta = wheelPending * (1 - Math.exp(-elapsed / WHEEL_GLIDE_MS));
    if (Math.abs(wheelPending - delta) < 0.5) delta = wheelPending;
    wheelPending -= delta;
    const result = call("ink_scroll_by", delta);
    if (result === SCROLL_CHANGED) requestFrame();
    // At either end the rest of the step has nowhere to go.
    else if (result !== SCROLL_PENDING) wheelPending = 0;
    wheelFrame = wheelPending ? requestAnimationFrame(glide) : 0;
  }
  canvas.addEventListener("wheel", event => {
    event.preventDefault();
    const bounds = canvas.getBoundingClientRect();
    const scale = event.deltaMode === 1 ? 40 * height / HEIGHT : event.deltaMode === 2 ? height : height / bounds.height;
    const delta = event.deltaY * scale;
    stopFling();
    // Wheels report lines or pages, or notches of 120 in the legacy wheelDeltaY; trackpads report
    // pixels. Browsers without wheelDeltaY fall back to the step's size.
    const notch = event.wheelDeltaY === undefined
      ? Math.abs(delta) >= WHEEL_STEP * height / HEIGHT
      : event.wheelDeltaY !== 0 && event.wheelDeltaY % 120 === 0;
    if (event.deltaMode === 0 && !notch) {
      cancelAnimationFrame(wheelFrame);
      wheelFrame = 0;
      wheelPending = 0;
      if (call("ink_scroll_by", delta) === SCROLL_CHANGED) requestFrame();
      return;
    }
    wheelPending += delta;
    if (!wheelFrame) {
      wheelTime = performance.now();
      wheelFrame = requestAnimationFrame(glide);
    }
  }, { passive: false });
  // Typing goes through a hidden field, so the browser's own editing, IME and paste work.
  // Like Android's EditText overlay, the page draws the caret over Ink's text.
  const keyboard = document.querySelector("#keyboard");
  const caret = document.querySelector("#caret");
  let editing = null, placed = "", synced = "";
  const portalSlot = ink.ink_alloc(72);
  let videoPlaced = "", cameraPlaced = "";
  function placePortal(element, { rect: [x, y, w, h], clip: [cx, cy, cw, ch] }) {
    const bounds = canvas.getBoundingClientRect(), ratio = devicePixelRatio;
    Object.assign(element.style, {
      left: `${bounds.left + Math.round(x) / ratio}px`, top: `${bounds.top + Math.round(y) / ratio}px`,
      width: `${Math.round(w) / ratio}px`, height: `${Math.round(h) / ratio}px`,
      clipPath: `inset(${(cy - y) / ratio}px ${(x + w - cx - cw) / ratio}px ${(y + h - cy - ch) / ratio}px ${(cx - x) / ratio}px)`,
    });
  }
  function syncPortal(read, module, placed) {
    const values = read?.(portalSlot) ? new Float64Array(memory.buffer, portalSlot, 9) : null;
    const key = values ? values.join(" ") : "";
    if (key !== placed) {
      const portal = values && { controller: values[0], rect: values.slice(1, 5), clip: values.slice(5, 9) };
      module.mount?.(portal, placePortal);
    }
    return key;
  }

  function placeCaret() {
    if (loadingFallbackFonts) return;
    if (!ink.ink_text_input_caret(slot)) {
      caret.hidden = true;
      placed = "";
      return;
    }
    const [x, y, w, h] = new Float32Array(memory.buffer, slot, 4);
    // The canvas maps 1:1 to device pixels, so the caret snaps to whole ones as Ink's own lines do.
    const bounds = canvas.getBoundingClientRect(), ratio = devicePixelRatio;
    const pixels = value => `${value / ratio}px`;
    const next = [bounds.left * ratio + Math.round(x), bounds.top * ratio + Math.round(y), Math.max(1, Math.round(w)), Math.round(h)].map(pixels).join(" ");
    if (next === placed) return;
    placed = next;
    const [left, top, caretWidth, caretHeight] = next.split(" ");
    Object.assign(caret.style, { left, top, width: caretWidth, height: caretHeight });
    caret.hidden = false;
    // Restart the blink so the caret stays solid while it moves.
    caret.getAnimations().forEach(animation => { animation.currentTime = 0; });
  }
  // Zoom and moving to another display change the pixel ratio, which also fires resize.
  // refit() has already sized the canvas.
  refits.add(() => {
    call("ink_set_viewport", width, height);
    placed = "";
    videoPlaced = cameraPlaced = null;
    requestFrame();
  });
  function syncKeyboard() {
    const state = ink.ink_text_input_state();
    placeCaret();
    videoPlaced = syncPortal(ink.ink_video_portal, native.modules.video, videoPlaced);
    cameraPlaced = syncPortal(ink.ink_camera_portal, native.modules.camera, cameraPlaced);
    if (!(state & 1)) {
      if (editing !== null) {
        editing = null;
        keyboard.blur();
      }
      return;
    }
    call("ink_text_input_context");
    if (!field) return;
    if (field.id === editing) {
      // The app changed the text, such as clearing a message once it is sent, while nothing was typed
      // since: the field follows it, so the next key does not bring the old text back.
      if (field.text !== synced && keyboard.value === synced) {
        keyboard.value = field.text;
        keyboard.setSelectionRange(field.cursor, field.cursor);
      }
      // A tap inside the field moves Ink's cursor; typing continues from there.
      else if (keyboard.value === field.text && keyboard.selectionEnd !== field.cursor) keyboard.setSelectionRange(field.cursor, field.cursor);
      synced = field.text;
      return;
    }
    editing = field.id;
    synced = field.text;
    keyboard.value = field.text;
    keyboard.inputMode = state & 2 ? "numeric" : "text";
    keyboard.focus({ preventScroll: true });
    keyboard.setSelectionRange(field.cursor, field.cursor);
  }
  const edit = (action, value = "") => {
    if (withBytes(value, (pointer, length) => call("ink_text_edit", action, pointer, length))) requestFrame();
    syncKeyboard();
  };
  const update = () => {
    call("ink_text_input_context");
    // Single-line fields take pasted line breaks as spaces, and numeric fields drop them.
    const state = ink.ink_text_input_state();
    if ((state >> 2 & 3) !== 0 && /[\r\n]/.test(keyboard.value)) {
      const single = text => text.replace(/\r\n?|\n/g, state & 2 ? "" : " ");
      const cursor = single(keyboard.value.slice(0, keyboard.selectionEnd)).length;
      keyboard.value = single(keyboard.value);
      keyboard.setSelectionRange(cursor, cursor);
    }
    if (!field || (keyboard.value === field.text && keyboard.selectionEnd === field.cursor)) return;
    // The engine applies an edit only to the text it last saw, like Android's editor bridge.
    edit(4, JSON.stringify({ id: field.id, text: field.text, value: keyboard.value, selection: keyboard.selectionEnd }));
  };
  keyboard.addEventListener("input", update);
  // Arrow keys and clicks move only the selection.
  document.addEventListener("selectionchange", () => { if (document.activeElement === keyboard) update(); });
  keyboard.addEventListener("keydown", event => {
    if (event.isComposing) return;
    // Fields with the Return action take new lines, as Android's keyboard gives them, unless they
    // submit: then Enter submits and Shift+Enter adds the line, as in desktop chat apps.
    const state = ink.ink_text_input_state();
    if (event.key === "Enter" && ((state >> 2 & 3) !== 0 || (state & 16 && !event.shiftKey))) edit(2);
    else if (event.key === "Escape") edit(3);
    else return;
    event.preventDefault();
    event.stopPropagation();
  });

  addEventListener("keydown", event => {
    if (event.target === keyboard) return;
    if (event.key === "Escape" || (event.key === "Backspace" && document.activeElement === document.body)) {
      event.preventDefault();
      if (call("ink_back")) requestFrame();
    }
  });
  canvas.addEventListener("contextmenu", event => {
    event.preventDefault();
    if (call("ink_back")) requestFrame();
  });
  return onWorkerMessage;
}

async function loadAppAssets() {
  const app = typeof INK_WEB_APP === "undefined" ? await (await fetch("app/ink-web.json")).json() : INK_WEB_APP;
  document.title = app.name;
  const [icons, appModules, primaryFonts] = await Promise.all([
    loadIcons(app.development),
    app.native ? import("./app-native.js").then(module => module.default) : null,
    // Public Sans weights by CSS weight. Development engines embed them.
    app.development ? [] : Promise.all([[400, "Regular"], [300, "Light"], [200, "ExtraLight"]].map(async ([weight, name]) => [weight, await loadFont(`PublicSans-${name}.ttf`)])),
  ]);
  return { app, icons, appModules, primaryFonts };
}

async function loadFont(name) {
  const response = await fetch(`fonts/${name}`);
  if (!response.ok) throw new Error(`Could not load font ${name} (HTTP ${response.status})`);
  return new Uint8Array(await response.arrayBuffer());
}

async function loadIcons(development) {
  const path = development ? "app/ink-icons-v1.bin" : "app/ink-icons-v1.rle.deflate";
  const response = await fetch(path);
  if (!response.ok) throw new Error(`Could not load the icon pack (HTTP ${response.status})`);
  if (development) return response.arrayBuffer();
  const buffer = await new Response(response.body.pipeThrough(new DecompressionStream("deflate"))).arrayBuffer();
  const packed = new Uint8Array(buffer);
  const length = new DataView(buffer).getUint32(0, true);
  if (length > 16 * 1024 * 1024) throw new Error("Icon pack is too large");
  const icons = new Uint8Array(length);
  let written = 0;
  for (let i = 4; i < packed.length; i++) {
    const byte = packed[i];
    if (byte === 0) written += packed[++i] + 1;
    else icons[written++] = byte;
  }
  if (written !== length) throw new Error("Invalid icon pack length");
  return icons.buffer;
}

async function launch() {
  const worker = new Worker(`worker.js?app=${encodeURIComponent(new URL("app/app.js", location.href))}&web=${encodeURIComponent(new URL("app/ink-assets/ink-web.js", location.href))}`);
  worker.onerror = event => fail(event.message);
  // Load the app while the engine starts, then deliver any queued messages in order.
  const started = start(worker).catch(fail);
  worker.onmessage = async ({ data }) => (await started)?.(data);
  const onMessage = await started;
  if (onMessage) worker.onmessage = ({ data }) => onMessage(data);
  else worker.terminate();
}

launch().catch(fail);
