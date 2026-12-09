import type { ReactNode } from "ink/internal/react";
import { setColourScheme } from "ink";
import { onNativeMessage } from "ink/native";

export const overlayComponents = new Map<string, (props: object) => ReactNode>();
type Content = { id: string; props: object; revision: number };
let content: Content | null = null;
const listeners = new Set<() => void>();
onNativeMessage("overlay-content", message => {
  if (typeof message.id !== "string" || typeof message.props !== "object" || message.props === null || Array.isArray(message.props)
    || typeof message.revision !== "number") {
    throw new TypeError("Invalid overlay content");
  }
  content = { id: message.id, props: message.props, revision: message.revision };
  for (const listener of listeners) listener();
});
// Overlays follow the system's dark theme setting until the overlay chooses its own scheme.
onNativeMessage("overlay-appearance", message => {
  if (message.colourScheme === "dark" || message.colourScheme === "light") setColourScheme(message.colourScheme);
});

export const overlayContent = {
  getSnapshot: () => content,
  subscribe(listener: () => void) {
    listeners.add(listener);
    return () => { listeners.delete(listener); };
  },
};
