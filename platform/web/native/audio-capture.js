import { NativeError } from "./error.js";
import { recorderController, recordingStore } from "./audio-recording.js";

const SAMPLE_RATE = 48000;
const NO_ERROR = { kind: "unexpected", message: "", retryable: false };

async function openMicrophone(raw) {
  try {
    const audio = { channelCount: 1, sampleRate: SAMPLE_RATE };
    if (raw) Object.assign(audio, { autoGainControl: false, echoCancellation: false, noiseSuppression: false });
    return await navigator.mediaDevices.getUserMedia({ audio });
  } catch (error) {
    if (error.name === "NotAllowedError" || error.name === "SecurityError") {
      throw new NativeError("permission-denied", "Microphone permission is not granted", true);
    }
    throw new NativeError("unavailable", "Microphone is unavailable", true);
  }
}

const errorState = ({ kind, message, retryable }) => ({ kind, message, retryable });
const analysisState = (kind, status, error = NO_ERROR) => kind === "level"
  ? { status, rms: 0, peak: 0, error }
  : { status, frequencyHz: 0, note: "", octave: 0, cents: 0, confidence: 0, error };

export function audioCaptureModule({ namespace, emit, captureState, audioAnalysis }) {
  const controllers = new Map();
  const active = new Set();
  let capture = null;
  const recordings = recordingStore(namespace);
  const recorder = recorderController({ recordings, openMicrophone, analysisActive: () => active.size > 0,
    publish, noError: NO_ERROR });

  function publish(id, state, measurement = false) {
    const controller = controllers.get(id);
    if (!controller) return;
    captureState(id, JSON.stringify(state));
    if (!measurement || controller.observed || controller.status !== state.status) emit(id, state);
    controller.status = state.status;
  }

  function closeInput() {
    const session = capture;
    capture = null;
    if (!session) return;
    session.node?.port.close();
    session.context?.close().catch(() => {});
    for (const track of session.stream?.getTracks() ?? []) track.stop();
  }

  function inputFailed(session) {
    if (capture !== session) return;
    closeInput();
    const error = { kind: "input", message: "Microphone capture failed", retryable: true };
    for (const id of active) publish(id, analysisState(controllers.get(id).kind, "error", error));
    active.clear();
  }

  async function connectInput(session) {
    const stream = await openMicrophone(true);
    if (capture !== session) {
      for (const track of stream.getTracks()) track.stop();
      return;
    }
    session.stream = stream;
    const track = stream.getAudioTracks()[0];
    track.addEventListener("ended", () => inputFailed(session));
    const context = session.context = new AudioContext({ sampleRate: SAMPLE_RATE });
    await context.audioWorklet.addModule(audioAnalysis.worklet);
    if (capture !== session) return;
    const node = session.node = new AudioWorkletNode(context, "ink-audio-input", {
      channelCount: 1, channelCountMode: "explicit",
    });
    node.port.onmessage = ({ data }) => {
      if (capture !== session) return;
      audioAnalysis.measure(data, active, (id, state) => publish(id, state, true));
    };
    node.onprocessorerror = () => inputFailed(session);
    // Keep the worklet running by connecting its silent output to the destination.
    context.createMediaStreamSource(stream).connect(node).connect(context.destination);
    // Chrome allows Web Audio to start while the page has an active capture stream.
    if (context.state === "suspended") void context.resume().catch(() => inputFailed(session));
  }

  function stop(id) {
    active.delete(id);
    if (!active.size) closeInput();
  }

  return {
    recordings,
    files: { open: recordings.open, remove: recorder.remove },
    has: id => controllers.has(id),
    async activate({ kind, config }, { controller: id }) {
      controllers.set(id, { kind, observed: false });
      if (kind === "recorder") {
        try { return await recorder.activate(id); }
        catch (error) {
          controllers.delete(id);
          throw error;
        }
      }
      audioAnalysis.activate(id, kind === "pitch", config?.referenceHz ?? 440);
      publish(id, analysisState(kind, "idle"));
      return "";
    },
    async deactivate(_payload, { controller: id }) {
      const { kind } = controllers.get(id);
      controllers.delete(id);
      captureState(id, "");
      if (kind === "recorder") return recorder.deactivate();
      stop(id);
      audioAnalysis.deactivate(id);
      return "";
    },
    async observeMeasurements({ enabled }, { controller: id }) {
      const controller = controllers.get(id);
      if (!controller) throw new NativeError("protocol", "Audio capture is not active");
      if (typeof enabled !== "boolean") throw new NativeError("protocol", "Invalid measurement subscription");
      controller.observed = enabled;
      return "";
    },
    async start(_payload, { controller: id, signal }) {
      const controller = controllers.get(id);
      if (!controller) throw new NativeError("protocol", "Audio capture is not active");
      if (signal?.aborted) return "";
      if (controller.kind === "recorder") return recorder.start(signal);
      if (recorder.active) {
        const error = new NativeError("unavailable", "Microphone is being used by the recorder", true);
        publish(id, analysisState(controller.kind, "error", errorState(error)));
        throw error;
      }
      active.add(id);
      if (!capture) {
        const session = capture = {};
        session.ready = connectInput(session);
      }
      const session = capture;
      const cancel = () => { if (capture === session) stop(id); };
      signal?.addEventListener("abort", cancel, { once: true });
      try {
        await session.ready;
        if (capture === session && active.has(id) && (controller.status === "idle" || controller.status === "error")) {
          publish(id, analysisState(controller.kind, "listening"));
        }
      } catch (error) {
        if (capture !== session || !active.has(id)) return "";
        const failure = error instanceof NativeError ? error : new NativeError("unavailable", "Microphone is unavailable", true);
        stop(id);
        publish(id, analysisState(controller.kind, "error", errorState(failure)));
        throw failure;
      } finally {
        signal?.removeEventListener("abort", cancel);
      }
      return "";
    },
    async stop(_payload, { controller: id }) {
      const { kind } = controllers.get(id);
      if (kind === "recorder") return recorder.stop();
      stop(id);
      publish(id, analysisState(kind, "idle"));
      return "";
    },
    async cancel(_payload, { controller: id }) {
      if (controllers.get(id)?.kind !== "recorder") throw new NativeError("protocol", "Audio recorder is not active");
      return recorder.cancel();
    },
    async delete(_payload, { controller: id }) {
      if (controllers.get(id)?.kind !== "recorder") throw new NativeError("protocol", "Audio recorder is not active");
      return recorder.delete();
    },
  };
}
