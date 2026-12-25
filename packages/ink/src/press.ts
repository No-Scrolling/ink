import type { CheckedDestination, Destination } from "./navigation";
import { openLink } from "./external";

export type SwipeDirection = "left" | "right" | "up" | "down";

/** Gestures that `Stack`, `Text` and Canvas `Rectangle` accept alongside `onPress`. */
export type GestureProps = {
  /** Called on a second tap within 300 ms. A first tap still calls `onPress`, if set. */
  onDoubleTap?: () => void;
  /** Called when a drag that starts on the element travels at least 40 units, with its main direction. */
  onSwipe?: (direction: SwipeDirection) => void;
  /** Called when the element is held without moving. A long press does not also call `onPress`. */
  onLongPress?: () => void;
};

export type PressProps<D extends Destination = Destination> =
  | { href: D & CheckedDestination<D>; url?: never; onPress?: never }
  | { url: string; href?: never; onPress?: never }
  | { onPress?: () => void; href?: never; url?: never };

/**
 * The router gives this its `navigate`. An import would be a cycle: the host tree uses
 * `pressHandler`, and the router is built on the runtime which builds the tree.
 */
export const router: { navigate?: (destination: Destination) => void } = {};

export function pressHandler({ href, url, onPress }: { href?: Destination; url?: string; onPress?: () => void }) {
  if (href !== undefined && (url !== undefined || onPress !== undefined) || url !== undefined && onPress !== undefined) {
    throw new Error("Use only one of href, url or onPress");
  }
  if (href !== undefined) return () => {
    if (!router.navigate) throw new Error("Navigation is unavailable before the app mounts");
    router.navigate(href);
  };
  if (url !== undefined) return () => openLink(url);
  return onPress;
}
