import { createElement, type ComponentType } from "ink/internal/react";
import type { Snapshot, SnapshotSource } from "ink";
import { callNative, onNativeMessage } from "ink/native";
import { overlayComponents } from "./internal";

export type OverlayPosition = "top" | "center" | "bottom";
/** Window options. Sizes use Ink layout units. */
export type OverlayOptions =
  /** Cover the whole display, including the status bar area. */
  | { fullScreen: true; touchable?: boolean; height?: never; width?: never; position?: never; offset?: never }
  /** A window of `height`, horizontally centred. Width defaults to the display width. */
  | { height: number; width?: number; position?: OverlayPosition; offset?: number; touchable?: boolean; fullScreen?: never };
export type OverlayState = Readonly<{ visible: boolean; id: string | null }>;

export type Overlay<Props extends object> = {
  /** Show the overlay once its first frame is ready, replacing any visible overlay. */
  show(props: Props, options: OverlayOptions): Promise<void>;
  /**
   * Replace the visible overlay's props, its window options, or both.
   * Pass `{ touchable }` alone to change only whether touches pass through.
   */
  update(props?: Props, options?: OverlayOptions | { touchable: boolean }): Promise<void>;
  hide(): Promise<void>;
};

let snapshot: Snapshot<OverlayState> = { status: "loading" };
const listeners = new Set<() => void>();
function publish(data: OverlayState) {
  snapshot = { status: "ready", data: Object.freeze(data) };
  for (const listener of listeners) listener();
}
function decode(value: unknown): OverlayState {
  if (!value || typeof value !== "object" || !("visible" in value) || typeof value.visible !== "boolean"
    || !("id" in value) || (value.id !== null && typeof value.id !== "string")) {
    throw new Error("Invalid overlay state");
  }
  return { visible: value.visible, id: value.id };
}
onNativeMessage("overlays-changed", message => { publish(decode(message.data)); });
async function read(operation: string): Promise<OverlayState> {
  try {
    const data = decode(JSON.parse(await callNative("overlays", operation, {})));
    publish(data);
    return data;
  } catch (error) {
    snapshot = { status: "error", error: error instanceof Error ? error : new Error(String(error)) };
    for (const listener of listeners) listener();
    throw error;
  }
}

export function defineOverlay<Props extends object>(definition: { id: string; component: ComponentType<Props> }): Overlay<Props> {
  const { id } = definition;
  if (!/^[a-zA-Z0-9][a-zA-Z0-9._-]{0,127}$/.test(id)) throw new TypeError("Invalid overlay ID");
  if (overlayComponents.has(id)) throw new Error(`Duplicate overlay: ${id}`);
  overlayComponents.set(id, props => createElement(definition.component, props as Props));
  // Showing waits for the first frame, so allow for a runtime that is starting.
  const send = async (operation: string, props?: Props, options?: object) => {
    await callNative("overlays", operation, { id, props, options }, { timeoutMs: 10_000 });
  };
  return {
    show: (props, options) => send("show", props, options),
    update: (props, options) => send("update", props, options),
    hide: () => send("hide"),
  };
}

export const overlays: SnapshotSource<OverlayState> & {
  /** Whether overlays can be shown: the accessibility service is on, or display over other apps is allowed. */
  isAllowed(): Promise<boolean>;
  /** Open the Android settings that allow overlays. Completes when the app returns. */
  requestPermission(): Promise<void>;
  getState(): Promise<OverlayState>;
} = {
  isAllowed: async () => (await callNative("overlays", "permission", {})) === "true",
  async requestPermission(): Promise<void> {
    await callNative("overlays", "request-permission", {}, { timeoutMs: 900_000 });
  },
  getState: () => read("state"),
  getSnapshot: () => snapshot,
  subscribe(listener) {
    listeners.add(listener);
    if (listeners.size === 1) void read("watch").catch(() => {});
    return () => {
      listeners.delete(listener);
      if (listeners.size === 0) void callNative("overlays", "unwatch", {}).catch(() => {});
    };
  },
};
