const CHUNK = 8192;
const LIMIT = 65536;

// Only the head write is in flight. Batch text that accumulates during its
// round trip, without a debounce delay or parallel writes racing in Rust.
export class TerminalInputQueue {
  private batches: number[][] = [];
  private queued = 0;
  private mergeable = false;
  private stopped = false;

  private readonly write: (bytes: number[]) => Promise<void>;
  private readonly error: (error: unknown) => void;

  constructor(write: (bytes: number[]) => Promise<void>, error: (error: unknown) => void) {
    this.write = write;
    this.error = error;
  }

  push(bytes: Uint8Array) {
    if (this.stopped || !bytes.length) return;
    if (this.queued + bytes.length > LIMIT) {
      this.error('Input queue limit (64 KiB) exceeded');
      return;
    }
    const idle = this.queued === 0;
    this.queued += bytes.length;
    // Keep Enter, Escape, mouse reports and bracketed pastes separate.
    const text = bytes.every((b) => b >= 32 && b !== 127);
    const tail = this.batches.at(-1);
    if (text && this.mergeable && tail && tail.length + bytes.length <= CHUNK) {
      tail.push(...bytes);
    } else {
      for (let i = 0; i < bytes.length; i += CHUNK)
        this.batches.push(Array.from(bytes.subarray(i, i + CHUNK)));
    }
    this.mergeable = text;
    if (idle) void this.flush();
  }

  private async flush() {
    try {
      while (this.batches.length) {
        const pending = this.batches;
        this.batches = [];
        this.mergeable = false;
        for (const batch of pending) {
          if (this.stopped) return;
          await this.write(batch);
          this.queued -= batch.length;
        }
      }
    } catch (error) {
      // Do not submit a partial command after a failed write.
      if (!this.stopped) this.error(error);
    } finally {
      this.batches = [];
      this.queued = 0;
    }
  }

  dispose() {
    this.stopped = true;
    this.batches = [];
  }
}
