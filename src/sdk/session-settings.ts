import { useCallback, useEffect, useRef, useState } from 'react';
import type { PluginSdk } from './index';
import type { Namespace } from './types';
import { createRefreshQueue } from './refresh-queue';

/** Settings belong to the calling plugin type and session, independently of tab data. */
export function useSessionSettings<T extends object>(sdk: PluginSdk, defaults: T) {
  const [saved, setSaved] = useState<Namespace<Partial<T>> | null>(null);
  const [global, setGlobal] = useState<Namespace<Partial<T>> | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState('');
  const generation = useRef(0);
  useEffect(() => {
    let active = true;
    let readGeneration = 0;
    let unsubscribe: (() => void) | undefined;
    const refresh = createRefreshQueue(
      async () => {
        const current = (readGeneration = ++generation.current);
        return { ...(await sdk.storage.readSettings<Partial<T>>()), current };
      },
      ({ settings, globalSettings, current }) => {
        if (active && current === generation.current) {
          setSaved(settings);
          setGlobal(globalSettings);
          setError('');
          setLoading(false);
        }
      },
      (error) => {
        if (active && readGeneration === generation.current) {
          setError(String(error));
          setLoading(false);
        }
      },
    );
    void sdk.storage
      .subscribe(refresh.schedule, { settingsOnly: true })
      .then((stop) => {
        if (active) {
          unsubscribe = stop;
          void refresh.refresh();
        } else stop();
      })
      .catch((error) => {
        if (active) {
          setError(String(error));
          setLoading(false);
        }
      });
    return () => {
      active = false;
      ++generation.current;
      refresh.dispose();
      unsubscribe?.();
    };
  }, [sdk]);
  const patch = useCallback(
    async (
      changes: Partial<T>,
      scope: 'settings' | 'globalSettings' = 'settings',
      reset = false,
    ) => {
      const current = await sdk.storage.read<Partial<T>>(scope);
      const next = await sdk.storage.replace<Partial<T>>(
        scope,
        current?.revision ?? 0,
        1,
        reset
          ? changes
          : ({
              ...current?.value,
              ...changes,
            } as T),
      );
      ++generation.current;
      if (scope === 'globalSettings') setGlobal(next);
      else setSaved(next);
      setError('');
    },
    [sdk],
  );
  return {
    value: { ...defaults, ...global?.value, ...saved?.value },
    globalValue: { ...defaults, ...global?.value },
    overrides: saved?.value ?? {},
    loading,
    error,
    patch,
  };
}
