import { web } from './web';
import { isTauri } from '@tauri-apps/api/core';
import { Channel, invoke as nativeInvoke } from '@tauri-apps/api/core';
import { listen as nativeListen } from '@tauri-apps/api/event';

import { open as openDialog } from '@tauri-apps/plugin-dialog';

export async function open(options: {
  directory: boolean;
  multiple: false;
  title?: string;
  defaultPath?: string;
}) {
  if (!isTauri() || (await nativeInvoke<boolean>('forwarded_server'))) {
    const { openServerPicker } = await import('./ServerPicker');
    return openServerPicker(options.directory, options.defaultPath);
  }
  return openDialog(options);
}

export interface OutputStream<T> {
  onmessage: (value: T) => void;
}
export interface Backend {
  invoke<T>(command: string, args?: Record<string, unknown>): Promise<T>;
  listen<T>(event: string, handler: (event: { payload: T }) => void): Promise<() => void>;
  stream<T>(): OutputStream<T>;
}

const desktop: Backend = {
  invoke: nativeInvoke,
  listen: nativeListen,
  stream: <T>() => new Channel<T>(),
};
export const { invoke, listen, stream } = isTauri() ? desktop : web;

import * as clipboard from '@tauri-apps/plugin-clipboard-manager';
export const browser = !isTauri();
export const readText = browser ? () => navigator.clipboard.readText() : clipboard.readText;
export const writeText = browser
  ? (text: string) => navigator.clipboard.writeText(text)
  : clipboard.writeText;
