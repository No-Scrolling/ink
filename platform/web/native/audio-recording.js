import { NativeError } from "./error.js";

const RECORDING_SOURCE = "ink-file://";

export function recordingStore(namespace) {
  const urls = new Map();
  const cache = () => caches.open(`ink:${namespace}:recordings`);
  const key = id => new URL(`./__ink_recordings/${encodeURIComponent(id)}`, document.baseURI).href;
  const read = async id => (await cache()).match(key(id));

  function describe(id, response) {
    if (!response) return null;
    const mimeType = response.headers.get("content-type").split(";")[0];
    const extension = mimeType === "audio/mp4" ? "m4a" : mimeType.split("/")[1];
    return { id, src: RECORDING_SOURCE + id, name: `${id}.${extension}`, mimeType,
      size: Number(response.headers.get("content-length")),
      duration: Number(response.headers.get("x-ink-duration")) };
  }

  return {
    async latest() {
      const store = await cache();
      const request = (await store.keys()).at(-1);
      if (!request) return null;
      return describe(new URL(request.url).pathname.split("/").at(-1), await store.match(request));
    },
    async write(id, blob, duration) {
      const response = new Response(blob, { headers: {
        "content-type": blob.type, "content-length": String(blob.size), "x-ink-duration": String(duration),
      } });
      await (await cache()).put(key(id), response);
      return describe(id, response);
    },
    async remove(id) {
      await (await cache()).delete(key(id));
      const src = RECORDING_SOURCE + id;
      if (urls.has(src)) URL.revokeObjectURL(urls.get(src));
      urls.delete(src);
    },
    async open({ id }) { return JSON.stringify(describe(id, await read(id))); },
    resolve(src) {
      if (!src?.startsWith(RECORDING_SOURCE)) return null;
      return read(src.slice(RECORDING_SOURCE.length)).then(async response => {
        if (!response) throw new NativeError("unavailable", "Recording is no longer available");
        if (urls.has(src)) return;
        const blob = await response.blob();
        if (!urls.has(src)) urls.set(src, URL.createObjectURL(blob));
      });
    },
    url(src) { return urls.get(src) ?? src; },
  };
}

export function recorderController({ recordings, openMicrophone, analysisActive, publish, noError }) {
  let controller = null, session = null, lastRecording = null;
  let restored = false;

  const savedStatus = () => lastRecording ? "ready" : "idle";
  const elapsed = () => session?.startedAt === undefined ? 0 : Math.round(performance.now() - session.startedAt);
  const state = (status, error = noError) => ({
    status, durationMs: status === "recording" || status === "stopping" ? elapsed() : 0,
    id: lastRecording?.id ?? "", src: lastRecording?.src ?? "", name: lastRecording?.name ?? "",
    mimeType: lastRecording?.mimeType ?? "audio/mp4", size: lastRecording?.size ?? 0,
    recordingDurationMs: lastRecording?.duration ?? 0, error,
  });
  const update = (status, measurement) => publish(controller, state(status), measurement);

  function failure(cause, kind = "output") {
    const error = cause instanceof NativeError ? cause : new NativeError("unexpected", cause.message, true);
    publish(controller, state("error", { kind: cause instanceof NativeError ? cause.kind : kind,
      message: error.message, retryable: error.retryable }));
    return error;
  }

  function release(current) {
    if (session === current) session = null;
    clearInterval(current.progress);
    for (const track of current.stream?.getTracks() ?? []) track.stop();
  }

  async function begin(current) {
    try {
      const stream = await openMicrophone(false);
      if (session !== current) {
        for (const track of stream.getTracks()) track.stop();
        return "";
      }
      current.stream = stream;
      const mimeType = ["audio/mp4;codecs=mp4a.40.2", "audio/webm;codecs=opus", "audio/ogg;codecs=opus"]
        .find(type => MediaRecorder.isTypeSupported(type));
      const media = current.media = new MediaRecorder(stream, { mimeType, audioBitsPerSecond: 96000 });
      const chunks = [];
      media.ondataavailable = ({ data }) => { if (data.size) chunks.push(data); };
      current.result = new Promise(resolve => {
        media.onerror = ({ error }) => resolve({ error });
        media.onstop = () => resolve({ blob: new Blob(chunks, { type: media.mimeType }) });
      });
      current.result.then(({ error }) => {
        if (session !== current || current.finalising) return;
        release(current);
        failure(error ?? new Error("Microphone capture stopped"), "input");
      });
      media.start();
      current.startedAt = performance.now();
      current.progress = setInterval(() => update("recording", true), 250);
      update("recording");
      return "";
    } catch (error) {
      if (session !== current) return "";
      release(current);
      throw failure(error instanceof NativeError ? error : new NativeError("unavailable", "Microphone is unavailable", true));
    }
  }

  async function finish(current) {
    update("stopping");
    clearInterval(current.progress);
    const duration = elapsed();
    try {
      current.media.stop();
      const { blob, error } = await current.result;
      for (const track of current.stream.getTracks()) track.stop();
      if (error || !blob.size) throw error ?? new Error("Recording could not be finalised");
      lastRecording = await recordings.write(crypto.randomUUID(), blob, duration);
      update("ready");
      return JSON.stringify(state("ready"));
    } catch (error) {
      throw failure(error);
    } finally {
      release(current);
    }
  }

  async function remove({ id }) {
    await recordings.remove(id);
    if (id === lastRecording?.id) {
      lastRecording = null;
      update(session?.finalising ? "stopping" : session?.media ? "recording" : "idle");
    }
    return "";
  }

  return {
    get active() { return session !== null; },
    async activate(id) {
      if (controller !== null) throw new NativeError("protocol", "Only one audio recorder can be active");
      controller = id;
      if (session?.finalising) await session.finalising.catch(() => {});
      try {
        if (!restored) {
          lastRecording = await recordings.latest();
          restored = true;
        }
      } catch (error) {
        controller = null;
        throw error;
      }
      update(savedStatus());
      return "";
    },
    async deactivate() {
      controller = null;
      if (session?.media) {
        session.finalising ??= finish(session);
        await session.finalising;
      } else if (session) release(session);
      return "";
    },
    async start(signal) {
      if (session?.finalising) throw new NativeError("unavailable", "A recording is being saved", true);
      if (session) return session.starting;
      if (analysisActive()) throw failure(new NativeError("unavailable", "Microphone is being used by an analyser", true));
      const current = session = {};
      const abort = () => { if (session === current) release(current); };
      signal?.addEventListener("abort", abort, { once: true });
      current.starting = begin(current);
      try { return await current.starting; }
      finally { signal?.removeEventListener("abort", abort); }
    },
    async stop() {
      if (!session?.media) throw new NativeError("protocol", "No recording is in progress");
      session.finalising ??= finish(session);
      return session.finalising;
    },
    async cancel() {
      if (session?.finalising) await session.finalising;
      else if (session) {
        const { media } = session;
        release(session);
        if (media?.state === "recording") media.stop();
      }
      update(savedStatus());
      return "";
    },
    remove,
    async delete() {
      if (!lastRecording) return "";
      try { return await remove({ id: lastRecording.id }); }
      catch (error) { throw failure(error); }
    },
  };
}
