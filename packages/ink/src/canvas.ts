import type { ReactNode } from "react";
import type { IconAsset } from "./assets";
import { createElement, useRef } from "./react";
import { hostCodecs, queue, type HostCodec } from "./host";

import type { GestureProps } from "./press";

type Bounds = { x: number; y: number; width: number; height: number };

export function Canvas(props: { width: number; height: number; children?: ReactNode }) {
  return createElement("Canvas", props);
}

export function Rectangle(props: Bounds & {
  fill?: string;
  stroke?: string;
  strokeWidth?: number;
  onPress?: () => void;
  onDragEnter?: () => void;
  onDragStart?: () => void;
  onDragEnd?: () => void;
  haptic?: boolean;
} & GestureProps) {
  return createElement("CanvasRectangle", props);
}

/** Native-owned horizontal selection. Remount to reset its initial position. */
export function CanvasRange({
  total, span, initialStart, step = 1, snapPoints = [], snapDistance = 6, tapSnapDistance = 10, hitSlop = 10,
  minDragWidth = 0, inset = 4, innerFill = "#666666", dragOnly = false, snapOnTap = false, progress = 0,
  progressDurationMs = 0, progressPlaying = false, progressLoop = false, progressFill = "#FFFFFF", ...props
}: Bounds & {
  total: number;
  span: number;
  initialStart: number;
  step?: number;
  snapPoints?: readonly number[];
  /** Distances and inset use Canvas logical units. Drag release distance is 1.5× entry. */
  snapDistance?: number;
  tapSnapDistance?: number;
  hitSlop?: number;
  /** Minimum selection drag target width; does not change drawing or tap-to-seek. */
  minDragWidth?: number;
  inset?: number;
  fill?: string;
  innerFill?: string;
  /** Move only by dragging the selection; taps inside emit a relative seek. */
  dragOnly?: boolean;
  /** In drag-only mode, marker taps move the selection before considering a seek. */
  snapOnTap?: boolean;
  /** Playback fraction inside the selection, from zero to one. */
  progress?: number;
  /** Enables native playback interpolation; zero keeps progress static. */
  progressDurationMs?: number;
  /** Actual playback advancement, false while paused or buffering. */
  progressPlaying?: boolean;
  progressLoop?: boolean;
  progressFill?: string;
  onRangeSeek?: (position: number) => void;
  onRangeStart?: () => void;
  onRangeCommit?: (start: number) => void;
  /** FIFO snapshot before another press or Back; never emitted for movement. */
  onRangeSnapshot?: (start: number) => void;
}) {
  return createElement("CanvasRectangle", {
    ...props,
    range: {
      total, span, initialStart, step, snapPoints, snapDistance, tapSnapDistance, hitSlop, minDragWidth, inset,
      innerFill, dragOnly, snapOnTap, progress, progressDurationMs, progressPlaying, progressLoop, progressFill,
    },
  });
}

type PathPoints = readonly (readonly [x: number, y: number])[];

type PathSnapshot = {
  xs: number[];
  ys: number[];
  geometry: Float32Array;
};

function snapshotPath(points: PathPoints, previous: PathSnapshot | undefined): PathSnapshot {
  const count = points.length;
  let index = 0;
  let xs: number[] | undefined;
  let ys: number[] | undefined;
  let shared: Float32Array | undefined;
  if (previous?.xs.length === count) {
    const { xs: beforeX, ys: beforeY } = previous;
    // Compare the original numbers to detect in-place edits without rounding each point.
    for (; index < count; index++) {
      const point = points[index];
      if (point?.length === 2 && point[0] === beforeX[index] && point[1] === beforeY[index]) continue;
      break;
    }
    if (index === count) return previous;
    xs = beforeX.slice(0, index);
    ys = beforeY.slice(0, index);
    shared = previous.geometry;
  }

  xs ??= [];
  ys ??= [];
  const length = count * 2;
  let geometry = shared ?? new Float32Array(length);
  for (; index < count; index++) {
    const point = points[index];
    const x = point?.[0], y = point?.[1];
    if (point?.length !== 2 || typeof x !== "number" || typeof y !== "number") {
      throw new TypeError("CanvasPath points must be x, y pairs of numbers");
    }
    xs.push(x);
    ys.push(y);
    const offset = index * 2;
    if (geometry === shared) {
      if (geometry[offset] === Math.fround(x) && geometry[offset + 1] === Math.fround(y)) continue;
      geometry = new Float32Array(length);
      geometry.set(shared.subarray(0, offset));
    }
    geometry[offset] = x;
    geometry[offset + 1] = y;
  }
  return { xs, ys, geometry };
}

// A path's points are binary, and an update says only what changed.
const pathCodec: HostCodec = {
  create(instance) {
    const { points, stroke, strokeWidth } = instance.props;
    if (points instanceof Float32Array) return { op: "canvaspath", id: instance.id, create: true, points, props: { stroke, strokeWidth } };
  },
  update(instance, previous, props) {
    if (!(props.points instanceof Float32Array)) return false;
    const points = props.points === previous.points ? undefined : props.points;
    const style: Record<string, unknown> = {};
    if (!Object.is(previous.stroke, props.stroke)) style.stroke = props.stroke === undefined ? "#ffffff" : props.stroke;
    if (!Object.is(previous.strokeWidth, props.strokeWidth)) style.strokeWidth = props.strokeWidth === undefined ? 1 : props.strokeWidth;
    if (points || Object.keys(style).length) {
      queue({ op: "canvaspath", id: instance.id, points, props: style }, true);
    }
    return true;
  },
};

/** A line through points in canvas units, with round ends and joins. Paths draw above the canvas's rectangles and text. */
export function CanvasPath({ points, ...props }: {
  points: PathPoints;
  stroke?: string;
  strokeWidth?: number;
}) {
  const cache = useRef<PathSnapshot | undefined>(undefined);
  const snapshot = snapshotPath(points, cache.current);
  cache.current = snapshot;
  hostCodecs.CanvasPath = pathCodec;
  return createElement("CanvasPath", { ...props, points: snapshot.geometry });
}

export function CanvasText({ children, ...props }: Bounds & {
  children: string | number;
  size?: number;
  colour?: string;
  align?: "start" | "center" | "end";
  tabularNumbers?: boolean;
}) {
  return createElement("CanvasText", { ...props, text: String(children) });
}

export function CanvasIcon({ size = 28, ...props }: {
  x: number;
  y: number;
  name: IconAsset;
  size?: number;
  colour?: string;
}) {
  return createElement("CanvasIcon", { ...props, width: size, height: size });
}
