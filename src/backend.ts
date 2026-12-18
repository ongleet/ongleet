import { Channel, invoke as nativeInvoke } from '@tauri-apps/api/core';
import { listen as nativeListen } from '@tauri-apps/api/event';

import { open as openDialog } from '@tauri-apps/plugin-dialog';
import { t } from './i18n';

export async function open(options: { directory: boolean; multiple: false; title?: string }) {
  if (await nativeInvoke<boolean>('forwarded_server')) {
    throw new Error(t('The file picker only sees local files. Enter a path on the server.'));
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
export const { invoke, listen, stream } = desktop;
