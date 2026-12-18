import type { Terminal } from 'ghostty-web';

// One UTF-16 unit per physical cell. Only append to a blank line suffix.
type Screen = { x: number; y: number; mode: number; line: string };
const secret =
  /password|passphrase|mot de passe|secret|one[- ]time|verification code|auth(?:entication)? code|\b(?:pin|otp|token)\b/i;
const printable = /^[ -~À-ÖØ-öø-ÿ]$/;

export class Prediction {
  private anchor?: Screen;
  private pending = '';
  private sent: number[] = [];
  private delays: number[] = [];

  reset() {
    this.anchor = undefined;
    this.pending = '';
    this.sent = [];
    this.delays = [];
  }

  get deadline() {
    return this.sent.length ? this.sent[0] + 1000 : undefined;
  }

  get tracking() {
    return !!this.anchor;
  }

  get preview() {
    if (
      !this.anchor ||
      !this.pending ||
      this.delays.length < 3 ||
      this.delays.filter((ms) => ms > 30).length < 2
    )
      return;
    return { x: this.anchor.x, y: this.anchor.y, text: this.pending };
  }

  input(text: string, screen: Screen | undefined, now: number) {
    this.observe(screen, now);
    if (
      !screen ||
      !printable.test(text) ||
      secret.test(screen.line) ||
      screen.line.slice(screen.x).trim() ||
      this.pending.length >= 128 ||
      screen.x + this.pending.length + 1 >= screen.line.length
    ) {
      this.reset();
      return;
    }
    this.anchor = screen;
    this.pending += text;
    this.sent.push(now);
  }

  // PTY write receipts say nothing about what the application displayed.
  observe(screen: Screen | undefined, now: number) {
    const old = this.anchor;
    if (!old) return;
    if (
      !screen ||
      screen.mode !== old.mode ||
      screen.y !== old.y ||
      screen.line.length !== old.line.length ||
      secret.test(screen.line) ||
      (this.deadline !== undefined && now >= this.deadline)
    ) {
      this.reset();
      return;
    }
    const count = screen.x - old.x;
    if (
      count < 0 ||
      count > this.pending.length ||
      screen.line !==
        old.line.slice(0, old.x) + this.pending.slice(0, count) + old.line.slice(screen.x)
    ) {
      this.reset();
      return;
    }
    for (const sent of this.sent.splice(0, count)) {
      this.delays.push(now - sent);
      if (this.delays.length > 3) this.delays.shift();
    }
    this.pending = this.pending.slice(count);
    this.anchor = screen;
  }
}

export function echoScreen(term: Terminal, executable?: string): Screen | undefined {
  const vt = term.wasmTerm;
  if (!vt || term.viewportY || term.hasSelection()) return;
  const alternate = vt.isAlternateScreen();
  const mouse = term.hasMouseTracking();
  const { x, y, visible } = vt.getCursor();
  if (!visible) return;
  const row = vt.getLine(y);
  if (!row) return;
  let line = row
    .map((c) =>
      c.width !== 1 || c.grapheme_len || c.codepoint > 65535
        ? '\uFFFD'
        : String.fromCharCode(c.codepoint || 32),
    )
    .join('');
  if (alternate || mouse) {
    // Only the observed Codex composer may preview in a full-screen TUI.
    if (
      !/(?:^|[\\/])(?:ong-)?codex(?:\.exe)?$/i.test(executable ?? '') ||
      !line.startsWith('› ') ||
      x < 2 ||
      secret.test(line)
    )
      return;
    // The composer replaces its placeholder on the first keystroke. Start
    // observing immediately so fast keys stay aligned with delayed output.
    if (x === 2) line = line.slice(0, x).padEnd(line.length);
  }
  const mode =
    Number(term.getMode(1)) +
    2 * Number(term.getMode(2004)) +
    4 * Number(alternate) +
    8 * Number(mouse);
  return { x, y, line, mode };
}

// A transient, non-interactive canvas. No speculative text enters Ghostty,
// selections, snapshots, accessibility text, history or plugin storage.
export class EchoOverlay {
  private prediction = new Prediction();
  private canvas?: HTMLCanvasElement;
  private expiry?: ReturnType<typeof setTimeout>;
  private frame?: number;
  private redraw?: number;
  private term: Terminal;
  private host: HTMLElement;
  private key?: string;

  private executable?: string;

  constructor(term: Terminal, host: HTMLElement, executable?: string) {
    this.executable = executable;
    this.term = term;
    this.host = host;
  }

  reset = () => {
    this.key = undefined;
    this.prediction.reset();
    if (this.frame !== undefined) cancelAnimationFrame(this.frame);
    this.frame = undefined;
    if (this.redraw !== undefined) cancelAnimationFrame(this.redraw);
    this.redraw = undefined;
    clearTimeout(this.expiry);
    this.canvas?.remove();
    this.canvas = undefined;
  };

  // Ghostty emits onKey and onData synchronously for plain keyboard text.
  keydown(event: KeyboardEvent) {
    if (event.key === 'Shift') return;
    if (
      event.isComposing ||
      event.ctrlKey ||
      event.altKey ||
      event.metaKey ||
      !printable.test(event.key)
    ) {
      this.reset();
      return;
    }
    this.key = event.key;
    queueMicrotask(() => {
      this.key = undefined;
    });
  }

  input(text: string) {
    if (this.key !== text) return this.reset();
    this.key = undefined;
    this.prediction.input(text, echoScreen(this.term, this.executable), performance.now());
    this.update();
  }

  output() {
    if (!this.prediction.tracking) return;
    // Codex can split a redraw across PTY chunks with the cursor hidden.
    // Suppress the overlay and allow one frame for the final cursor position.
    const vt = this.term.wasmTerm;
    if (vt?.isAlternateScreen() && !vt.getCursor().visible) {
      this.canvas?.remove();
      this.canvas = undefined;
      if (this.redraw === undefined)
        this.redraw = requestAnimationFrame(() => {
          this.redraw = undefined;
          this.reconcile();
        });
      return;
    }
    if (this.redraw !== undefined) cancelAnimationFrame(this.redraw);
    this.redraw = undefined;
    this.reconcile();
  }

  private reconcile() {
    this.prediction.observe(echoScreen(this.term, this.executable), performance.now());
    this.update();
  }

  private update() {
    clearTimeout(this.expiry);
    const deadline = this.prediction.deadline;
    if (deadline !== undefined)
      this.expiry = setTimeout(this.reset, Math.max(0, deadline - performance.now()));
    if (!this.prediction.tracking) return this.reset();
    if (this.frame !== undefined || (!this.canvas && !this.prediction.preview)) return;
    // Replace confirmed preview cells in the same frame as the real paint.
    this.frame = requestAnimationFrame(() => {
      this.frame = undefined;
      this.draw();
    });
  }

  private draw() {
    const preview = this.prediction.preview;
    const renderer = this.term.renderer;
    if (!preview || !renderer || this.redraw !== undefined) {
      this.canvas?.remove();
      this.canvas = undefined;
      return;
    }
    const { x, y, text } = preview;
    const { charWidth: w, charHeight: h } = renderer;
    const canvas = this.canvas ?? document.createElement('canvas');
    const scale = window.devicePixelRatio || 1;
    const width = (text.length + 1) * w;
    canvas.className = 'terminal-echo';
    canvas.style.left = x * w + 'px';
    canvas.style.top = y * h + 'px';
    canvas.style.width = width + 'px';
    canvas.style.height = h + 'px';
    canvas.width = Math.ceil(width * scale);
    canvas.height = Math.ceil(h * scale);
    const ctx = canvas.getContext('2d');
    if (!ctx) return;
    ctx.scale(scale, scale);
    const { theme, fontFamily, fontSize } = this.term.options;
    ctx.font = `${fontSize}px ${fontFamily}`;
    const baseline =
      Math.ceil(ctx.measureText('M').actualBoundingBoxAscent || (fontSize ?? 14) * 0.8) + 1;
    const cell = this.term.wasmTerm?.getLine(y)?.[x];
    ctx.fillStyle =
      cell && this.term.wasmTerm?.isAlternateScreen()
        ? `rgb(${cell.bg_r}, ${cell.bg_g}, ${cell.bg_b})`
        : (theme?.background ?? '#000');
    ctx.fillRect(0, 0, width, h);
    ctx.fillStyle = theme?.foreground ?? '#fff';
    ctx.globalAlpha = 0.8;
    for (let i = 0; i < text.length; i++) ctx.fillText(text[i], i * w, baseline);
    ctx.fillStyle = theme?.cursor ?? ctx.fillStyle;
    ctx.fillRect(text.length * w, 0, w, h);
    if (!this.canvas) this.host.appendChild(canvas);
    this.canvas = canvas;
  }
}
