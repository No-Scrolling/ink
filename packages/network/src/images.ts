import { callNative } from "ink/native";

/** Keeps remote images on the device so image props can show them without a connection. */
export const offlineImages = {
  /** Allow up to 1.5 seconds for a small image arriving over another transport. */
  async expect(urls: readonly string[]): Promise<void> {
    await callNative("network", "images-expect", { urls });
  },
  /** Keep the last 24 supplied previews in this group. Omit bytes to resume HTTP immediately. */
  async supply(group: string, url: string, base64 = ""): Promise<void> {
    await callNative("network", "images-supply", { group, url, base64 });
  },
  /** Keeps `urls` under `group`, replacing the group's previous set. Missing images download in the background. */
  async keep(group: string, urls: readonly string[]): Promise<void> {
    await callNative("network", "images-keep", { group, urls });
  },
  /** Stops keeping `group`'s images and deletes those no other group keeps. */
  async release(group: string): Promise<void> {
    await callNative("network", "images-release", { group });
  },
  /** Releases every group and deletes all kept images. */
  async clear(): Promise<void> {
    await callNative("network", "images-clear", {});
  },
};
