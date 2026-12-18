import { useEffect, useRef, useState } from 'react';
import { Button, Dialog, Select } from '../../../components/Controls';
import { t } from '../../../i18n';
import { useSdk, type Namespace } from '../../../sdk';
import type { TerminalFrontend } from './frontend';

type Preferences = Record<string, unknown> & { predictiveEcho?: 'adaptive' | 'off' };

export function EchoSetting({
  frontend,
  report,
}: {
  frontend: { current: TerminalFrontend | null };
  report: (error: unknown) => void;
}) {
  const sdk = useSdk();
  const dialog = useRef<HTMLDialogElement>(null);
  const [settings, setSettings] = useState<Namespace<Preferences>>();
  const [saving, setSaving] = useState(false);
  const adaptive = settings?.value.predictiveEcho === 'adaptive';
  useEffect(() => {
    let active = true;
    void sdk.storage
      .read<Preferences>('tab')
      .then((saved) => {
        if (active) setSettings(saved ?? { version: 1, revision: 0, value: {} });
      })
      .catch((error) => {
        if (active) report(error);
      });
    return () => {
      active = false;
    };
  }, [sdk]);

  useEffect(() => {
    frontend.current?.setPredictiveEcho(adaptive);
  }, [adaptive, frontend]);

  async function save(enabled: boolean) {
    if (!settings || saving) return;
    setSaving(true);
    if (!enabled) frontend.current?.setPredictiveEcho(false);
    try {
      const updated = await sdk.storage.replace('tab', settings.revision, settings.version, {
        ...settings.value,
        predictiveEcho: enabled ? ('adaptive' as const) : ('off' as const),
      });
      setSettings(updated);
      frontend.current?.focus();
    } catch (error) {
      // Fail closed, even if a preference write fails.
      setSettings({ ...settings, value: { ...settings.value, predictiveEcho: 'off' } });
      report(error);
    } finally {
      setSaving(false);
    }
  }

  return (
    <>
      <label className="terminal-echo-setting">
        {t('Predictive echo')}
        <Select
          disabled={!settings || saving}
          value={adaptive ? 'adaptive' : 'off'}
          onChange={(event) => {
            if (event.target.value === 'adaptive') dialog.current?.showModal();
            else void save(false);
          }}
        >
          <option value="off">{t('Off')}</option>
          <option value="adaptive">{t('Adaptive')}</option>
        </Select>
      </label>
      <Dialog ref={dialog} aria-label={t('Enable predictive echo?')}>
        <form method="dialog">
          <h2>{t('Enable predictive echo?')}</h2>
          <p>
            {t(
              'When responses are slow, this tab can show typed characters before the program confirms them.',
            )}
          </p>
          <p>
            {t(
              'Some programs can hide input without warning. Predictive echo may briefly reveal passwords or other secrets. Leave it off for confidential input.',
            )}
          </p>
          <div className="dialog-actions">
            <Button type="submit">{t('Cancel')}</Button>
            <Button
              type="button"
              className="primary"
              onClick={() => {
                dialog.current?.close();
                void save(true);
              }}
            >
              {t('Enable for this tab')}
            </Button>
          </div>
        </form>
      </Dialog>
    </>
  );
}
