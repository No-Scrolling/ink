declare const process: { env: { NODE_ENV: string } };
declare const __inkPost: (message: string) => void;
import type { ReactNode } from "react";
import { createRoot, updateRoot, type Fiber } from "./fiber/core";
import { HostNode, dispatchEvent } from "./host";
import { onNativeMessage } from "./native";

export { dispatchEvent };

let developmentRoot: Fiber | undefined;
export function render(element: ReactNode) {
  const root = process.env.NODE_ENV === "development" && developmentRoot || createRoot(new HostNode("#root"));
  if (process.env.NODE_ENV === "development") developmentRoot = root;
  onNativeMessage("event", message => {
    if (typeof message.id !== "number" || !Number.isSafeInteger(message.id)
      || typeof message.name !== "string" || !Array.isArray(message.args)) {
      throw new Error("Invalid native event");
    }
    dispatchEvent(message.id, message.name, message.args);
  });
  const update = () => {
    try {
      updateRoot(root, element);
    } catch (error) {
      const message = error instanceof Error ? `${error.name}: ${error.message}\n${error.stack ?? ""}` : String(error);
      __inkPost(JSON.stringify({ type: "error", message }));
    }
  };
  // Fast refresh replaces mounted component types at the end of the bundle.
  // Apply the new root afterwards so matching components keep their state.
  if (process.env.NODE_ENV === "development") queueMicrotask(update);
  else update();
  return () => updateRoot(root, null);
}
