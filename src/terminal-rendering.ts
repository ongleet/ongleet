import type { Terminal } from 'ghostty-web';
import { suppressHiddenRendering } from './render-visibility.ts';

// Compatibility boundary for pinned ghostty-web 0.4.0. Upstream has no API to
// disable its perpetual frame loop. Replace it before open(), retaining its
// own finite scroll/scrollbar animations and synchronous VT parsing.
export function prepareTerminalRendering(
  term: Terminal,
  isVisible: () => boolean,
  replaying: () => boolean = () => false,
) {
  // Parse and acknowledge history even when no frame may be presented.
  // This guard also covers direct Ghostty renders from resize and scroll.
  const visible = () => isVisible() && !replaying();
  const internals = term as unknown as {
    startRenderLoop(): void;
    lastCursorY: number;
    cursorMoveEmitter: { fire(): void };
    scrollbarOpacity: number;
  };
  if (typeof internals.startRenderLoop !== 'function' || !internals.cursorMoveEmitter)
    throw new Error('Unsupported Ghostty rendering API');
  internals.startRenderLoop = () => {};
  let frame: number | undefined;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let lastPaint = -Infinity;
  const outputInterval = 1000 / 30;
  let disposed = false;
  let fullRedraw = false;
  // The keyboard may be up to eight writes ahead of the visible screen.
  // Keep only timestamps. Expiry needs no recurring timer or idle frame.
  const echoes: number[] = [];
  const invalidate = (forceAll = false, immediate = forceAll) => {
    if (disposed) return;
    fullRedraw ||= forceAll;
    if (!visible()) return;
    // Interactions bypass the output delay and share the next animation frame.
    if (immediate && timer !== undefined) {
      clearTimeout(timer);
      timer = undefined;
    }
    if (frame !== undefined || timer !== undefined) return;
    const delay = outputInterval - (performance.now() - lastPaint);
    if (!immediate && delay > 0) {
      timer = setTimeout(() => {
        timer = undefined;
        invalidate();
      }, delay);
      return;
    }
    frame = requestAnimationFrame(() => {
      frame = undefined;
      if (!disposed && visible() && term.wasmTerm) {
        // Preserve upstream dirty-row rendering for output. Selection, hover
        // and visibility changes also need to erase previously painted pixels.
        term.renderer?.render(
          term.wasmTerm,
          fullRedraw,
          term.viewportY,
          term,
          internals.scrollbarOpacity,
        );
        lastPaint = performance.now();
        fullRedraw = false;
      }
    });
  };
  const write = term.write.bind(term);
  term.write = (...args) => {
    write(...args);
    const cursor = term.wasmTerm?.getCursor();
    if (cursor && cursor.y !== internals.lastCursorY) {
      internals.lastCursorY = cursor.y;
      internals.cursorMoveEmitter.fire();
    }
    const now = performance.now();
    while (echoes.length && echoes[0] < now) echoes.shift();
    if (args[0].length > 512) echoes.length = 0;
    invalidate(false, echoes.shift() !== undefined);
  };
  const subscriptions: { dispose(): void }[] = [];
  return {
    invalidate,
    expectEcho() {
      if (!visible() || disposed) return;
      if (echoes.length === 8) echoes.shift();
      echoes.push(performance.now() + 250);
    },
    opened() {
      const renderer = term.renderer;
      if (!renderer) throw new Error('Ghostty renderer unavailable');
      suppressHiddenRendering(renderer, visible);
      const hoverId = renderer.setHoveredHyperlinkId.bind(renderer);
      renderer.setHoveredHyperlinkId = (id) => {
        hoverId(id);
        invalidate(true);
      };
      const hoverRange = renderer.setHoveredLinkRange.bind(renderer);
      renderer.setHoveredLinkRange = (range) => {
        hoverRange(range);
        invalidate(true);
      };
      subscriptions.push(
        term.onSelectionChange(() => invalidate(true)),
        term.onScroll(() => invalidate(true)),
      );
      invalidate(true);
    },
    visibilityChanged() {
      echoes.length = 0;
      if (timer !== undefined) clearTimeout(timer);
      timer = undefined;
      if (frame !== undefined) cancelAnimationFrame(frame);
      frame = undefined;
      invalidate(true);
    },
    dispose() {
      disposed = true;
      if (timer !== undefined) clearTimeout(timer);
      timer = undefined;
      if (frame !== undefined) cancelAnimationFrame(frame);
      subscriptions.forEach((subscription) => subscription.dispose());
    },
  };
}
