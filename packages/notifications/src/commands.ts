import { callNative, NativeError } from "ink/native";
import type { Destination } from "ink";

export interface NotificationContent {
  id: string;
  title: string;
  body: string;
  href?: Destination;
  data?: string;
}
/** `alert` opens `href` over the lock screen on time, and stays until `cancel`. */
export type ScheduledNotification = NotificationContent & { at: number }
  & ({ exact?: boolean; alert?: false } | { alert: true; href: Destination });
// Each method makes its own call, from which a release sees whether it needs alarms.
async function settle(result: Promise<string>): Promise<void> {
  const value: unknown = JSON.parse(await result);
  if (typeof value !== "object" || value === null || !("status" in value)) throw new NativeError("protocol", "Invalid notification result");
  if (value.status === "idle") return;
  if (value.status !== "error" || !("error" in value)) throw new NativeError("protocol", "Invalid notification result");
  throw notificationError(value.error);
}
export function notificationError(value: unknown): NativeError {
  if (typeof value !== "object" || value === null
    || !("kind" in value) || typeof value.kind !== "string"
    || !("message" in value) || typeof value.message !== "string") {
    throw new NativeError("protocol", "Invalid notification error");
  }
  return new NativeError(value.kind, value.message, "retryable" in value && value.retryable === true);
}
export const notifications = {
  show(notification: NotificationContent) { return settle(callNative("notifications", "show", notification)); },
  schedule({ at, ...notification }: ScheduledNotification) {
    if (!Number.isSafeInteger(at) || at < 0) return Promise.reject(new RangeError("Notification time must be a non-negative timestamp in milliseconds"));
    return settle(callNative("notifications", "schedule", { ...notification, triggerAtMs: at }));
  },
  cancel(id: string) { return settle(callNative("notifications", "cancel", { id })); },
};

