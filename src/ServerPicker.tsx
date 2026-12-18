import { useEffect, useRef, useState } from 'react';
import { createRoot } from 'react-dom/client';
import { invoke } from './backend';
import { Checkbox } from './components/Checkbox';
import { Button, Dialog, Input } from './components/Controls';
import { t } from './i18n';
import type { Listing } from './sdk/types';

type Props = {
  directory: boolean;
  initial: string;
  home: string;
  finish: (path: string | null) => void;
};

function ServerPicker({ directory, initial, home, finish }: Props) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [path, setPath] = useState(initial);
  const [hidden, setHidden] = useState(false);
  const [listing, setListing] = useState<Listing>();
  const [pages, setPages] = useState<number[]>([0]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');

  async function browse(folder: string, offsets = [0], showHidden = hidden) {
    setBusy(true);
    setError('');
    try {
      const result = await invoke<Listing>('picker_list', {
        folder,
        offset: offsets[offsets.length - 1],
        showHidden,
        directoriesOnly: directory,
      });
      setListing(result);
      setPages(offsets);
      setHidden(showHidden);
      setPath(result.folder);
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  useEffect(() => {
    dialog.current?.showModal();
    void browse(initial);
  }, []);

  const title = directory ? t('Choose a server folder') : t('Choose a server file');
  const current = listing && listing.folder === path && !busy && !error;
  return (
    <Dialog
      className="server-picker"
      ref={dialog}
      aria-label={title}
      onCancel={(event) => {
        event.preventDefault();
        finish(null);
      }}
    >
      <form
        onSubmit={(event) => {
          event.preventDefault();
          if (!busy && path) void browse(path);
        }}
      >
        <h2>{title}</h2>
        <div className="server-picker-row">
          <Button type="button" disabled={busy} onClick={() => void browse(home)}>
            {t('Home folder')}
          </Button>
          <Button
            type="button"
            disabled={busy || !listing?.parent}
            onClick={() => listing?.parent && void browse(listing.parent)}
          >
            {t('Parent folder')}
          </Button>
          <label className="checkbox-field">
            <Checkbox
              disabled={busy}
              checked={hidden}
              onChange={(event) => void browse(listing?.folder ?? path, [0], event.target.checked)}
            />
            {t('Show hidden files')}
          </label>
        </div>
        <div className="server-picker-row">
          <Input
            aria-label={t('Path')}
            value={path}
            disabled={busy}
            onChange={(event) => setPath(event.target.value)}
          />
          <Button disabled={busy || !path}>{t('Go')}</Button>
        </div>
        <div
          className="server-picker-list"
          key={listing?.folder + ':' + pages.length}
          aria-busy={busy}
        >
          {busy ? (
            <p>{t('Loading…')}</p>
          ) : error ? (
            <p role="alert">{error}</p>
          ) : listing?.entries.length ? (
            listing.entries.map((entry) => (
              <Button
                type="button"
                key={entry.path}
                title={entry.path}
                onClick={() => (entry.directory ? void browse(entry.path) : finish(entry.path))}
              >
                <bdi>{entry.name}</bdi>
                {entry.directory && '/'}
              </Button>
            ))
          ) : (
            <p>{directory ? t('No visible subfolders.') : t('No entries in this folder.')}</p>
          )}
        </div>
        <div className="dialog-actions">
          {pages.length > 1 && (
            <Button
              type="button"
              disabled={!current}
              onClick={() => void browse(path, pages.slice(0, -1))}
            >
              {t('Previous page')}
            </Button>
          )}
          {listing?.nextOffset != null && (
            <Button
              type="button"
              disabled={!current}
              onClick={() => void browse(path, [...pages, listing.nextOffset!])}
            >
              {t('Next page')}
            </Button>
          )}
          <Button type="button" onClick={() => finish(null)}>
            {t('Cancel')}
          </Button>
          {directory && (
            <Button type="button" disabled={!current} onClick={() => finish(path)}>
              {t('Select this folder')}
            </Button>
          )}
        </div>
      </form>
    </Dialog>
  );
}

export async function openServerPicker(directory: boolean, initial?: string) {
  const [home] = await invoke<[string, string]>('defaults');
  const host = document.body.appendChild(document.createElement('div'));
  const root = createRoot(host);
  try {
    return await new Promise<string | null>((finish) => {
      root.render(
        <ServerPicker
          directory={directory}
          initial={initial || home}
          home={home}
          finish={finish}
        />,
      );
    });
  } finally {
    host.querySelector('dialog')?.close();
    root.unmount();
    host.remove();
  }
}
