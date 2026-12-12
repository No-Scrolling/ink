import { expect, test } from "bun:test";
import { displayTiming } from "./device-observations";

test("only the displayed scroll position counts, even with late or missing driver reports", () => {
  const timing = displayTiming([
    "MoveQueued ns=10",
    "MoveQueued ns=15 event_ns=11",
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
    { id: 7, eventToDisplayNs: 29, dispatchToSubmitNs: 5, dispatchToDisplayNs: 25 },
    { id: 8, eventToDisplayNs: null, dispatchToSubmitNs: 8, dispatchToDisplayNs: null },
  ]);
  expect(timing.latencyNs).toEqual({
    samples: 1, eventToDispatch: { median: 4, p95: 4 }, dispatchToSubmit: { median: 5, p95: 5 },
    submitToDisplay: { median: 20, p95: 20 }, eventToDisplay: { median: 29, p95: 29 },
  });
  expect(timing.submissions.get(54)).toBe(60);
});
