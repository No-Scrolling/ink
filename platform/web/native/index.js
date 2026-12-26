// Native modules for apps in the browser. Each operation receives its JSON payload and returns a
// JSON string, or `{ value, bytes }` for binary results. Unsupported operations fail as
// unavailable, as they do on devices without the capability.

import { NativeError } from "./error.js";
import { networkModule, proxyFetch } from "./network.js";
import { audioModule } from "./audio.js";
import { audioCaptureModule } from "./audio-capture.js";
import { videoModule } from "./video.js";
import { locationModule, permissionsModule } from "./device.js";

function storeModule(namespace) {
  const prefix = `ink:${namespace}:store:`;
  const read = key => {
    try { return JSON.parse(localStorage.getItem(prefix + key) ?? "null"); } catch { return null; }
  };
  const write = (key, payload) => {
    const revision = (read(key)?.revision ?? 0) + 1;
    localStorage.setItem(prefix + key, JSON.stringify({ revision, version: payload.version, value: payload.value }));
  };
  return {
    async get({ key }) { return JSON.stringify(read(key)); },
    async replace(payload) {
      write(payload.key, payload);
      return '{"committed":true}';
    },
    async write(payload) {
      const committed = (read(payload.key)?.revision ?? 0) === payload.revision;
      if (committed) write(payload.key, payload);
      return JSON.stringify({ committed });
    },
  };
}

function connectivityModule(send) {
  const state = () => ({ status: navigator.onLine ? "connected" : "offline" });
  const changed = () => send({ type: "connectivity-changed", data: state() });
  return {
    async snapshot() { return JSON.stringify(state()); },
    async watch() {
      addEventListener("online", changed);
      addEventListener("offline", changed);
      return JSON.stringify(state());
    },
    async unwatch() {
      removeEventListener("online", changed);
      removeEventListener("offline", changed);
      return "null";
    },
  };
}

/** The page's own level, which it also changes with `ink:volume`, as a phone's buttons do. */
function deviceVolumeModule(send) {
  let volume = 1;
  addEventListener("ink:volume", event => {
    volume = Math.min(1, Math.max(0, Number(event.detail) || 0));
    send({ type: "device-volume-changed", data: volume });
  });
  const read = async () => JSON.stringify(volume);
  return {
    watch: read,
    unwatch: read,
    set({ value }) {
      dispatchEvent(new CustomEvent("ink:volume", { detail: value }));
      return read();
    },
  };
}

export function createModules({ namespace, emit, send, storeMediaPreview, playbackClock, captureState, audioAnalysis, app }) {
  const capture = audioCaptureModule({ namespace, emit, captureState, audioAnalysis });
  const player = audioModule({ emit, playbackClock, recordings: capture.recordings });
  let camera;
  const modules = {
    network: networkModule(),
    files: capture.files,
    audio: {
      ...player,
      activate(recipe, context) {
        if (["pitch", "level", "recorder"].includes(recipe?.kind)) return capture.activate(recipe, context);
        return player.activate(recipe, context);
      },
      deactivate(payload, context) {
        return (capture.has(context.controller) ? capture : player).deactivate(payload, context);
      },
      stop(payload, context) {
        return (capture.has(context.controller) ? capture : player).stop(payload, context);
      },
      start: capture.start,
      observeMeasurements: capture.observeMeasurements,
      cancel: capture.cancel,
      delete: capture.delete,
    },
    // Videos from other sources, such as an `ink-media://` library, come from the files module's
    // `video` operation, which returns a URL.
    video: videoModule({ emit, playbackClock, async resolve(source) {
      const handler = modules.files?.video;
      if (!handler) throw new NativeError("unavailable", "This video is not available in the browser");
      return handler.call(modules.files, { source });
    } }),
    camera: {
      async activate(recipe, context) {
        if (recipe.kind !== "scanner") throw new NativeError("unavailable", "Photo capture is not available in the browser");
        const { cameraModule } = await import("./camera.js");
        context.signal.throwIfAborted();
        camera ??= cameraModule({ emit });
        return camera.activate(recipe, context);
      },
      deactivate(payload, context) { return camera.deactivate(payload, context); },
      open(payload, context) { return camera.open(payload, context); },
      mount(portal, place) { camera?.mount(portal, place); },
    },
    store: storeModule(namespace),
    permissions: permissionsModule(),
    location: locationModule(),
    connectivity: connectivityModule(send),
    "device-volume": deviceVolumeModule(send),
    interaction: {
      async haptic() { return "null"; },
    },
    external: {
      async "open-url"({ url }) {
        window.open(url, "_blank", "noopener");
        return "null";
      },
    },
  };
  Object.assign(modules, app?.({ NativeError, proxyFetch, emit, send, storeMediaPreview, namespace, modules: { ...modules } }));
  const warned = new Set();
  return {
    modules,
    async call(module, operation, payload, context) {
      const handler = modules[module]?.[operation];
      if (!handler) {
        const name = `${module}.${operation}`;
        if (!warned.has(name)) {
          warned.add(name);
          console.warn(`Ink: ${name} is not available in the browser`, payload);
        }
        // LightOS features need a Light Phone, as on devices running older LightOS versions.
        if (module === "light-sdk") throw new NativeError("unsupported", "LightOS features need a Light Phone");
        throw new NativeError("unavailable", `${name} is not available in the browser`);
      }
      return handler.call(modules[module], payload, context);
    },
  };
}
