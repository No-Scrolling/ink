// Each check reports on its own, so one failure does not hide the others.
declare const __inkPost: (source: string) => void;

export type Checks = Record<string, () => unknown>;

export async function report(checks: Checks) {
  for (const [name, check] of Object.entries(checks)) {
    try {
      const value = await check();
      __inkPost(JSON.stringify({ type: "check", name, value }));
    } catch (error) {
      __inkPost(JSON.stringify({ type: "check", name, thrown: String(error) }));
    }
  }
  __inkPost(JSON.stringify({ type: "done" }));
}
