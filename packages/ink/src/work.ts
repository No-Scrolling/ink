/** Run synchronous batches on the JavaScript thread, yielding to input between
 * slices. Each range includes start and excludes end. Keep one batch short. */
export async function runInSlices(
  count: number,
  visit: (start: number, end: number) => void,
  { batchSize = 256, signal }: { batchSize?: number; signal?: AbortSignal } = {},
): Promise<void> {
  if (!Number.isSafeInteger(count) || count < 0) throw new RangeError("Invalid item count");
  if (!Number.isSafeInteger(batchSize) || batchSize <= 0) throw new RangeError("Invalid batch size");
  signal?.throwIfAborted();
  let start = 0;
  while (start < count) {
    const deadline = performance.now() + 1;
    do {
      const end = Math.min(count, start + batchSize);
      visit(start, end);
      signal?.throwIfAborted();
      start = end;
    } while (start < count && performance.now() < deadline);
    if (start === count) return;
    // A resolved promise alone doesn't return control to the native event loop.
    await new Promise<void>(resolve => setTimeout(resolve, 0));
    signal?.throwIfAborted();
  }
}
