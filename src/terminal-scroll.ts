import type { Terminal } from 'ghostty-web';

/** Animate local history only; application mouse reports stay in the mouse adapter. */
export function attachTerminalScroll(term: Terminal, enabled: () => boolean) {
  let frame: number | undefined;
  let target = term.viewportY;
  let previous = term.viewportY;
  let from = previous;
  let started = 0;
  let direction = 0;
  const duration = 120;
  const cancel = () => {
    if (frame !== undefined) cancelAnimationFrame(frame);
    frame = undefined;
  };
  const animate = (now: number) => {
    frame = undefined;
    // Output, keyboard navigation or scrollbar dragging can move the viewport.
    if (!enabled() || term.viewportY !== previous || term.wasmTerm?.isAlternateScreen()) return;
    const progress = Math.min(1, Math.max(0, (now - started) / duration));
    const position = from + (target - from) * (1 - (1 - progress) ** 3);
    term.scrollToLine(position);
    previous = term.viewportY;
    if (progress < 1) frame = requestAnimationFrame(animate);
  };
  term.attachCustomWheelEventHandler((event) => {
    if (!enabled() || term.wasmTerm?.isAlternateScreen() || term.hasMouseTracking()) return true;
    if (!event.deltaY) return true;
    const height = term.renderer?.getMetrics().height ?? 20;
    const delta =
      event.deltaMode === 1
        ? event.deltaY
        : event.deltaMode === 2
          ? event.deltaY * term.rows
          : event.deltaY / height;
    const nextDirection = Math.sign(delta);
    // Accumulate wheel bursts, but reverse immediately rather than finishing old motion.
    if (frame === undefined || term.viewportY !== previous || nextDirection !== direction)
      target = term.viewportY;
    target = Math.max(0, Math.min(term.getScrollbackLength(), target - delta));
    direction = nextDirection;
    from = previous = term.viewportY;
    started = performance.now();
    cancel();
    if (target !== from) frame = requestAnimationFrame(animate);
    return true;
  });
  return {
    dispose() {
      cancel();
      term.attachCustomWheelEventHandler();
    },
  };
}
