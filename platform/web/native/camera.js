import { NativeError } from "./error.js";
import { createDecoder } from "./scanner-zxing.js";

const SCAN_TIMEOUT = 60_000;
const FRAME_INTERVAL = 125;

function stopStream(stream) {
  for (const track of stream.getTracks()) track.stop();
}

export function cameraModule({ emit }) {
  const recipes = new Map();
  let session = null;
  let preview = null;

  function close(state) {
    session = null;
    clearTimeout(state.timeout);
    if (state.frame !== undefined) state.video.cancelVideoFrameCallback(state.frame);
    if (state.video.srcObject) stopStream(state.video.srcObject);
    state.video.srcObject = null;
    state.element.remove();
  }

  function suspend() {
    recipes.get(session.controller).autoOpen = true;
    close(session);
  }

  function fail(state, kind, message, retryable = true) {
    if (session !== state) return;
    close(state);
    emit(state.controller, { status: "error", error: { kind, message, retryable } });
  }

  function show(state) {
    if (preview?.portal.controller !== state.controller) return;
    state.mounted = true;
    preview.place(state.element, preview.portal);
    state.element.hidden = false;
  }

  function scan(state, config) {
    const decode = createDecoder(config.formats);
    const { video, controller } = state;
    const canvas = new OffscreenCanvas(video.videoWidth, video.videoHeight);
    const context = canvas.getContext("2d", { willReadFrequently: true });
    const luminance = new Uint8Array(canvas.width * canvas.height);
    let nextFrame = 0, lastKey = "", lastScanAt = 0;

    if (!config.continuous) state.timeout = setTimeout(() => {
      fail(state, "timeout", "No code was found before the scanner timed out");
    }, SCAN_TIMEOUT);

    function frame(now) {
      if (session !== state) return;
      if (state.mounted && now >= nextFrame) {
        nextFrame = now + FRAME_INTERVAL;
        try {
          context.drawImage(video, 0, 0, canvas.width, canvas.height);
          const { data } = context.getImageData(0, 0, canvas.width, canvas.height);
          for (let i = 0; i < luminance.length; i++) {
            const pixel = i * 4;
            luminance[i] = (data[pixel] + 2 * data[pixel + 1] + data[pixel + 2]) >> 2;
          }
          const value = decode(luminance, canvas.width, canvas.height);
          if (value) {
            if (!config.continuous) {
              close(state);
              emit(controller, { status: "ready", value });
              return;
            }
            const key = `${value.format}:${value.text}`;
            if (key !== lastKey || now - lastScanAt >= config.intervalMs) {
              lastKey = key;
              lastScanAt = now;
              emit(controller, { status: "active", value });
            }
          }
        } catch (error) {
          fail(state, "decoder", error.message || "Code decoder failed");
          return;
        }
      }
      state.frame = video.requestVideoFrameCallback(frame);
    }
    state.frame = video.requestVideoFrameCallback(frame);
  }

  async function connect(state, config) {
    const video = state.video;
    try {
      if (!navigator.mediaDevices) {
        fail(state, "unavailable", "This browser cannot open a camera", false);
        return;
      }
      const facing = config.facing === "front" ? "user" : "environment";
      const stream = await navigator.mediaDevices.getUserMedia({ video: { facingMode: { ideal: facing }, width: { ideal: 640 }, height: { ideal: 480 } } });
      if (session !== state) {
        stopStream(stream);
        return;
      }
      video.srcObject = stream;
      stream.getVideoTracks()[0].addEventListener("ended", () => fail(state, "unavailable", "Camera stopped"));
      await video.play();
      if (session !== state) return;
      emit(state.controller, { status: "active" });
      scan(state, config);
    } catch (error) {
      if (error.name === "NotAllowedError") fail(state, "permission-denied", "Camera permission is not granted");
      else fail(state, "unavailable", error.message || "Camera is unavailable");
    }
  }

  function open(controller) {
    const recipe = recipes.get(controller);
    if (!recipe) throw new NativeError("unavailable", "Camera session is not active");
    if (session?.controller === controller) return "";
    if (session) throw new NativeError("busy", "Another camera session is open", true);
    if (document.hidden) throw new NativeError("unavailable", "Camera is paused", true);
    const element = document.createElement("div");
    element.className = "ink-camera";
    element.hidden = true;
    const video = document.createElement("video");
    video.playsInline = true;
    video.muted = true;
    video.setAttribute("aria-label", "Scanning for a code");
    if (recipe.config.facing === "front") video.style.transform = "scaleX(-1)";
    element.append(video);
    document.body.append(element);
    const state = { controller, element, video, mounted: false };
    session = state;
    show(state);
    if (!recipe.autoOpen) emit(controller, { status: "opening" });
    recipe.autoOpen = false;
    void connect(state, recipe.config);
    return "";
  }

  function sync() {
    const controller = preview?.portal.controller;
    if (session && session.controller !== controller && (session.mounted || preview)) suspend();
    if (document.hidden) return;
    if (session) show(session);
    else if (recipes.get(controller)?.autoOpen) open(controller);
  }

  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) sync();
    else if (session) suspend();
  });

  return {
    activate({ config }, { controller }) {
      recipes.set(controller, { config, autoOpen: true });
      // Some screens wait for opening before rendering the preview.
      emit(controller, { status: "opening" });
      sync();
      return "";
    },
    deactivate(_payload, { controller }) {
      recipes.delete(controller);
      if (session?.controller === controller) close(session);
      return "";
    },
    open(_payload, { controller }) {
      return open(controller);
    },
    mount(portal, place) {
      preview = portal ? { portal, place } : null;
      sync();
    },
  };
}
