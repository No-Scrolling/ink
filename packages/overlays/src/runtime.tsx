import { createElement, useLayoutEffect, useSyncExternalStore } from "ink/internal/react";
import { callNative } from "ink/native";
import { render } from "ink/renderer";
import { overlayComponents, overlayContent } from "./internal";

function OverlayRoot() {
  const content = useSyncExternalStore(overlayContent.subscribe, overlayContent.getSnapshot);
  const revision = content?.revision;
  // Native reveals a window after the frame that contains this commit.
  useLayoutEffect(() => {
    if (revision !== undefined) void callNative("overlays", "rendered", { revision }).catch(() => {});
  }, [revision]);
  if (!content) return null;
  const component = overlayComponents.get(content.id);
  if (!component) throw new Error(`Overlay is not registered in the overlay entry point: ${content.id}`);
  return createElement(component, { ...content.props, key: content.id });
}

export function startOverlays() {
  render(<OverlayRoot />);
}
