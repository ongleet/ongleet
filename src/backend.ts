import { Channel, invoke as nativeInvoke } from '@tauri-apps/api/core';
import { listen as nativeListen } from '@tauri-apps/api/event';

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
