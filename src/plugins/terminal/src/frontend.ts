import { attachTerminalScroll } from '../../../terminal-scroll';
import {
  SdkError,
  type PluginSdk,
  type PtyOutput as Output,
  type ProcessStatus,
} from '../../../sdk';
import {
  FitAddon,
  type Ghostty,
  Terminal,
  LinkDetector,
  OSC8LinkProvider,
  UrlRegexProvider,
} from 'ghostty-web';
import wasmUrl from 'ghostty-web/ghostty-vt.wasm?url';
import { EchoOverlay } from './predictive-echo';
import { TerminalInputQueue } from './input-queue';
import { encodeKeys } from './keys';
import { consumeOutput, initializeTerminal, SCROLLBACK_LINES } from '../../../byte-transport';
import { prepareTerminalRendering } from '../../../terminal-rendering';
import {
  TerminalHistory,
  TERMINAL_HISTORY_SEPARATOR,
  compactTerminalHistory,
} from '../../../terminal-history';
import { createEngineLoader } from '../../../engine-loader';
import { attachTerminalMouse } from '../../../terminal-mouse';
import { TerminalLinks } from '../../../terminal-links';
import { TerminalOsc } from '../../../terminal-osc';
import { terminalSelectionText, attachTerminalSelection } from '../../../terminal-selection';

const loadGhostty = createEngineLoader(wasmUrl);
// Lets applications distinguish a lone Escape from a following key sequence.
const KEY_INTERVAL_MS = 50;

export type { ProcessStatus } from '../../../sdk';
export class TerminalFrontend {
  private static instances = new Set<TerminalFrontend>();

  static async saveAllHistory() {
    await Promise.all([...this.instances].map((terminal) => terminal.saveHistory()));
  }

  private term?: Terminal;
  private observer?: ResizeObserver;
  private subscriptions: { dispose(): void }[] = [];
  private id?: number;
  private rendering?: ReturnType<typeof prepareTerminalRendering>;
  private inputQueue?: TerminalInputQueue;
  private predictive = false;
  private privateInput = false;
  private echo?: EchoOverlay;
  private pasting = false;
  private visible = true;
  private fitVisible?: () => void;
  private replaying = false;
  private finishStartupReplay?: () => void;
  private history?: TerminalHistory;
  private disposed = false;
  private unregisterValidation?: () => void;

  constructor(
    private host: HTMLElement,
    private tabId: number,
    private changed: (status: ProcessStatus | null) => void,
    private error: (error: unknown) => void,
    private sdk: PluginSdk,
    private executable?: string,
  ) {
    TerminalFrontend.instances.add(this);
    document.addEventListener('visibilitychange', this.visibilityChanged);
    if (import.meta.env.MODE === 'native-validation') {
      void import('../../../native-validation').then(({ registerTerminal }) => {
        if (this.disposed) return;
        this.unregisterValidation = registerTerminal(this.tabId, {
          state: () => ({
            sessionId: this.id,
            replaying: this.replaying,
            cols: this.term?.cols,
            rows: this.term?.rows,
            scrollback: this.term?.wasmTerm?.getScrollbackLength(),
            viewportY: this.term?.viewportY,
            selection: this.term ? terminalSelectionText(this.term).slice(0, 4096) : '',
            selectionRange: this.term?.getSelectionPosition(),
            alternate: this.term?.wasmTerm?.isAlternateScreen(),
          }),
          snapshot: () => this.snapshot(),
          selectAll: () => this.term?.selectAll(),
        });
      });
    }
  }

  private visibilityChanged = () => this.setVisible(this.visible);

  focus() {
    if (this.visible && !this.disposed) this.term?.focus();
  }

  setPredictiveEcho(enabled: boolean) {
    this.predictive = enabled;
    if (!enabled) this.echo?.reset();
  }

  private resetEcho = () => this.echo?.reset();

  setVisible(visible: boolean) {
    this.resetEcho();
    const becameVisible = visible && !this.visible;
    this.visible = visible;
    this.rendering?.visibilityChanged();
    if (!visible || document.hidden) {
      this.term?.blur();
      return;
    }
    if (!this.replaying) this.fitVisible?.();
    const term = this.term;
    if (term?.wasmTerm) term.renderer?.render(term.wasmTerm, true, term.viewportY, term);
    if (becameVisible) term?.focus();
  }

  async start(startIfStopped = true) {
    if (this.id !== undefined) throw new Error('Close the existing session first.');
    let ghostty: Ghostty;
    try {
      ghostty = await loadGhostty();
    } catch (cause) {
      const hint = import.meta.env.DEV
        ? ' Check that the development server is running: mise exec -- npm run tauri -- dev. Then close this tab and open a new one.'
        : ' Close this tab and open a new one. If the problem persists, restart the application.';
      throw new Error(`Unable to load the terminal engine.${hint}`, { cause });
    }
    if (this.disposed) return;
    this.disposeEmulator();
    const term = new Terminal({
      ghostty,
      cols: 80,
      rows: 24,
      fontSize: 14,
      scrollback: SCROLLBACK_LINES,
      theme: this.sdk.theme.getSnapshot().terminal.terminal,
    });
    this.term = term;
    this.history = new TerminalHistory(
      () => this.historySnapshot(),
      async (text) => {
        if (this.id !== undefined && this.term === term)
          await this.sdk.pty.saveHistory(this.id, text);
      },
      this.error,
    );
    const fit = new FitAddon();
    term.loadAddon(fit);
    this.rendering = prepareTerminalRendering(
      term,
      () => this.visible && !document.hidden,
      () => this.replaying,
    );
    term.open(this.host);
    this.rendering.opened();
    this.privateInput = false;
    this.echo = new EchoOverlay(term, this.host, this.executable);
    const cancelEvents = ['focusout', 'pointerdown', 'wheel', 'compositionstart'];
    for (const event of cancelEvents) this.host.addEventListener(event, this.resetEcho, true);
    window.addEventListener('blur', this.resetEcho);
    this.subscriptions.push(
      {
        dispose: () => {
          for (const event of cancelEvents)
            this.host.removeEventListener(event, this.resetEcho, true);
          window.removeEventListener('blur', this.resetEcho);
        },
      },
      term.onScroll(this.resetEcho),
      term.onSelectionChange(this.resetEcho),
      term.onKey(({ domEvent }) => {
        if (
          this.predictive &&
          !this.privateInput &&
          !this.replaying &&
          this.visible &&
          !document.hidden &&
          this.id !== undefined &&
          !this.pasting
        )
          this.echo?.keydown(domEvent);
      }),
    );
    // Pinned 0.4.0 only warns on options.theme assignment. Its renderer supports
    // decoration updates; WASM cell RGB/ANSI colors remain launch-time values.
    const unsubscribeTheme = this.sdk.theme.subscribe(() => {
      this.resetEcho();
      term.options.theme = this.sdk.theme.getSnapshot().terminal.terminal;
      term.renderer?.setTheme(term.options.theme!);
      this.rendering?.invalidate(true);
    });
    this.subscriptions.push({ dispose: unsubscribeTheme });
    this.subscriptions.push(attachTerminalSelection(term));
    const terminalLinks = new TerminalLinks(
      term,
      (bytes) => consumeOutput(term, bytes),
      (title) => this.sdk.tab.setTitle(title),
    );
    let readyLaunch: string | undefined;
    const reportCodexReady = () => {
      if (!readyLaunch || this.replaying || this.id === undefined) return;
      const launch = readyLaunch;
      readyLaunch = undefined;
      void this.sdk.pty.codexReady(this.id, launch).catch(this.error);
    };
    const terminalOsc = new TerminalOsc(
      (bytes) => terminalLinks.write(bytes),
      () => this.sdk.theme.getSnapshot().terminal.terminal,
      (text) => this.send(text),
      (launch) => {
        readyLaunch = launch;
        reportCodexReady();
      },
    );
    this.subscriptions.push(
      attachTerminalMouse(
        this.host,
        term,
        (bytes) => this.sendBytes(bytes),
        () => !this.replaying && this.visible && !this.disposed,
      ),
    );
    this.subscriptions.push(
      attachTerminalScroll(term, () => !this.replaying && this.visible && !this.disposed),
    );
    const redraw = () => {
      if (term.wasmTerm && this.visible)
        term.renderer?.render(term.wasmTerm, true, term.viewportY, term);
    };
    this.subscriptions.push(
      term.onSelectionChange(() => {
        redraw();
        void this.copy().catch(this.error);
      }),
    );
    const paste = (event: ClipboardEvent) => {
      event.preventDefault();
      event.stopImmediatePropagation();
      if (this.sdk.desktop.browser && event.clipboardData) {
        if (this.id !== undefined && !this.replaying && !this.disposed) {
          this.resetEcho();
          term.paste(event.clipboardData.getData('text/plain'));
        }
        return;
      }
      void this.paste().catch(this.error);
    };
    this.host.addEventListener('paste', paste, true);
    const copy = (event: ClipboardEvent) => {
      if (!term.getSelection()) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      if (this.sdk.desktop.browser && event.clipboardData)
        event.clipboardData.setData('text/plain', terminalSelectionText(term));
      else void this.copy().catch(this.error);
    };
    this.host.addEventListener('copy', copy, true);
    const middlePaste = (event: MouseEvent) => {
      if (event.button !== 1) return;
      // The mouse-reporting adapter runs first and consumes application mouse
      // events. Unconsumed middle clicks use the desktop's PRIMARY selection.
      event.preventDefault();
      event.stopImmediatePropagation();
      void this.paste('primary').catch(this.error);
    };
    const suppressMiddleDefault = (event: MouseEvent) => {
      if (event.button !== 1) return;
      event.preventDefault();
      event.stopImmediatePropagation();
    };
    this.host.addEventListener('mousedown', middlePaste, true);
    this.host.addEventListener('auxclick', suppressMiddleDefault, true);
    const links = new LinkDetector(term);
    links.registerProvider(new OSC8LinkProvider(term));
    links.registerProvider(new UrlRegexProvider(term));
    const click = (event: MouseEvent) => {
      if (!(event.ctrlKey || event.metaKey) || event.button !== 0 || this.replaying) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      const canvas = this.host.querySelector('canvas');
      if (!canvas || !term.renderer || !term.wasmTerm) return;
      const rect = canvas.getBoundingClientRect();
      const col = Math.floor((event.clientX - rect.left) / term.renderer.charWidth);
      const row =
        term.wasmTerm.getScrollbackLength() -
        Math.floor(term.viewportY) +
        Math.floor((event.clientY - rect.top) / term.renderer.charHeight);
      links.invalidateCache();
      void links
        .getLinkAt(col, row)
        .then((link) => {
          if (link && this.term === term && !this.disposed)
            return this.sdk.desktop.openUrl(link.text);
        })
        .catch(this.error);
    };
    this.host.addEventListener('click', click, true);
    this.subscriptions.push({
      dispose: () => {
        this.host.removeEventListener('paste', paste, true);
        this.host.removeEventListener('copy', copy, true);
        this.host.removeEventListener('mousedown', middlePaste, true);
        this.host.removeEventListener('auxclick', suppressMiddleDefault, true);
        this.host.removeEventListener('click', click, true);
        links.dispose();
      },
    });
    const fitVisible = () => {
      if (
        !this.replaying &&
        this.visible &&
        !document.hidden &&
        this.host.clientWidth > 0 &&
        this.host.clientHeight > 0
      )
        fit.fit();
    };
    this.fitVisible = fitVisible;
    fitVisible();
    initializeTerminal(term);
    // Clear the canvas immediately too; do not display recycled cells until
    // the library's next animation frame catches up with the reset VT state.
    if (term.wasmTerm) term.renderer?.render(term.wasmTerm, true, term.viewportY, term);
    this.observer = new ResizeObserver(fitVisible);
    this.observer.observe(this.host);
    this.sdk.tab.setTitle(null);
    this.subscriptions.push(
      term.onData((text) => {
        if (!this.replaying && text.length <= 16) this.rendering?.expectEcho();
        this.send(text);
        if (
          this.predictive &&
          !this.privateInput &&
          !this.replaying &&
          !this.pasting &&
          this.visible &&
          !document.hidden
        )
          this.echo?.input(text);
      }),
    );
    this.subscriptions.push(
      term.onResize(({ cols, rows }) => {
        this.resetEcho();
        if (this.id !== undefined && !this.replaying) {
          this.history?.changed();
          void this.sdk.pty.resize(this.id!, cols, rows).catch(this.error);
        }
      }),
    );
    const platform = await this.sdk.desktop.platform();
    if (this.disposed || this.term !== term) return;
    // ghostty-web's custom handler returns true when it handled the event.
    term.attachCustomKeyEventHandler((event) => {
      if (platform.commandShortcuts && event.metaKey && !event.ctrlKey && !event.altKey) {
        const key = event.key.toUpperCase();
        if (key === 'A') {
          term.selectAll();
          return true;
        }
        if (key === 'C' || key === 'V') {
          if (key === 'C') void this.copy().catch(this.error);
          else void this.paste().catch(this.error);
          return true;
        }
      }
      // Codex reads image data from the native clipboard on Ctrl+V. Upstream
      // otherwise lets WebKit swallow this key as a text-only browser paste.
      if (event.ctrlKey && !event.shiftKey && !event.altKey && event.key.toUpperCase() === 'V') {
        this.send('\x16');
        return true;
      }
      if (event.ctrlKey && event.shiftKey && ['C', 'V'].includes(event.key.toUpperCase())) {
        if (event.key.toUpperCase() === 'C') void this.copy().catch(this.error);
        else void this.paste().catch(this.error);
        return true;
      }
      return false;
    });
    if (import.meta.env.MODE === 'native-validation') {
      const { waitForConnection } = await import('../../../native-validation');
      await waitForConnection(this.tabId);
      if (this.disposed || this.term !== term) return;
    }
    const history = await this.sdk.pty.history().catch((error) => {
      this.error(error);
      return '';
    });
    if (this.disposed || this.term !== term) return;
    let replayError: unknown;
    let finishReplay!: () => void;
    const replayFinished = new Promise<void>((resolve) => {
      finishReplay = resolve;
    });
    this.finishStartupReplay = finishReplay;
    let started: Promise<number | undefined>;
    // Bound refresh IPC during bursts; native status is already updated before
    // this control event and remains independent of historical output replay.
    let statusReading = false;
    let statusDirty = false;
    const refreshProgramStatus = async (id: number) => {
      statusDirty = true;
      if (statusReading) return;
      statusReading = true;
      try {
        while (statusDirty && !this.disposed && this.id === id && this.term === term) {
          statusDirty = false;
          await this.sdk.pty.programStatusChanged(id);
        }
      } finally {
        statusReading = false;
      }
    };
    const receive = (event: Output) => {
      void (async () => {
        const id = await started;
        if (id === undefined || this.id !== id || this.term !== term || this.disposed) return;
        if (event.type === 'inputPrivacy') {
          this.privateInput = event.private;
          this.resetEcho();
        } else if (event.type === 'programStatus') {
          await refreshProgramStatus(id);
        } else if (event.type === 'data') {
          // Preserve byte boundaries all the way into Ghostty's stateful VT
          // parser. Never decode each PTY chunk as an independent UTF-8 string.
          terminalOsc.write(event.bytes);
          if (this.predictive && !this.replaying) this.echo?.output();
          if (!this.replaying) this.history?.changed();
          // 0.4.0 parses synchronously; its write callback waits for rAF, which
          // can stop in a hidden window. ACK parsing, not painting.
          await this.sdk.pty.acknowledge(id, event.seq);
        } else if (event.type === 'size') {
          term.resize(event.cols, event.rows);
          if (!this.replaying) this.history?.changed();
          await this.sdk.pty.acknowledge(id, event.seq);
        } else if (event.type === 'ready') {
          this.replaying = false;
          reportCodexReady();
          this.history?.changed();
          fitVisible();
          // A single full frame includes all replayed writes and resizes.
          this.rendering?.invalidate(true);
          await this.sdk.pty.acknowledge(id, event.seq);
          finishReplay();
        } else if (event.type === 'exit') {
          this.resetEcho();
          // Reconcile restart eligibility and Codex tags once, on actual exit.
          const status = await this.sdk.pty.status(id);
          if (this.id === id && this.term === term && !this.disposed) this.changed(status);
        } else if (event.type === 'eof') {
          this.resetEcho();
          await this.saveHistory();
        } else if (event.type === 'error') {
          this.resetEcho();
          replayError = new Error(event.message);
          finishReplay();
          this.error(event.message);
        }
      })().catch((error) => {
        replayError = error;
        finishReplay();
        this.error(error);
      });
    };
    // Clear both VT cells and canvas before connect can launch the command.
    // Never clear on focus: output and restored history must survive navigation.
    term.clear();
    term.renderer?.clear();
    if (term.wasmTerm) term.renderer?.render(term.wasmTerm, true, term.viewportY, term);
    started = this.sdk.pty
      .connect(
        {
          cols: term.cols,
          rows: term.rows,
          startIfStopped,
        },
        receive,
      )
      .then((connection) => {
        if (this.disposed || this.term !== term) return undefined;
        this.replaying = connection?.replay ?? false;
        if (history) {
          // Render saved text as text: never replay control sequences from disk.
          const safe = compactTerminalHistory(
            history.replace(/[\x00-\x09\x0b-\x1f\x7f-\x9f]/g, ''),
          );
          if (safe) {
            term.write(
              new TextEncoder().encode(
                safe.replace(/\n/g, '\r\n') + `\r\n${TERMINAL_HISTORY_SEPARATOR}\r\n`,
              ),
            );
          }
        }
        if (!connection) return undefined;
        if (connection.replay) term.resize(connection.cols, connection.rows);
        // Publish the ID before waiting output handlers resume.
        this.id = connection.id;
        this.inputQueue?.dispose();
        this.inputQueue = new TerminalInputQueue(
          (bytes, seq) => this.sdk.pty.input(connection.id, bytes, connection.inputGeneration, seq),
          (error) => {
            this.resetEcho();
            this.error(error);
          },
          connection.inputGeneration !== undefined,
        );
        if (!this.replaying) this.history?.changed();
        return connection.id;
      });
    try {
      await started;
      if (this.replaying) await replayFinished;
      this.finishStartupReplay = undefined;
      if (replayError) throw replayError;
      if (this.disposed || this.id === undefined) return;
      const status = await this.sdk.pty.status(this.id);
      if (this.disposed || this.term !== term) return;
      this.changed(status);
      fitVisible();
      if (this.visible) term.focus();
    } catch (error) {
      this.disposeEmulator();
      throw error;
    }
  }

  async saveHistory() {
    await this.history?.flush();
  }

  private historySnapshot(): string | undefined {
    const term = this.term;
    if (!term || this.id === undefined || this.replaying || this.disposed) return;
    const buffer = term.buffer.active;
    const lines: string[] = [];
    let budget = 60000; // At most 240 KiB UTF-8, below the native 256 KiB limit.
    for (
      let row = buffer.length - 1;
      row >= 0 && lines.length < SCROLLBACK_LINES && budget > 0;
      row--
    ) {
      const line = (buffer.getLine(row)?.translateToString(true) ?? '')
        .slice(-budget)
        .replace(/^[\uDC00-\uDFFF]/, '');
      lines.push(line);
      budget -= line.length + 1;
    }
    return compactTerminalHistory(lines.reverse().join('\n').trimEnd());
  }

  private send(text: string) {
    if (this.id === undefined || this.replaying || this.disposed) return;
    // Count UTF-8 bytes, including bracketed-paste framing. Reject a whole
    // oversized paste instead of silently truncating commands.
    if (text.length > 65536) {
      this.error('Input queue limit (64 KiB) exceeded');
      return;
    }
    this.sendBytes(new TextEncoder().encode(text));
  }

  private sendBytes(bytes: Uint8Array) {
    if (this.id === undefined || this.replaying || this.disposed) return;
    this.inputQueue?.push(bytes);
  }

  async copy() {
    const text = this.term?.hasSelection() ? terminalSelectionText(this.term) : '';
    if (text)
      await Promise.all([
        this.sdk.desktop.writeText(text),
        this.sdk.desktop.writeText(text, 'primary'),
      ]);
  }

  async paste(selection: 'clipboard' | 'primary' = 'clipboard') {
    this.resetEcho();
    const term = this.term;
    const id = this.id;
    if (!term || id === undefined || this.replaying || this.pasting) return;
    this.pasting = true;
    try {
      const result = await this.sdk.desktop.clipboard(selection);
      if (this.term !== term || this.id !== id || this.replaying || this.disposed) return;
      if (result.kind === 'image') this.send('\x16');
      else term.paste(result.text);
      term.focus();
    } finally {
      this.pasting = false;
    }
  }

  async interactionState(lines = 100) {
    if (!this.term || this.id === undefined)
      throw new SdkError('unavailable', 'Terminal unavailable');
    const term = this.term;
    const id = this.id;
    const status = await this.sdk.pty.status(id);
    if (this.term !== term || this.id !== id)
      throw new SdkError('unavailable', 'Terminal unavailable');
    const buffer = term.buffer.active;
    const rows: string[] = [];
    let bytes = 0;
    let encodedBytes = 0;
    let truncated = false;
    for (let row = buffer.length - 1; row >= Math.max(0, buffer.length - lines); row--) {
      const text = buffer.getLine(row)?.translateToString(true) ?? '';
      const size = new TextEncoder().encode(text).length + (rows.length ? 1 : 0);
      const encodedSize = new TextEncoder().encode(JSON.stringify(text)).length + 1;
      if (bytes + size > 48 * 1024 || encodedBytes + encodedSize > 48 * 1024) {
        truncated = true;
        break;
      }
      bytes += size;
      encodedBytes += encodedSize;
      rows.unshift(text);
    }
    return {
      summary: `Terminal ${status.state}`,
      data: {
        lines: rows,
        status,
        cols: term.cols,
        rows: term.rows,
        screen: buffer.type,
        replaying: this.replaying,
        totalLines: buffer.length,
        returnedLines: rows.length,
        truncated: truncated || rows.length < buffer.length,
      },
      observedAt: new Date().toISOString(),
      stale: this.replaying,
    };
  }

  async sendText(text: string, enter = false) {
    this.resetEcho();
    if (this.id === undefined || this.replaying || this.disposed)
      throw new SdkError('unavailable', 'Terminal unavailable');
    await this.sdk.pty.sendText(this.id, text, {
      enter,
      bracketedPaste: this.term?.getMode(2004) ?? false,
    });
    return { acknowledged: true };
  }

  /**
   * Write named keys as raw PTY input, one write per key, so applications can
   * tell a lone Escape from the start of an escape sequence. Bypasses agent
   * startup gating: interrupts and setup prompts must stay reachable.
   */
  async sendKeys(keys: unknown) {
    this.resetEcho();
    if (this.id === undefined || this.replaying || this.disposed || !this.term)
      throw new SdkError('unavailable', 'Terminal unavailable');
    const encoded = encodeKeys(keys, { applicationCursor: this.term.getMode(1) });
    const id = this.id;
    const bytes = new TextEncoder();
    for (const [index, sequence] of encoded.entries()) {
      if (index) await new Promise((resolve) => setTimeout(resolve, KEY_INTERVAL_MS));
      if (this.id !== id || this.disposed)
        throw new SdkError('unavailable', 'Terminal unavailable');
      await this.sdk.pty.input(id, Array.from(bytes.encode(sequence)));
    }
    return { acknowledged: true, keys: encoded.length };
  }

  snapshot(): string {
    if (!this.term || this.id === undefined)
      throw new Error('Snapshot unavailable: no connected terminal frontend');
    // The existing Ghostty buffer is authoritative. No second VT parser.
    const buffer = this.term.buffer.active;
    const lines: string[] = [];
    for (let row = Math.max(0, buffer.length - this.term.rows); row < buffer.length; row++) {
      lines.push(buffer.getLine(row)?.translateToString(true) ?? '');
    }
    return lines.join('\n').slice(0, 65536);
  }

  async close() {
    if (this.id === undefined) return;
    await this.sdk.pty.close(this.id);
    this.id = undefined;
    this.changed(null);
    this.disposeEmulator();
  }

  private disposeEmulator() {
    this.replaying = false;
    this.resetEcho();
    this.echo = undefined;
    this.inputQueue?.dispose();
    this.inputQueue = undefined;
    this.history?.dispose();
    this.history = undefined;
    this.observer?.disconnect();
    this.rendering?.dispose();
    this.rendering = undefined;
    this.subscriptions.splice(0).forEach((s) => s.dispose());
    this.term?.dispose();
    this.term = undefined;
    this.fitVisible = undefined;
    this.host.replaceChildren();
  }

  dispose() {
    TerminalFrontend.instances.delete(this);
    this.disposed = true;
    this.finishStartupReplay?.();
    this.finishStartupReplay = undefined;
    document.removeEventListener('visibilitychange', this.visibilityChanged);
    this.unregisterValidation?.();
    this.id = undefined;
    this.disposeEmulator();
    // Detaching a frontend must not implicitly kill a backend process.
  }
}
