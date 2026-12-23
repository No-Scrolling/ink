declare const __inkPost: (message: object) => void;
declare const __inkPostBytes: (message: object, bytes: Uint8Array) => void;

type Listener = (message: Record<string, unknown>) => void;
const listeners = new Map<string, Listener>();
type Reply = Record<string, unknown>;
const pending = new Map<number, (reply: Reply) => void>();
declare const __inkNextId: () => number;

export class NativeError extends Error {
  constructor(readonly kind: string, message: string, readonly retryable = false) {
    super(message);
    this.name = "NativeError";
  }
}

export function onNativeMessage(type: string, listener: Listener) {
  listeners.set(type, listener);
  return () => {
    if (listeners.get(type) === listener) listeners.delete(type);
  };
}

// Assigned, not defined with `Object.defineProperty`, which a compiled app would have to carry for this.
const host = globalThis as unknown as Record<string, unknown>;
host.__inkReceive = (message: unknown, bytes?: Uint8Array) => {
  if (typeof message !== "object" || message === null || !("type" in message)
    || typeof message.type !== "string") throw new Error("Invalid native message");
  if (bytes !== undefined) (message as Reply).bytes = bytes;
  listeners.get(message.type)?.(message);
};
host.__inkResolveNativeResult = (id: number, value?: string, kind?: string, message?: string, retryable?: boolean) => {
  listeners.get("result")?.(typeof value === "string"
    ? { id, type: "result", value }
    : { id, kind, message, retryable, type: "result" });
};

onNativeMessage("result", message => {
  if (typeof message.id !== "number") throw new Error("Invalid native result ID");
  const settle = pending.get(message.id);
  if (!settle) return;
  pending.delete(message.id);
  settle(message);
});

const MAX_PENDING = 256;

/**
 * A call whose reply matters only if it fails. It carries no promise, timer signal or error class,
 * so a program which only opens links leaves `callNative` out.
 */
export function postNative(module: string, operation: string, payload: unknown, timeoutMs: number, failed: (message: unknown) => void) {
  if (pending.size >= MAX_PENDING) return failed("Too many pending native requests");
  const id = __inkNextId();
  pending.set(id, reply => { if (typeof reply.value !== "string") failed(reply.message); });
  try {
    __inkPost({ type: "call", id, module, operation, payload, timeoutMs, binary: false });
  } catch (error) {
    pending.delete(id);
    failed(error);
  }
}

type RequestOptions = { signal?: AbortSignal; timeoutMs?: number; controller?: number };
export type BinaryResult = { value: string; bytes: Uint8Array };

export function callNative(module: string, operation: string, payload: unknown, options: RequestOptions = {}): Promise<string> {
  return request(module, operation, payload, options, __inkPost, value => value);
}

/** @internal Binary data travels beside the call, never inside it. */
export function callNativeBytes(module: string, operation: string, payload: unknown,
  options: RequestOptions & { bytes?: Uint8Array } = {}): Promise<BinaryResult> {
  const { bytes } = options;
  return request(module, operation, payload, options,
    bytes === undefined ? __inkPost : message => __inkPostBytes(message, bytes),
    (value, reply) => ({ value, bytes: reply instanceof Uint8Array ? reply : new Uint8Array(0) }), bytes !== undefined);
}

function request<T>(module: string, operation: string, payload: unknown, options: RequestOptions,
  post: (message: object) => void, result: (value: string, bytes?: unknown) => T, binary = false): Promise<T> {
  const { signal, timeoutMs = 30_000 } = options;
  if (options.controller !== undefined && (!Number.isSafeInteger(options.controller) || options.controller <= 0)) {
    return Promise.reject(new RangeError("Native controller ID must be a positive safe integer"));
  }
  if (signal?.aborted) return Promise.reject(signal.reason);
  if (!Number.isSafeInteger(timeoutMs) || timeoutMs <= 0 || timeoutMs > 2_147_483_647) {
    return Promise.reject(new RangeError("Native request timeout must be a positive 32-bit integer"));
  }
  if (pending.size >= MAX_PENDING) return Promise.reject(new NativeError("busy", "Too many pending native requests", true));
  const id = __inkNextId();
  return new Promise((resolve, reject) => {
    const abort = () => {
      if (!pending.delete(id)) return;
      signal?.removeEventListener("abort", abort);
      reject(signal?.reason);
      __inkPost({ type: "cancel", id });
    };
    pending.set(id, reply => {
      signal?.removeEventListener("abort", abort);
      if (typeof reply.value === "string") resolve(result(reply.value, reply.bytes));
      else if (typeof reply.kind === "string" && typeof reply.message === "string") {
        reject(new NativeError(reply.kind, reply.message, reply.retryable === true));
      } else reject(new NativeError("protocol", "Invalid native result"));
    });
    signal?.addEventListener("abort", abort, { once: true });
    try {
      post({ type: "call", id, module, operation, payload, timeoutMs, controller: options.controller, binary });
    } catch (error) {
      pending.delete(id);
      signal?.removeEventListener("abort", abort);
      const message = error instanceof Error ? error.message : String(error);
      reject(message.startsWith("busy:") ? new NativeError("busy", message.slice(6), true) : error);
    }
  });
}
