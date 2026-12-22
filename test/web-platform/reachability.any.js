// A release build leaves out the web APIs a bundle cannot reach. None of these may be left out.
test(() => {
  assert_equals(typeof TransformStream, "function");
  assert_equals(typeof globalThis.WebSocket, "function");
  assert_equals(typeof CountQueuingStrategy, "function");
}, "a global which is only asked about with typeof is a function");

test(() => {
  const names = ["Headers"];
  for (const name of names) assert_equals(new globalThis[name]([["a", "1"]]).get("a"), "1");
}, "a global named only by a string is whole");
