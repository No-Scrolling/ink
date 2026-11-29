// Permissions and location through the browser's own prompts. Browsers ask for camera, microphone
// and location; Ink's other permissions have no browser equivalent and report as blocked.

import { NativeError } from "./error.js";

const BROWSER_PERMISSIONS = {
  camera: "camera",
  microphone: "microphone",
  "location-approximate": "geolocation",
  "location-precise": "geolocation",
};

async function browserState(name) {
  try {
    return (await navigator.permissions.query({ name })).state;
  } catch {
    return "prompt";
  }
}

// Browsers keep a refusal until the person changes the site's settings, which is Android's "blocked".
const inkStatus = state => state === "granted" ? "granted" : state === "denied" ? "blocked" : "denied";

function position(precise, maximumAge, timeout) {
  if (!navigator.geolocation) return Promise.reject(new NativeError("unavailable", "This browser has no location service"));
  return new Promise((resolve, reject) => navigator.geolocation.getCurrentPosition(resolve, error => reject(locationError(error)), {
    enableHighAccuracy: precise, maximumAge, timeout,
  }));
}

function locationError(error) {
  if (error.code === error.PERMISSION_DENIED) return new NativeError("permission-denied", "Location permission has not been granted");
  if (error.code === error.TIMEOUT) return new NativeError("timeout", "Location timed out", true);
  return new NativeError("unavailable", error.message || "Location is unavailable", true);
}

const fix = ({ coords, timestamp }) => ({
  latitude: coords.latitude, longitude: coords.longitude, accuracy: coords.accuracy,
  timestamp: Math.round(timestamp), provider: "browser",
});

export function permissionsModule() {
  return {
    async status({ permission }) {
      const name = BROWSER_PERMISSIONS[permission];
      return name ? inkStatus(await browserState(name)) : "blocked";
    },
    async request({ permission }) {
      const name = BROWSER_PERMISSIONS[permission];
      if (!name) return "blocked";
      if (await browserState(name) !== "granted") {
        try {
          if (name === "geolocation") await position(permission === "location-precise", Infinity, 60_000);
          else {
            const stream = await navigator.mediaDevices.getUserMedia(name === "camera" ? { video: true } : { audio: true });
            for (const track of stream.getTracks()) track.stop();
            if (name === "microphone") return "granted";
          }
        } catch {
          // The browser's permission state below reports the outcome.
        }
      }
      return inkStatus(await browserState(name));
    },
  };
}

export function locationModule() {
  const watches = new Map();
  let nextWatch = 1;

  function finish(watch, result) {
    const pending = watch.pending;
    if (!pending) return;
    watch.pending = null;
    clearTimeout(pending.heartbeat);
    pending.resolve(result);
  }
  function deliver(watch) {
    if (!watch.pending) return;
    if (watch.error) {
      const { reject } = watch.pending;
      watch.pending = null;
      reject(watch.error);
    } else if (watch.version > watch.pending.seen) {
      finish(watch, JSON.stringify({ version: watch.version, fix: watch.fix }));
    }
  }

  return {
    async current({ accuracy, maxAgeMs }) {
      return JSON.stringify(fix(await position(accuracy === "precise", maxAgeMs, 60_000)));
    },
    async "watch-start"({ accuracy }) {
      if (!navigator.geolocation) throw new NativeError("unavailable", "This browser has no location service");
      if (watches.size >= 16) throw new NativeError("unavailable", "Too many location watches");
      const id = nextWatch++;
      const watch = { version: 0, fix: null, error: null, pending: null };
      watch.browser = navigator.geolocation.watchPosition(
        update => { watch.version++; watch.fix = fix(update); deliver(watch); },
        error => { watch.error = locationError(error); deliver(watch); },
        { enableHighAccuracy: accuracy === "precise" },
      );
      watches.set(id, watch);
      return String(id);
    },
    "watch-next"({ watch: id, version }) {
      const watch = watches.get(id);
      if (!watch) return Promise.reject(new NativeError("unavailable", "Location watch has stopped"));
      if (watch.pending) return Promise.reject(new NativeError("unexpected", "Location watch already has a pending read"));
      return new Promise((resolve, reject) => {
        // Like Android, an idle watch answers null so the app can poll again.
        watch.pending = { seen: version, resolve, reject, heartbeat: setTimeout(() => finish(watch, "null"), 20_000) };
        deliver(watch);
      });
    },
    async "watch-stop"({ watch: id }) {
      const watch = watches.get(id);
      if (watch) {
        watches.delete(id);
        navigator.geolocation.clearWatch(watch.browser);
        watch.error = new NativeError("unavailable", "Location watch stopped");
        deliver(watch);
      }
      return "stopped";
    },
  };
}
