import { expect, test } from "bun:test";
import { displayTiming } from "./device-observations";

test("only the displayed scroll position counts, even with late or missing driver reports", () => {
  const timing = displayTiming([
    "MoveQueued ns=10",
    "MoveQueued ns=15 event_ns=11 lag_ns=3",
    "ScrollApplied scene=4 scroll_y=35 ns=18",
    "Presented id=7 scene=4 scroll_y=35 ns=20",
    "MoveQueued ns=30",
    "ScrollApplied scene=4 scroll_y=48 ns=34",
    "Presented id=8 scene=4 scroll_y=48 ns=38",
    "Presentation id=7 actual_ns=40",
    "MoveQueued ns=50",
    "ScrollApplied scene=4 scroll_y=68 ns=52",
    "Presented id=9 scene=4 scroll_y=72 ns=54",
    "Presentation id=9 actual_ns=60",
  ].map(message => ({ message })));
  expect(timing.changedMoves).toBe(3);
  expect(timing.moves).toEqual([
    { id: 7, sampleLagNs: 3, eventToDisplayNs: 29, dispatchToSubmitNs: 5, dispatchToDisplayNs: 25 },
    { id: 8, sampleLagNs: 0, eventToDisplayNs: null, dispatchToSubmitNs: 8, dispatchToDisplayNs: null },
  ]);
  expect(timing.latencyNs).toEqual({
    samples: 1, eventToDispatch: { median: 4, p95: 4 }, dispatchToSubmit: { median: 5, p95: 5 },
    submitToDisplay: { median: 20, p95: 20 }, eventToDisplay: { median: 29, p95: 29 }, positionAge: { median: 32, p95: 32 },
  });
  expect(timing.submissions.get(54)).toBe(60);
});

test("a future deadline must leave enough time to draw", () => {
  const timing = displayTiming([
    "MotionTimeline earlier_ns=null preferred_ns=12000000 budget_ns=4000000",
    "MotionTimeline earlier_ns=-500000 preferred_ns=16000000 budget_ns=4000000",
    "MotionTimeline earlier_ns=3000000 preferred_ns=19000000 budget_ns=4000000",
    "MotionTimeline earlier_ns=4000000 preferred_ns=20000000 budget_ns=4000000",
  ].map(message => ({ message })));
  expect(timing.deadlines).toEqual({ callbacks: 4, earlier: 3, expired: 1, feasible: 1 });
});

test("even display intervals can hide uneven motion during one drag", () => {
  const timing = displayTiming([
    "MoveQueued ns=1",
    "ScrollApplied scene=5 scroll_y=100 ns=2",
    "Presented id=1 scene=5 scroll_y=100 ns=3",
    "MoveQueued ns=17",
    "ScrollApplied scene=5 scroll_y=81 ns=18",
    "Presented id=2 scene=5 scroll_y=81 ns=19",
    "MoveQueued ns=33",
    "ScrollApplied scene=5 scroll_y=24 ns=34",
    "Presented id=3 scene=5 scroll_y=24 ns=35",
    "InputUp ns=40",
    "MoveQueued ns=49",
    "ScrollApplied scene=5 scroll_y=0 ns=50",
    "InputUp ns=51",
    "Presented id=4 scene=5 scroll_y=0 ns=52",
    "MoveQueued ns=65",
    "ScrollApplied scene=5 scroll_y=5 ns=66",
    "Presented id=5 scene=5 scroll_y=5 ns=67",
    "MoveQueued ns=81",
    "ScrollApplied scene=5 scroll_y=20 ns=82",
    "Presented id=7 scene=5 scroll_y=20 ns=83",
    "Presentation id=1 actual_ns=16",
    "Presentation id=2 actual_ns=32",
    "Presentation id=3 actual_ns=48",
    "Presentation id=4 actual_ns=64",
    "Presentation id=5 actual_ns=80",
    "Presentation id=7 actual_ns=96",
  ].map(message => ({ message })));
  expect(timing.steps).toEqual([
    { id: 2, intervalNs: 16, deltaPx: -19 },
    { id: 3, intervalNs: 16, deltaPx: -57 },
  ]);
});
