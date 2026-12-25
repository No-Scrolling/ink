import { callNative, postNative } from "./native";

// Not async functions: each would be compiled to a state machine only to discard the reply.
const discard = (): void => {};

export function openURL(url: string): Promise<void> {
  return callNative("external", "open-url", { url }, { timeoutMs: 900_000 }).then(discard);
}

/** `openURL` for a pressed link, which has nothing to wait for. */
export function openLink(url: string): void {
  postNative("external", "open-url", { url }, 900_000, error => console.error("Could not open link", error));
}

export function share(options: { text: string }): Promise<void> {
  return callNative("external", "share", options, { timeoutMs: 900_000 }).then(discard);
}
