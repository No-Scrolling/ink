// Ink's video player on <video> elements. It follows Android's InkVideoAdapter: the engine reports
// where the video sits, the host places the element there, and state and the playback clock go
// back to the app. Touches reach the app unless the player has its own controls.

import { NativeError } from "./error.js";
import { mediaUrl } from "./network.js";

// Android's play triangle: 18% of the shorter side, centred.
const PLAY_ICON = '<svg viewBox="0 0 100 100" aria-hidden="true"><path fill="#fff" d="M43.7 41 58.1 50 43.7 59z"/></svg>';

export function videoModule({ emit, playbackClock, resolve }) {
  const sessions = new Map();

  function session(controller) {
    const found = sessions.get(controller);
    if (!found) throw new NativeError("unexpected", "Video player is not active");
    return found;
  }

  function create(controller, controls) {
    const container = document.createElement("div");
    container.className = "ink-video";
    container.hidden = true;
    container.style.pointerEvents = controls ? "auto" : "none";
    const video = document.createElement("video");
    video.playsInline = true;
    video.preload = "auto";
    const icon = document.createElement("div");
    icon.className = "ink-video-play";
    icon.innerHTML = PLAY_ICON;
    icon.hidden = true;
    container.append(video, icon);
    document.body.append(container);
    const state = { container, video, icon, controls, ready: false, rendered: false, mounted: false, autoPlay: controls, resumed: null };

    const publish = () => {
      const duration = Number.isFinite(video.duration) ? video.duration : 0;
      const playing = state.ready && !video.paused && !video.ended;
      icon.hidden = !(state.ready && state.rendered && !playing);
      if (state.ready) playbackClock(controller, video.currentTime * 1000, duration * 1000, playing && video.readyState >= 3, 1);
      emit(controller, { ready: state.ready, rendered: state.rendered, playing, position: state.ready ? video.currentTime : 0, duration: state.ready ? duration : 0 });
    };
    state.publish = publish;
    video.addEventListener("loadedmetadata", () => {
      state.ready = true;
      start(state);
      publish();
    });
    // Like Android's player, an inline video draws nothing until it plays or seeks, so the app's
    // thumbnail stays until then. A player with controls shows its first frame, so it can still
    // be started when the browser blocks autoplay.
    const reveal = () => {
      if (state.rendered || video.readyState < 2) return;
      state.rendered = true;
      container.style.opacity = "1";
      publish();
    };
    video.addEventListener("playing", reveal);
    video.addEventListener("seeked", reveal);
    if (controls) video.addEventListener("loadeddata", reveal);
    // Where and when playback last continued, for pause() to correct Safari's position.
    const anchor = () => { state.resumed = video.paused || video.readyState < 3 ? null : [performance.now(), video.currentTime]; };
    video.addEventListener("playing", anchor);
    video.addEventListener("seeked", anchor);
    for (const name of ["seeking", "waiting", "ended", "pause"]) video.addEventListener(name, () => { state.resumed = null; });
    for (const name of ["play", "pause", "ended", "seeked", "waiting", "playing", "durationchange"]) video.addEventListener(name, publish);
    video.addEventListener("error", () => emit(controller, { error: video.error?.message || "This video could not be played" }));
    if (controls) container.addEventListener("click", () => { if (state.ready) video.paused ? play(state) : pause(state); });
    sessions.set(controller, state);
    return state;
  }

  function start(state) {
    if (state.autoPlay && state.ready && state.mounted) {
      state.autoPlay = false;
      play(state);
    }
  }
  function play(state) {
    if (!state.ready || !state.mounted) return;
    if (state.video.ended) state.video.currentTime = 0;
    // Browsers refuse playback without a user gesture; the state stays paused.
    state.video.play().catch(() => state.publish());
  }
  // Safari reports a paused video's time from its last timeupdate, up to a quarter second
  // behind where playback reached, so the progress bar jumped back. Seek to where it reached.
  function pause(state) {
    const { video, resumed } = state;
    const reached = resumed && resumed[1] + (performance.now() - resumed[0]) / 1000 * video.playbackRate;
    video.pause();
    state.resumed = null;
    if (!resumed || video.seeking) return;
    const behind = reached - video.currentTime;
    if (behind > 0.02 && behind < 0.5) video.currentTime = reached;
  }

  function close(controller) {
    const state = sessions.get(controller);
    if (!state) return;
    sessions.delete(controller);
    state.video.pause();
    state.video.removeAttribute("src");
    state.video.load();
    state.container.remove();
    playbackClock(controller, null);
  }

  return {
    async activate({ src, controls = false }, { controller, signal }) {
      close(controller);
      // The app only deactivates players that activated, so create one once its source resolves
      // and the call has not been abandoned.
      const url = /^(https?|asset):/i.test(src) ? mediaUrl(src) : await resolve(src);
      if (signal.aborted) return "";
      create(controller, controls).video.src = url;
      return "";
    },
    async deactivate(_payload, { controller }) {
      close(controller);
      return "";
    },
    async play(_payload, { controller }) {
      play(session(controller));
      return "";
    },
    async pause(_payload, { controller }) {
      const state = session(controller);
      state.autoPlay = false;
      pause(state);
      return "";
    },
    // Scrubbing may land near the position; the final seek is exact.
    async seek({ position, exact = true }, { controller }) {
      const { video, ready } = session(controller);
      if (!ready) return "";
      const time = Math.min(Math.max(0, position), video.duration || 0);
      if (!exact && "fastSeek" in video) video.fastSeek(time);
      else video.currentTime = time;
      return "";
    },
    /** Called by the host after each frame with the engine's portal, or null when no video shows. */
    mount(portal, place) {
      for (const [controller, state] of sessions) {
        const shown = portal?.controller === controller;
        if (!shown) {
          if (state.mounted) pause(state);
          state.mounted = false;
          state.container.hidden = true;
          continue;
        }
        state.mounted = true;
        state.container.hidden = false;
        place(state.container, portal);
        start(state);
      }
    },
  };
}
