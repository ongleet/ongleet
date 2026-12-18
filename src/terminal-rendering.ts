import type { Terminal } from 'ghostty-web';
import { suppressHiddenRendering } from './render-visibility.ts';

// Compatibility boundary for pinned ghostty-web 0.4.0. Upstream has no API to
// disable its perpetual frame loop. Replace it before open(), retaining its
// own finite scroll/scrollbar animations and synchronous VT parsing.
export function prepareTerminalRendering(term: Terminal, visible: () => boolean) {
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
  let echoDeadline = -Infinity;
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
    // Give the first small response to a keystroke the next frame, keeping
    // dirty-row rendering and the normal cap for sustained output.
    const echo = args[0].length <= 512 && performance.now() <= echoDeadline;
    echoDeadline = -Infinity;
    invalidate(false, echo);
  };
  const subscriptions: { dispose(): void }[] = [];
  return {
    invalidate,
    expectEcho() {
      echoDeadline = performance.now() + 250;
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
