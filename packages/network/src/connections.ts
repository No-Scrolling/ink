import type { Snapshot, SnapshotSource } from "ink";
import { callNative, callNativeBytes, onNativeMessage } from "ink/native";

declare const __inkPost: (message: string) => void;

/** A received frame: text frames are strings and binary frames are bytes. */
export type Frame = string | Uint8Array;
/** Data that can be sent as one frame. Strings are sent as text frames. */
export type FrameData = string | ArrayBuffer | ArrayBufferView;

export interface ConnectionTarget {
  url: string | { href: string };
  headers?: Readonly<Record<string, string>>;
  protocols?: readonly string[];
  /** Interval between WebSocket pings in milliseconds. Defaults to 60,000. */
  pingIntervalMs?: number;
}

export type ConnectionStatus = "stopped" | "connecting" | "open" | "retrying" | "offline" | "suspended";

export interface ConnectionError {
  kind: "network" | "handshake" | "closed" | "connect" | "handler" | "queue" | "foreground";
  message: string;
  /** The HTTP status for `handshake` errors, or the close code for `closed` errors. */
  code?: number;
  at: number;
}

export interface ConnectionInfo {
  status: ConnectionStatus;
  /** Consecutive failed attempts since the connection last stayed open for 30 seconds. */
  attempt: number;
  changedAt: number;
  openedAt: number | null;
  closedAt: number | null;
  lastMessageAt: number | null;
  retryAt: number | null;
  /** Whether Ink's foreground service is keeping this connection running. */
  foreground: boolean;
  error: ConnectionError | null;
}

export interface ConnectionContext<Outgoing> {
  /** The active view supplied by the UI, or null when detached. */
  view: string | null;
  /** Send a transient event to the UI. Events are not stored or replayed. */
  publish(value: string): void;
  id: string;
  send(message: Outgoing): Promise<void>;
  /** Aborted when the connection is stopped or a handler exceeds its time limit. */
  signal: AbortSignal;
}

export interface CloseContext {
  id: string;
  code: number;
  reason: string;
  error: ConnectionError | null;
}

interface Handlers<Outgoing, Incoming> {
  id: string;
  encode?: (message: Outgoing) => FrameData | Promise<FrameData>;
  decode?: (frame: Frame) => Incoming | Promise<Incoming>;
  onOpen?: (context: ConnectionContext<Outgoing> & { protocol: string }) => void | Promise<void>;
  onMessage: (context: ConnectionContext<Outgoing> & { data: Incoming }) => void | Promise<void>;
  onClose?: (context: CloseContext) => void | Promise<void>;
  /** Keeps the connection in a foreground service with this ongoing notification. */
  foreground?: { title: string; text?: string };
}

export type ConnectionDefinition<Outgoing, Incoming> = Handlers<Outgoing, Incoming> & (
  | { url: string | { href: string }; connect?: never }
  | {
    url?: never;
    /** Returns where to connect, or `null` to suspend until `reconnect()`. Runs before every attempt. */
    connect: (context: { attempt: number; signal: AbortSignal }) => ConnectionTarget | null | Promise<ConnectionTarget | null>;
  }
);

export interface Connection<Outgoing> extends SnapshotSource<ConnectionInfo> {
  readonly id: string;
  start(): Promise<void>;
  stop(): Promise<void>;
  reconnect(): Promise<void>;
  send(message: Outgoing): Promise<void>;
  get(): Promise<ConnectionInfo>;
  setView(view: string | null): Promise<void>;
  listen(listener: (value: string) => void): () => void;
}

const HANDLER_LIMIT_MS = 60_000;
type Registered = {
  connect(attempt: number, signal: AbortSignal): Promise<ConnectionTarget | null>;
  handle(event: Record<string, unknown>, bytes: Uint8Array, signal: AbortSignal): Promise<void>;
  controller: AbortController;
  publish(info: ConnectionInfo): void;
  notify(value: string): void;
};
const registered = new Map<string, Registered>();
const decoder = new TextDecoder();
const encoder = new TextEncoder();

function post(message: Record<string, unknown>) {
  __inkPost(JSON.stringify(message));
}

function frameBytes(frame: FrameData): { text: boolean; bytes: Uint8Array } {
  if (typeof frame === "string") return { text: true, bytes: encoder.encode(frame) };
  if (frame instanceof ArrayBuffer) return { text: false, bytes: new Uint8Array(frame) };
  if (ArrayBuffer.isView(frame)) return { text: false, bytes: new Uint8Array(frame.buffer, frame.byteOffset, frame.byteLength) };
  throw new TypeError("Connection frames must be strings, ArrayBuffers or typed arrays");
}

function decodeInfo(source: string | Record<string, unknown>): ConnectionInfo {
  const value: unknown = typeof source === "string" ? JSON.parse(source) : source;
  if (typeof value !== "object" || value === null || !("status" in value)
    || !["stopped", "connecting", "open", "retrying", "offline", "suspended"].includes(String(value.status))
    || !("attempt" in value) || typeof value.attempt !== "number"
    || !("changedAt" in value) || typeof value.changedAt !== "number") throw new TypeError("Invalid connection state");
  // SAFETY: native code produces every field; the status and counters checked above identify its state shape.
  return Object.freeze(value as ConnectionInfo);
}

async function withinLimit(work: (signal: AbortSignal) => unknown, parent: AbortSignal): Promise<void> {
  const controller = new AbortController();
  const abort = () => controller.abort(parent.reason);
  parent.addEventListener("abort", abort, { once: true });
  let timer: ReturnType<typeof setTimeout> | undefined;
  try {
    await Promise.race([
      Promise.resolve().then(() => work(controller.signal)),
      new Promise((_, reject) => {
        timer = setTimeout(() => {
          controller.abort(new Error("Handler timed out"));
          reject(new Error(`Connection handler did not finish within ${HANDLER_LIMIT_MS / 1000} seconds`));
        }, HANDLER_LIMIT_MS);
      }),
    ]);
  } finally {
    clearTimeout(timer);
    parent.removeEventListener("abort", abort);
  }
}

onNativeMessage("connection-connect", message => {
  const { id, generation, attempt } = message;
  if (typeof id !== "string" || typeof generation !== "number" || typeof attempt !== "number") throw new Error("Invalid connection request");
  const connection = registered.get(id);
  if (!connection) {
    post({ type: "connection-target", id, generation, error: { kind: "unknown-connection", message: `Connection ${id} is not defined in the [background] entry` } });
    return;
  }
  void connection.connect(attempt, connection.controller.signal).then(
    target => post({ type: "connection-target", id, generation, target }),
    error => {
      console.error(`Connection ${id} could not connect`, error);
      post({ type: "connection-target", id, generation, error: { message: error instanceof Error ? error.message : String(error) } });
    },
  );
});

onNativeMessage("connection-events", message => {
  const { id, batch, events } = message;
  if (typeof id !== "string" || typeof batch !== "number" || !Array.isArray(events)) throw new Error("Invalid connection events");
  const bytes = message.bytes instanceof Uint8Array ? message.bytes : new Uint8Array(0);
  const connection = registered.get(id);
  void (async () => {
    if (connection) {
      const signal = connection.controller.signal;
      // SAFETY: native code sends events as JSON objects; handle() checks each field it reads.
      for (const event of events as Record<string, unknown>[]) {
        if (signal.aborted) break;
        try {
          await connection.handle(event, bytes, signal);
        } catch (error) {
          console.error(`Connection ${id} handler failed`, error);
          post({ type: "connection-error", id, message: error instanceof Error ? error.message : String(error) });
        }
      }
    }
    post({ type: "connection-ack", id, batch });
  })();
});

onNativeMessage("connection-stopped", message => {
  const connection = typeof message.id === "string" ? registered.get(message.id) : undefined;
  if (!connection) return;
  connection.controller.abort(new DOMException("Connection stopped", "AbortError"));
  connection.controller = new AbortController();
});

onNativeMessage("connection-notice", message => {
  if (typeof message.id === "string" && typeof message.value === "string") registered.get(message.id)?.notify(message.value);
});

onNativeMessage("connection-state", message => {
  if (typeof message.id !== "string" || typeof message.state !== "object" || message.state === null) throw new Error("Invalid connection state event");
  // SAFETY: the object check above holds, and decodeInfo validates the state.
  registered.get(message.id)?.publish(decodeInfo(message.state as Record<string, unknown>));
});

/**
 * Defines a persistent WebSocket connection. Import the definition from the `[background]` entry so
 * Ink can run its handlers while no screen is open.
 */
export function defineConnection<Outgoing = FrameData, Incoming = Frame>(
  definition: ConnectionDefinition<Outgoing, Incoming>,
): Connection<Outgoing> {
  const { id } = definition;
  if (!/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/.test(id)) throw new TypeError("Invalid connection ID");
  if (registered.has(id)) throw new Error(`Duplicate connection: ${id}`);
  if (typeof definition.onMessage !== "function") throw new TypeError("Connections require onMessage");
  if ((definition.url === undefined) === (definition.connect === undefined)) throw new TypeError("Connections require either url or connect");
  const foreground = definition.foreground && { title: definition.foreground.title, text: definition.foreground.text ?? "" };

  async function send(message: Outgoing): Promise<void> {
    // SAFETY: without encode, Outgoing defaults to FrameData, and frameBytes rejects anything else.
    const frame = definition.encode ? await definition.encode(message) : message as FrameData;
    const { text, bytes } = frameBytes(frame);
    await callNativeBytes("connections", "send", { id, text }, { bytes });
  }

  function target(value: ConnectionTarget | null): ConnectionTarget | null {
    if (value === null) return null;
    if (typeof value !== "object") throw new TypeError("connect() must return a target or null");
    const url = typeof value.url === "string" ? value.url : value.url?.href;
    if (typeof url !== "string") throw new TypeError("Connection targets need a URL");
    const headers = value.headers ?? {};
    for (const [name, header] of Object.entries(headers)) {
      if (typeof header !== "string") throw new TypeError(`Connection header ${name} must be a string`);
    }
    const protocols = value.protocols ?? [];
    if (protocols.some(protocol => typeof protocol !== "string" || !/^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(protocol))) {
      throw new TypeError("Invalid connection protocol");
    }
    const { pingIntervalMs } = value;
    if (pingIntervalMs !== undefined && (!Number.isSafeInteger(pingIntervalMs) || pingIntervalMs < 1000 || pingIntervalMs > 2147483647)) {
      throw new RangeError("pingIntervalMs must be an integer between 1000 and 2147483647");
    }
    return { url, headers, protocols, pingIntervalMs };
  }

  let snapshot: Snapshot<ConnectionInfo> = { status: "loading" };
  const listeners = new Set<() => void>();
  let watching = false;
  function publish(next: Snapshot<ConnectionInfo>) {
    snapshot = next;
    for (const listener of listeners) listener();
  }

  const observers = new Set<(value: string) => void>();
  registered.set(id, {
    notify(value) { for (const listener of observers) listener(value); },
    controller: new AbortController(),
    publish: info => { if (watching) publish({ status: "ready", data: info }); },
    async connect(attempt, signal) {
      if (definition.url !== undefined) return target({ url: definition.url });
      return target(await definition.connect!({ attempt, signal }));
    },
    async handle(event, bytes, signal) {
      const view = typeof event.view === "string" ? event.view : null;
      const publish = (value: string) => {
        if (!signal.aborted) post({ type: "connection-notice", id, value });
      };
      if (event.type === "open") {
        const protocol = String(event.protocol ?? "");
        if (definition.onOpen) await withinLimit(signal => definition.onOpen!({ id, protocol, send, signal, view, publish }), signal);
      } else if (event.type === "message") {
        const offset = Number(event.offset), length = Number(event.length);
        if (!Number.isSafeInteger(offset) || !Number.isSafeInteger(length) || offset < 0 || length < 0 || offset + length > bytes.length) {
          throw new TypeError("Invalid connection frame range");
        }
        const raw = bytes.subarray(offset, offset + length);
        const frame: Frame = event.text === true ? decoder.decode(raw) : raw.slice();
        await withinLimit(async signal => {
          // SAFETY: without decode, Incoming defaults to Frame.
          const data = definition.decode ? await definition.decode(frame) : frame as Incoming;
          // A decoder that outlived its time limit or a stop must not deliver out of order.
          if (signal.aborted) return;
          await definition.onMessage({ id, data, send, signal, view, publish });
        }, signal);
      } else if (event.type === "close") {
        // SAFETY: native code builds close errors with the ConnectionError fields.
        const error = event.error && typeof event.error === "object" ? event.error as ConnectionError : null;
        if (definition.onClose) {
          await withinLimit(() => definition.onClose!({ id, code: Number(event.code), reason: String(event.reason ?? ""), error }), signal);
        }
      }
    },
  });

  return {
    id,
    async setView(view) { await callNative("connections", "view", { id, view }); },
    listen(listener) {
      observers.add(listener);
      return () => { observers.delete(listener); };
    },
    async start() { await callNative("connections", "start", { id, foreground }); },
    async stop() { await callNative("connections", "stop", { id }); },
    async reconnect() { await callNative("connections", "reconnect", { id }); },
    send,
    async get() { return decodeInfo(await callNative("connections", "state", { id })); },
    getSnapshot: () => snapshot,
    subscribe(listener) {
      listeners.add(listener);
      if (!watching) {
        watching = true;
        void callNative("connections", "watch", { id }).then(
          state => { if (watching) publish({ status: "ready", data: decodeInfo(state) }); },
          error => { if (watching) publish({ status: "error", error: error instanceof Error ? error : new Error(String(error)) }); },
        );
      }
      return () => {
        listeners.delete(listener);
        if (!listeners.size && watching) {
          watching = false;
          snapshot = { status: "loading" };
          void callNative("connections", "unwatch", { id }).catch(() => {});
        }
      };
    },
  };
}
