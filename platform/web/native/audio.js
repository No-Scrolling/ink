// Ink's audio player on one <audio> element. It follows Android's InkAudioPlayback: one shared
// player, a queue with a revision, and state published to every attached controller. Ink's
// native progress bars read the playback clock instead of per-frame state.

import { NativeError } from "./error.js";
import { mediaUrl, viaProxy } from "./network.js";

const SKIP_MS = 15_000;
const RESTART_MS = 3_000;

export function audioModule({ emit, playbackClock, recordings }) {
  const controllers = new Set();
  const sentRevisions = new Map();
  let audio = null, queue = [], index = -1, revision = 0, failure = null;
  let playWhenReady = false, ended = false, shuffle = false, repeat = "off";
  let skipSilence = false, voiceBoost = false, speed = 1, scheduled = false;
  // Where Ink's server found each source's redirects end, and a count that ends stale lookups.
  const redirects = new Map();
  let loads = 0;
  // Internal: the page can set the volume, as a device's volume buttons do: dispatch `ink:volume` with a
  // level from 0 to 1 as its detail.
  let volume = 1, playerVolume = 1;
  const applyVolume = () => { if (audio) audio.volume = volume * playerVolume; };
  addEventListener("ink:volume", event => {
    volume = Math.min(1, Math.max(0, Number(event.detail) || 0));
    applyVolume();
  });

  const item = () => queue[index] ?? null;
  const milliseconds = seconds => Number.isFinite(seconds) ? Math.max(0, Math.round(seconds * 1000)) : 0;
  const duration = () => milliseconds(audio?.duration) || Math.trunc(item()?.duration ?? 0);
  const status = () => {
    if (failure) return "error";
    if (!audio || index < 0) return "idle";
    if (ended) return "ended";
    if (playWhenReady && (audio.readyState < 3 || audio.seeking)) return "loading";
    return audio.paused ? "paused" : "playing";
  };
  const encode = entry => ({
    id: entry.id, src: entry.src, title: entry.title ?? "", artist: entry.artist ?? "", album: entry.album ?? "",
    artwork: entry.artwork ?? "", duration: entry.duration === undefined ? undefined : Math.trunc(entry.duration), usage: entry.usage,
  });

  function snapshot() {
    const current = item();
    return {
      ready: true, status: status(), loading: playWhenReady && !!audio && audio.readyState < 2,
      playWhenReady: playWhenReady && !ended,
      id: current?.id ?? "", src: current?.src ?? "", title: current?.title ?? "", artist: current?.artist ?? "",
      album: current?.album ?? "", artwork: current?.artwork ?? "", usage: current?.usage,
      index, queueRevision: revision, positionMs: milliseconds(audio?.currentTime), durationMs: duration(),
      speed, volume: playerVolume, shuffle, repeat, silenceSavedMs: 0, voiceBoost, skipSilence,
      error: { kind: failure?.kind ?? "unexpected", message: failure?.message ?? "", retryable: failure?.retryable ?? false },
    };
  }

  // Element events arrive in bursts, so they share one update per task, as on Android.
  function publish() {
    if (scheduled || !controllers.size) return;
    scheduled = true;
    setTimeout(publishNow);
  }
  function publishNow() {
    scheduled = false;
    if (!controllers.size) return;
    const state = snapshot();
    const queued = { ...state, queue: queue.map(encode) };
    for (const controller of controllers) {
      playbackClock(controller, state.positionMs, state.durationMs, state.status === "playing", speed);
      const sent = sentRevisions.get(controller) === revision;
      sentRevisions.set(controller, revision);
      emit(controller, sent ? state : queued);
    }
    updateSession(state);
  }

  function element() {
    if (audio) return audio;
    audio = new Audio();
    applyVolume();
    audio.preload = "auto";
    audio.preservesPitch = true;
    for (const name of ["play", "pause", "playing", "waiting", "seeked", "durationchange", "loadedmetadata", "canplay", "ratechange"]) {
      audio.addEventListener(name, publish);
    }
    audio.addEventListener("ended", () => {
      if (repeat === "track") return void restart();
      if (index + 1 < queue.length) return void load(index + 1, 0, true);
      if (repeat === "queue" && queue.length) return void load(0, 0, true);
      ended = true;
      publish();
    });
    audio.addEventListener("error", () => {
      const entry = item();
      if (!audio.getAttribute("src") || !entry) return;
      const fail = () => {
        failure = new NativeError("unavailable", audio.error?.message || "Could not play this audio", true);
        playWhenReady = false;
        publish();
      };
      // Podcast feeds chain tracking redirects, which tracker blockers in browsers refuse or
      // replace. Ink's server follows them instead, as Android's player does, and the browser
      // plays the address they end at. A failing address is looked up again on the next attempt.
      const resolved = redirects.get(entry.src);
      if (resolved) redirects.delete(entry.src);
      if (resolved || !/^https?:/i.test(entry.src)) return void fail();
      const { src } = entry, generation = loads;
      const current = () => generation === loads && item()?.src === src;
      viaProxy(src, { method: "HEAD" }).then(({ url }) => {
        if (!current()) return;
        if (url === src) return void fail();
        redirects.set(src, url);
        load(index, milliseconds(audio.currentTime), playWhenReady);
      }, () => { if (current()) fail(); });
    });
    return audio;
  }

  function start() {
    // Load a failed item again, so an address the browser refused can be looked up again.
    if (failure && index >= 0) return void load(index, milliseconds(audio?.currentTime), true);
    const player = element();
    playWhenReady = true;
    ended = false;
    // Browsers refuse playback without a user gesture; report it as paused rather than failing.
    player.play().catch(error => {
      // A failed source rejects too; the error event handles it.
      if (error?.name !== "NotAllowedError") return;
      playWhenReady = false;
      publish();
    });
  }
  function restart() {
    element().currentTime = 0;
    start();
  }

  function load(next, positionMs = 0, play = playWhenReady, preload = true) {
    const player = element();
    loads++;
    index = next;
    failure = null;
    ended = false;
    const entry = item();
    player.src = mediaUrl(redirects.get(entry.src) ?? recordings.url(entry.src));
    // Loading resets the rate and position, so set them afterwards.
    if (preload) player.load();
    player.playbackRate = speed;
    if (positionMs > 0) player.currentTime = positionMs / 1000;
    if (play) start(); else playWhenReady = false;
    publish();
  }

  function clear() {
    failure = null;
    queue = [];
    index = -1;
    revision++;
    playWhenReady = ended = false;
    if (audio) {
      audio.pause();
      audio.removeAttribute("src");
      audio.load();
    }
  }

  const find = id => {
    const found = queue.findIndex(entry => entry.id === id);
    if (found < 0) throw new NativeError("unexpected", "Audio item is not in the queue");
    return found;
  };
  const current = () => {
    if (!audio || index < 0) throw new NativeError("unavailable", "No current audio item");
    return audio;
  };
  const seek = positionMs => {
    const player = current();
    const limit = duration() || Infinity;
    player.currentTime = Math.min(Math.max(0, positionMs), limit) / 1000;
    ended = false;
  };

  function updateSession(state) {
    if (!("mediaSession" in navigator)) return;
    const entry = item();
    navigator.mediaSession.metadata = entry ? new MediaMetadata({
      title: entry.title, artist: entry.artist ?? "", album: entry.album ?? "",
      artwork: entry.artwork ? [{ src: entry.artwork }] : [],
    }) : null;
    navigator.mediaSession.playbackState = state.status === "playing" ? "playing" : entry ? "paused" : "none";
  }
  if ("mediaSession" in navigator) {
    const action = (name, handler) => navigator.mediaSession.setActionHandler(name, () => { handler(); publish(); });
    action("play", start);
    action("pause", () => { playWhenReady = false; audio?.pause(); });
    action("seekbackward", () => seek(milliseconds(audio?.currentTime) - SKIP_MS));
    action("seekforward", () => seek(milliseconds(audio?.currentTime) + SKIP_MS));
  }

  // Commands publish before they complete, so the app sees their state when the promise resolves.
  const command = (run, sources) => async (payload, context) => {
    if (!controllers.has(context.controller)) throw new NativeError("unexpected", "Audio player is not active");
    try {
      const pending = sources?.(payload ?? {}).map(recordings.resolve).filter(Boolean);
      if (pending?.length) {
        await Promise.all(pending);
        if (context.signal?.aborted || !controllers.has(context.controller)) return "";
      }
      const result = run(payload ?? {});
      publishNow();
      return result ?? "";
    } catch (error) {
      failure = error instanceof NativeError ? error : new NativeError("unexpected", error.message);
      publishNow();
      throw failure;
    }
  };

  return {
    async activate(_recipe, { controller }) {
      controllers.add(controller);
      publishNow();
      return "";
    },
    async deactivate(_payload, { controller }) {
      controllers.delete(controller);
      sentRevisions.delete(controller);
      playbackClock(controller, null);
      if (!controllers.size) {
        clear();
        audio = null;
      }
      return "";
    },
    getState: command(() => JSON.stringify({ ...snapshot(), queue: queue.map(encode) })),
    setQueue: command(({ items, startIndex = 0, startPosition = 0, prepare = true }) => {
      if (!items?.length) throw new NativeError("unexpected", "Audio queues cannot be empty");
      if (!items[startIndex]) throw new NativeError("unexpected", "Start index must reference an audio item");
      queue = items.map(encode);
      revision++;
      load(startIndex, startPosition, false, prepare);
    }, ({ items }) => items?.map(item => item.src) ?? []),
    play: command(({ item: entry }) => {
      if (entry) {
        queue = [encode(entry)];
        revision++;
        load(0, 0, true);
      } else if (index >= 0) start();
    }, ({ item }) => [item?.src]),
    playItem: command(({ id }) => {
      const found = find(id);
      if (found !== index) load(found, 0, true); else start();
    }),
    prepare: command(() => { if (index >= 0 && audio?.readyState === 0) audio.load(); }),
    pause: command(() => { playWhenReady = false; audio?.pause(); }),
    toggle: command(() => {
      if (playWhenReady && !ended) { playWhenReady = false; audio?.pause(); }
      else if (ended) restart();
      else if (index >= 0) start();
    }),
    stop: command(clear),
    seekTo: command(({ value }) => seek(value)),
    seekBy: command(({ value }) => seek(milliseconds(current().currentTime) + value)),
    skipBack: command(() => seek(milliseconds(current().currentTime) - SKIP_MS)),
    skipForward: command(() => seek(milliseconds(current().currentTime) + SKIP_MS)),
    next: command(() => {
      if (index + 1 < queue.length) load(index + 1, 0);
      else if (repeat === "queue" && queue.length) load(0, 0);
    }),
    previous: command(({ restart: rewind }) => {
      if (rewind && milliseconds(audio?.currentTime) > RESTART_MS) seek(0);
      else if (index > 0) load(index - 1, 0);
      else seek(0);
    }),
    updateQueue: command(({ items }) => {
      const playing = item();
      const upcoming = [playing, ...queue.slice(index + 1), ...(repeat === "queue" ? queue.slice(0, index) : [])];
      queue = items.map(encode);
      revision++;
      if (!playing) return void load(0, 0, false);
      const next = upcoming.map(entry => queue.findIndex(({ id }) => id === entry.id)).find(found => found >= 0);
      if (next === undefined) load(0, 0, false);
      else if (queue[next].id === playing.id && queue[next].src === playing.src) index = next;
      // A new source for an ended item waits to be played.
      else load(next, 0, playWhenReady && !(ended && queue[next].id === playing.id));
    }, ({ items }) => items.map(item => item.src)),
    add: command(({ items, at }) => {
      const position = at === undefined ? queue.length : at === "next" ? (queue.length ? index + 1 : 0) : at;
      if (position < 0 || position > queue.length) throw new NativeError("unexpected", "Audio insertion index must be within the queue");
      queue.splice(position, 0, ...items.map(encode));
      if (position <= index) index += items.length;
      revision++;
      if (index < 0) load(0, 0, false);
    }, ({ items }) => items.map(item => item.src)),
    remove: command(({ id }) => {
      const found = find(id);
      queue.splice(found, 1);
      revision++;
      if (!queue.length) clear();
      else if (found < index) index--;
      else if (found === index) {
        if (found < queue.length) load(found, 0);
        else {
          // Like ExoPlayer, removing the playing last item ends on the new last item.
          load(queue.length - 1, 0, false);
          ended = true;
        }
      }
    }),
    move: command(({ id, index: target }) => {
      const found = find(id);
      if (target < 0 || target >= queue.length) throw new NativeError("unexpected", "Audio destination index must be within the queue");
      const playing = item();
      queue.splice(target, 0, ...queue.splice(found, 1));
      index = queue.indexOf(playing);
      revision++;
    }),
    replace: command(({ id, item: entry }) => {
      const found = find(id);
      const changing = found === index && queue[found].src !== entry.src;
      queue[found] = encode(entry);
      revision++;
      if (changing) load(found, 0);
    }, ({ item }) => [item?.src]),
    replaceSource: command(({ id, src, position, offset, prepare = true }) => {
      const player = current();
      if (item().id !== id) throw new NativeError("unexpected", "The current audio item has changed");
      const at = position ?? milliseconds(player.currentTime) + (offset ?? 0);
      queue[index] = { ...queue[index], src };
      revision++;
      load(index, at, prepare && playWhenReady && !ended, prepare);
    }, ({ src }) => [src]),
    setShuffle: command(({ value }) => { shuffle = !!value; }),
    setRepeat: command(({ value }) => {
      if (!["off", "queue", "track"].includes(value)) throw new NativeError("unexpected", "Invalid repeat mode");
      repeat = value;
    }),
    setSpeed: command(({ value }) => {
      if (!(value >= 0.25 && value <= 4)) throw new NativeError("unexpected", "Playback speed must be between 0.25 and 4");
      speed = value;
      if (audio) audio.playbackRate = speed;
    }),
    setVolume: command(({ value }) => { playerVolume = value; applyVolume(); }),
    setSkipSilence: command(({ value }) => { skipSilence = !!value; }),
    setVoiceBoost: command(({ value }) => { voiceBoost = !!value; }),
  };
}
