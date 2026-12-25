import { applyPatches, current, enableMapSet, enablePatches, freeze, isDraft, nothing, original, produce, produceWithPatches } from "immer";

enableMapSet();
enablePatches();

const base = { todos: [{ title: "a", done: false }, { title: "b", done: false }], other: { kept: true } };

export const checks = {
  sharing: () => {
    const next = produce(base, draft => { draft.todos[1].done = true; });
    return [next !== base, next.other === base.other, next.todos[0] === base.todos[0], next.todos[1].done, base.todos[1].done,
      Object.isFrozen(next.todos[1]), (() => { try { (next.todos[1] as { done: boolean }).done = false; return "written"; } catch (e) { return (e as Error).name; } })()];
  },
  unchanged: () => produce(base, draft => { draft.todos[0].done = false; }) === base,
  arrays: () => produce([3, 1, 2], draft => { draft.push(5); draft.sort(); draft.splice(1, 1, 9, 9); }),
  mapAndSet: () => {
    const state = { map: new Map([["a", { n: 1 }]]), set: new Set([1, 2]) };
    const next = produce(state, draft => {
      draft.map.get("a")!.n = 2;
      draft.map.set("b", { n: 3 });
      draft.set.delete(1);
      draft.set.add(3);
    });
    return [[...next.map], [...next.set], state.map.get("a")!.n, [...state.set]];
  },
  patches: () => {
    const [next, patches, inverse] = produceWithPatches(base, draft => {
      draft.todos[0].done = true;
      draft.todos.push({ title: "c", done: false });
    });
    return [patches, inverse, applyPatches(base, patches).todos.length, applyPatches(next, inverse)];
  },
  drafts: () => {
    let seen: unknown;
    const next = produce(base, draft => {
      draft.other.kept = false;
      seen = [isDraft(draft.other), original(draft.other)!.kept, current(draft.other).kept];
    });
    const revoked = (() => { let leaked: { kept: boolean }; produce(base, draft => { leaked = draft.other; }); try { return leaked!.kept; } catch (e) { return (e as Error).name; } })();
    return [seen, next.other.kept, revoked, produce(1, () => nothing) === undefined, Object.isFrozen(freeze({ a: {} }, true).a)];
  },
};
