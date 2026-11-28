import { callNative } from "ink/native";

/** Keeps remote images on the device so image props can show them without a connection. */
export const offlineImages = {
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
