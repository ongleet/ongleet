/** Batch event bursts without overlapping reads or publishing superseded results. */
export function createRefreshQueue<T>(
  read: () => Promise<T>,
  publish: (value: T) => void,
  failed: (error: unknown) => void,
  delayMs = 25,
) {
  let disposed = false;
  let reading = false;
  let dirty = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  function schedule() {
    if (disposed) return;
    dirty = true;
    if (reading || timer !== undefined) return;
    // Fixed window: continuous events cannot keep postponing the next read.
    timer = setTimeout(() => {
      timer = undefined;
      void refresh();
    }, delayMs);
  }
  async function refresh() {
    if (disposed) return;
    dirty = true;
    if (reading) return;
    if (timer !== undefined) clearTimeout(timer);
    timer = undefined;
    dirty = false;
    reading = true;
    try {
      const value = await read();
      if (!disposed && !dirty) publish(value);
    } catch (error) {
      if (!disposed && !dirty) failed(error);
    } finally {
      reading = false;
      if (dirty) schedule();
    }
  }
  return {
    refresh,
    schedule,
    dispose() {
      disposed = true;
      if (timer !== undefined) clearTimeout(timer);
      timer = undefined;
    },
  };
}
