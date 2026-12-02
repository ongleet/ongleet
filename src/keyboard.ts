/** Keep plain plugin shortcuts out of editors and native interactive controls. */
export function isTypingTarget(target: EventTarget | null) {
  return (
    target instanceof Element &&
    !!target.closest(
      'input, textarea, select, [contenteditable]:not([contenteditable="false"]), .cm-editor, .terminal',
    )
  );
}

/** Cycle in visual order, including a predictable first selection when none exists. */
export function adjacent<T>(items: T[], index: number, direction: number): T | undefined {
  if (!items.length) return undefined;
  return items[
    index < 0
      ? direction > 0
        ? 0
        : items.length - 1
      : (index + direction + items.length) % items.length
  ];
}
