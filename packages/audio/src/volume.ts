import { useSyncExternalStore } from "ink/internal/react";
import { callNative, NativeError, onNativeMessage } from "ink/native";

let volume: number | null = null;
const listeners = new Set<() => void>();
function publish(value: unknown) {
  if (typeof value !== "number" || !(value >= 0 && value <= 1)) throw new NativeError("protocol", "Invalid device volume");
  volume = value;
  for (const listener of listeners) listener();
}
onNativeMessage("device-volume-changed", message => { publish(message.data); });
const call = async (operation: string, payload = {}) => { publish(JSON.parse(await callNative("device-volume", operation, payload))); };

function subscribe(listener: () => void) {
  listeners.add(listener);
  if (listeners.size === 1) void call("watch").catch(() => {});
  return () => {
    listeners.delete(listener);
    if (listeners.size === 0) void callNative("device-volume", "unwatch", {}).catch(() => {});
  };
}

async function setVolume(value: number): Promise<void> {
  if (!(value >= 0 && value <= 1)) throw new RangeError("Device volume must be between 0 and 1");
  await call("set", { value });
}

/** The phone's media volume from 0 to 1, or `null` until it is known. */
export function useDeviceVolume() {
  return { volume: useSyncExternalStore(subscribe, () => volume), setVolume };
}
