import { callNative } from "./native";

// Not async functions: each would be compiled to a state machine only to discard the reply.
const discard = (): void => {};

export function openURL(url: string): Promise<void> {
  return callNative("external", "open-url", { url }, { timeoutMs: 900_000 }).then(discard);
}

export function openLink(url: string): void {
  void openURL(url).catch(error => console.error("Could not open link", error));
}

export function share(options: { text: string }): Promise<void> {
  return callNative("external", "share", options, { timeoutMs: 900_000 }).then(discard);
}
