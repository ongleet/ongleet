import { SdkError } from '../../../sdk';

/** Encoding depends on terminal modes owned by the live Ghostty emulator. */
export interface KeyModes {
  /** DEC mode 1: cursor keys send SS3 instead of CSI when unmodified. */
  applicationCursor: boolean;
}

export const MAX_KEYS = 32;

const ESC = '\x1b';
const CSI = `${ESC}[`;
const SS3 = `${ESC}O`;

// Final byte of cursor-style keys; SS3 applies only without modifiers.
const CURSOR: Record<string, string> = {
  up: 'A',
  down: 'B',
  right: 'C',
  left: 'D',
  home: 'H',
  end: 'F',
};
const FUNCTION_SS3: Record<string, string> = { f1: 'P', f2: 'Q', f3: 'R', f4: 'S' };
// Numeric parameters of tilde-terminated keys.
const TILDE: Record<string, number> = {
  insert: 2,
  delete: 3,
  pageup: 5,
  pagedown: 6,
  f5: 15,
  f6: 17,
  f7: 18,
  f8: 19,
  f9: 20,
  f10: 21,
  f11: 23,
  f12: 24,
};
const ALIASES: Record<string, string> = {
  return: 'enter',
  esc: 'escape',
  del: 'delete',
  ins: 'insert',
  pgup: 'pageup',
  pgdn: 'pagedown',
  bs: 'backspace',
  arrowup: 'up',
  arrowdown: 'down',
  arrowleft: 'left',
  arrowright: 'right',
};
const MODIFIERS: Record<string, 'ctrl' | 'alt' | 'shift'> = {
  ctrl: 'ctrl',
  control: 'ctrl',
  alt: 'alt',
  meta: 'alt',
  option: 'alt',
  shift: 'shift',
};

function invalid(name: string, reason: string): never {
  throw new SdkError('invalid_arguments', `Invalid key "${name}": ${reason}`);
}

function control(char: string, name: string) {
  const lower = char.toLowerCase();
  if (lower >= 'a' && lower <= 'z') return String.fromCharCode(lower.charCodeAt(0) & 0x1f);
  const special: Record<string, string> = {
    '@': '\x00',
    ' ': '\x00',
    '2': '\x00',
    '[': ESC,
    '\\': '\x1c',
    ']': '\x1d',
    '^': '\x1e',
    '6': '\x1e',
    _: '\x1f',
    '-': '\x1f',
    '?': '\x7f',
  };
  return special[char] ?? invalid(name, 'Ctrl supports letters and @ [ \\ ] ^ _ ?');
}

/**
 * Encode one named key such as `enter`, `ctrl+c`, `alt+left`, `shift+tab` or
 * a single literal character, using xterm legacy sequences.
 */
export function encodeKey(name: string, modes: KeyModes): string {
  if (typeof name !== 'string' || !name || name.length > 32)
    invalid(String(name), 'expected 1 to 32 characters');
  if ([...name].length === 1) {
    if (/\p{Cc}/u.test(name)) invalid(name, 'control characters need a key name');
    return name;
  }
  const parts = name.split('+');
  // A trailing '+' names the plus key itself, as in "ctrl++".
  if (parts.at(-1) === '' && parts.at(-2) === '') parts.splice(-2, 2, '+');
  const base = parts.pop()!;
  const held = new Set<'ctrl' | 'alt' | 'shift'>();
  for (const part of parts) {
    const modifier = MODIFIERS[part.toLowerCase()];
    if (!modifier) invalid(name, `unknown modifier "${part}"`);
    if (held.has(modifier)) invalid(name, 'duplicate modifier');
    held.add(modifier);
  }
  const ctrl = held.has('ctrl');
  const alt = held.has('alt');
  const shift = held.has('shift');
  const parameter = 1 + (shift ? 1 : 0) + (alt ? 2 : 0) + (ctrl ? 4 : 0);
  if ([...base].length === 1) {
    if (!base.trim() && base !== ' ') invalid(name, 'unsupported character');
    let text = shift && !ctrl ? base.toUpperCase() : base;
    if (ctrl) text = control(base, name);
    return alt ? ESC + text : text;
  }
  const key = ALIASES[base.toLowerCase()] ?? base.toLowerCase();
  if (key in CURSOR) {
    if (parameter > 1) return `${CSI}1;${parameter}${CURSOR[key]}`;
    return (modes.applicationCursor ? SS3 : CSI) + CURSOR[key];
  }
  if (key in FUNCTION_SS3)
    return parameter > 1 ? `${CSI}1;${parameter}${FUNCTION_SS3[key]}` : SS3 + FUNCTION_SS3[key];
  if (key in TILDE)
    return parameter > 1 ? `${CSI}${TILDE[key]};${parameter}~` : `${CSI}${TILDE[key]}~`;
  if (key === 'tab' && shift && !ctrl) return (alt ? ESC : '') + `${CSI}Z`;
  if (key === 'backtab' && held.size === 0) return `${CSI}Z`;
  const simple: Record<string, string> = {
    enter: '\r',
    tab: '\t',
    escape: ESC,
    backspace: '\x7f',
    space: ' ',
  };
  if (!(key in simple)) invalid(name, 'unknown key');
  if (shift || (ctrl && key !== 'space' && key !== 'backspace'))
    invalid(name, 'unsupported modifier for this key');
  let text = simple[key];
  if (ctrl) text = key === 'space' ? '\x00' : '\x08';
  return alt ? ESC + text : text;
}

/** Validate every key before any byte is written. */
export function encodeKeys(names: unknown, modes: KeyModes): string[] {
  if (!Array.isArray(names) || names.length === 0 || names.length > MAX_KEYS)
    throw new SdkError('invalid_arguments', `Supply 1 to ${MAX_KEYS} key names`);
  return names.map((name) => encodeKey(name as string, modes));
}
