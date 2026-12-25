/** Names itself as many apps do, which only works while the class keeps its name. */
export class FixtureError extends Error {
  constructor(message: string) {
    super(message);
    this.name = this.constructor.name;
  }
}

export function readFixture(name: string): string {
  if (name) throw new FixtureError(`broken ${name}`);
  return name;
}

export async function rejectFixture() {
  await Promise.resolve();
  throw "late fixture";
}

export function exhaustMemory() {
  let kept: object | undefined;
  for (;;) kept = { kept };
}
