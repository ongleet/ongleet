import { useEffect, useRef, useState } from 'react';
import { Button, Dialog, Input } from './components/Controls';
import { t } from './i18n';
import type { PluginTab } from './plugins/types';

export function TabRename({
  tab,
  save,
  dismiss,
}: {
  tab: PluginTab;
  save: (name: string) => Promise<boolean>;
  dismiss: () => void;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [name, setName] = useState(tab.name);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  useEffect(() => {
    dialog.current?.showModal();
  }, []);
  return (
    <Dialog
      ref={dialog}
      aria-label={t('Rename tab')}
      onCancel={(event) => {
        event.preventDefault();
        if (!busy) dismiss();
      }}
    >
      <h2>{t('Rename tab')}</h2>
      <p className="muted">{t('This title is also used in the agent list.')}</p>
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (busy || !name.trim()) return;
          setBusy(true);
          setError('');
          void (async () => {
            try {
              if (await save(name.trim())) dismiss();
              else setError(t('Unable to rename tab. See the application error for details.'));
            } catch (error) {
              setError(String(error));
            } finally {
              setBusy(false);
            }
          })();
        }}
      >
        <label>
          {t('Name')}
          <Input
            autoFocus
            required
            value={name}
            disabled={busy}
            onFocus={(event) => event.currentTarget.select()}
            onChange={(event) => setName(event.target.value)}
          />
        </label>
        {error && (
          <p className="error" role="alert">
            {error}
          </p>
        )}
        <div className="dialog-actions">
          <Button type="button" disabled={busy} onClick={dismiss}>
            {t('Cancel')}
          </Button>
          <Button disabled={busy || !name.trim()}>{t('Rename tab')}</Button>
        </div>
      </form>
    </Dialog>
  );
}
