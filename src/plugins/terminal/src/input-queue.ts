const CHUNK = 8192;
const LIMIT = 65536;

type Batch = { bytes: number[]; editable: boolean };

// Plain editing and navigation keys share the ordered window. Keep
// other controls, especially Enter and paste delimiters, separate.
function isEditable(bytes: Uint8Array) {
  if (bytes.every((b) => b >= 32 || b === 8)) return true;
  if (bytes[0] !== 27 || bytes.length > 4) return false;
  return /^\x1b(?:\[3~|[O\[][ABCDHF])$/.test(String.fromCharCode(...bytes));
}

export class TerminalInputQueue {
  private batches: Batch[] = [];
  private queued = 0;
  private stopped = false;
  private next = 1;
  private pending = new Map<number, number>();
  private write: (bytes: number[], seq: number) => Promise<void>;
  private error: (error: unknown) => void;
  private window: number;

  constructor(
    write: (bytes: number[], seq: number) => Promise<void>,
    error: (error: unknown) => void,
    pipelined = false,
  ) {
    this.write = write;
    this.error = error;
    this.window = pipelined ? 8 : 1;
  }

  push(bytes: Uint8Array) {
    if (this.stopped || !bytes.length) return;
    if (this.queued + bytes.length > LIMIT) {
      this.error('Input queue limit (64 KiB) exceeded');
      return;
    }
    this.queued += bytes.length;
    const editable = isEditable(bytes);
    const tail = this.batches.at(-1);
    if (editable && tail?.editable && tail.bytes.length + bytes.length <= CHUNK) {
      tail.bytes.push(...bytes);
    } else {
      for (let i = 0; i < bytes.length; i += CHUNK)
        this.batches.push({ bytes: Array.from(bytes.subarray(i, i + CHUNK)), editable });
    }
    this.flush();
  }

  private flush() {
    while (!this.stopped && this.batches.length && this.pending.size < this.window) {
      // Never submit Enter or a paste delimiter after a partial failed write.
      if (!this.batches[0].editable && this.pending.size) return;
      const batch = this.batches.shift()!;
      const seq = this.next++;
      this.pending.set(seq, batch.bytes.length);
      void this.send(batch.bytes, seq);
      if (!batch.editable) return;
    }
  }

  private async send(bytes: number[], seq: number) {
    try {
      await this.write(bytes, seq);
      if (this.stopped || !this.pending.has(seq)) return;
      // The server acknowledges only a contiguous prefix of completed writes.
      for (const [id, size] of this.pending) {
        if (id > seq) break;
        this.pending.delete(id);
        this.queued -= size;
      }
      this.flush();
    } catch (error) {
      if (this.stopped || !this.pending.has(seq)) return;
      this.batches = [];
      this.pending.clear();
      this.queued = 0;
      // A sequence gap invalidates the attachment. Never retry a keystroke.
      this.stopped = this.window > 1;
      this.error(error);
    }
  }

  dispose() {
    this.stopped = true;
    this.batches = [];
    this.pending.clear();
  }
}
