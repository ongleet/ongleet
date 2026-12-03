import { useEffect, useRef, useState } from 'react';
import { invoke, isTauri } from '@tauri-apps/api/core';
import { listen } from '@tauri-apps/api/event';
import { setRenderDiagnosticsEnabled } from './render-diagnostics';

/** Synchronize native and render diagnostics without remounting plugin content. */
export function useDiagnostics(report: (error: unknown) => void) {
  const [enabled, setEnabled] = useState<boolean>();
  const changing = useRef(false);
  useEffect(() => {
    if (!isTauri()) return;
    let active = true;
    let revision = 0;
    const apply = (value: boolean) => {
      if (!active) return;
      setEnabled(value);
      setRenderDiagnosticsEnabled(value);
    };
    const subscription = listen<boolean>('diagnostics-changed', ({ payload }) => {
      revision++;
      apply(payload);
    });
    void subscription
      .then(async () => {
        const current = revision;
        const value = await invoke<boolean>('diagnostics_enabled');
        if (current === revision) apply(value);
      })
      .catch(report);
    return () => {
      active = false;
      setRenderDiagnosticsEnabled(false);
      void subscription.then((off) => off()).catch(report);
    };
  }, []);
  async function toggle() {
    if (changing.current || enabled === undefined) return;
    changing.current = true;
    try {
      const value = await invoke<boolean>('set_diagnostics', { value: !enabled });
      setEnabled(value);
      setRenderDiagnosticsEnabled(value);
    } catch (error) {
      report(error);
    } finally {
      changing.current = false;
    }
  }
  return { enabled, toggle };
}
