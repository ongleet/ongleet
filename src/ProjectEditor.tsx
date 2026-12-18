import { open, invoke } from './backend';
import { usePluginCatalog } from './plugins';
import { AppearanceSettings } from './AppearanceSettings';
import {
  applyApplicationAppearance,
  currentApplicationAppearance,
  defaultApplicationAppearance,
  type ApplicationAppearance,
} from './application-settings';
import { t } from './i18n';
import {
  Button,
  Dialog,
  Input,
  Select,
  Tab,
  TabList,
  TabPanel,
  Textarea,
} from './components/Controls';
import { useEffect, useRef, useState } from 'react';
import type { Project } from './main';
import { plugins, actionEditor } from './plugins';

type Action = { id: string; name: string; kind: string; configVersion: number; config: unknown };
type Draft = {
  id: string;
  name: string;
  kind: string;
  configVersion: number;
  pluginConfig: string;
};
type Settings = {
  env: Record<string, string>;
  actions: Action[];
  appearance?: ApplicationAppearance | null;
  hooks?: { beforeArchive?: string; beforeDelete?: string };
};
type EnvRow = { id: string; name: string; value: string };
const envRows = (env: Record<string, string>): EnvRow[] =>
  Object.entries(env).map(([name, value], index) => ({ id: `env-${index}`, name, value }));
type View = 'general' | 'actions' | 'appearance' | 'yaml';
const drafts = (actions: Action[]): Draft[] =>
  actions.map((action) => ({
    id: action.id,
    name: action.name,
    kind: action.kind,
    configVersion: action.configVersion,
    pluginConfig:
      actionEditor(action.kind)?.toDraft(action.config) ?? JSON.stringify(action.config),
  }));
function actionsFrom(draft: Draft[]): Action[] {
  return draft.map((action) => ({
    id: action.id,
    name: action.name,
    kind: action.kind,
    configVersion: action.configVersion,
    config:
      actionEditor(action.kind)?.fromDraft(action.pluginConfig) ?? JSON.parse(action.pluginConfig),
  }));
}

export function ProjectEditor({
  project,
  defaults = false,
  initialView = 'general',
  initialDirectory,
  save,
  dismiss,
  externalError,
}: {
  project?: Project;
  defaults?: boolean;
  initialView?: View;
  initialDirectory: string;
  save: (name: string, rootDirectory: string) => Promise<boolean>;
  dismiss: () => void;
  externalError: string;
}) {
  usePluginCatalog();
  const dialog = useRef<HTMLDialogElement>(null);
  const [name, setName] = useState(project?.name ?? '');
  const [directory, setDirectory] = useState(project?.rootDirectory ?? initialDirectory);
  const [configPath, setConfigPath] = useState('');
  const [view, setView] = useState<View>(defaults ? 'actions' : initialView);
  const [draft, setDraft] = useState<Draft[]>([]);
  const [yaml, setYaml] = useState('');
  const [appearanceDraft, setAppearanceDraft] = useState(currentApplicationAppearance);
  const views: View[] = defaults
    ? ['actions', 'appearance', 'yaml']
    : ['general', 'actions', 'yaml'];
  const [hooks, setHooks] = useState<NonNullable<Settings['hooks']>>({});
  const [commonEnv, setCommonEnv] = useState<EnvRow[]>([]);
  const [loaded, setLoaded] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState('');
  const [notice, setNotice] = useState('');
  const [dirty, setDirty] = useState(false);
  useEffect(() => {
    dialog.current?.showModal();
    let disposed = false;
    if (project || defaults) {
      void invoke<string>(defaults ? 'default_config' : 'project_config', { id: project?.id })
        .then((value) => {
          if (!disposed) setConfigPath(value);
        })
        .catch(() => {});
      void invoke<string>(defaults ? 'default_actions' : 'project_actions', { id: project?.id })
        .then(async (text) => {
          if (disposed) return;
          setYaml(text);
          setLoaded(true);
          try {
            const settings = await invoke<Settings>('parse_actions', { yaml: text });
            if (!disposed) {
              setDraft(drafts(settings.actions));
              setCommonEnv(envRows(settings.env));
              setHooks(settings.hooks ?? {});
              if (defaults)
                setAppearanceDraft(settings.appearance ?? currentApplicationAppearance());
            }
          } catch (error) {
            if (!disposed) {
              setView('yaml');
              setError(String(error));
            }
          }
        })
        .catch((error) => {
          if (!disposed) setError(String(error));
        });
    }
    return () => {
      disposed = true;
    };
  }, [project?.id, defaults]);

  function settingsFromForm(): Settings {
    const names = new Set<string>();
    for (const row of commonEnv) {
      if (!row.name || names.has(row.name))
        throw new Error(t('Common environment variables require unique, nonempty names.'));
      names.add(row.name);
    }
    return {
      env: Object.fromEntries(commonEnv.map((row) => [row.name, row.value])),
      actions: actionsFrom(draft),
      hooks,
      ...(defaults ? { appearance: appearanceDraft } : {}),
    };
  }
  function editEnv(id: string, changes: Partial<EnvRow>) {
    setCommonEnv((current) => current.map((row) => (row.id === id ? { ...row, ...changes } : row)));
    setDirty(true);
    setNotice('');
  }
  async function switchView(next: View) {
    if (next === view || busy) return;
    setBusy(true);
    setError('');
    setNotice('');
    try {
      if (view === 'actions' || view === 'appearance')
        setYaml(await invoke<string>('format_actions', { config: settingsFromForm() }));
      if (view === 'yaml' && next !== 'yaml') {
        const settings = await invoke<Settings>('parse_actions', { yaml });
        setDraft(drafts(settings.actions));
        setCommonEnv(envRows(settings.env));
        setHooks(settings.hooks ?? {});
        if (defaults)
          setAppearanceDraft(settings.appearance ?? { ...defaultApplicationAppearance });
      }
      setView(next);
    } catch (error) {
      setError(String(error));
    } finally {
      setBusy(false);
    }
  }
  async function saveSettings() {
    if (!project && !defaults) return;
    setBusy(true);
    setError('');
    setNotice('');
    try {
      const text =
        view !== 'yaml'
          ? await invoke<string>('format_actions', { config: settingsFromForm() })
          : yaml;
      const settings = await invoke<Settings>('parse_actions', { yaml: text });
      await invoke(defaults ? 'save_default_actions' : 'save_project_actions', {
        id: project?.id,
        yaml: text,
      });
      if (defaults) {
        const value = settings.appearance ?? { ...defaultApplicationAppearance };
        setAppearanceDraft(value);
        applyApplicationAppearance(value);
      }
      setYaml(text);
      setDirty(false);
      setNotice(
        defaults
          ? t('Configuration saved.')
          : 'Actions saved. New launches will use these settings.',
      );
    } catch (error) {
      setError(String(error));
    } finally {
      setBusy(false);
    }
  }
  function patch(id: string, changes: Partial<Draft>) {
    setDraft((current) =>
      current.map((action) => (action.id === id ? { ...action, ...changes } : action)),
    );
    setDirty(true);
    setNotice('');
  }
  function move(index: number, offset: number) {
    setDraft((current) => {
      const next = [...current];
      const [action] = next.splice(index, 1);
      next.splice(index + offset, 0, action);
      return next;
    });
    setDirty(true);
    setNotice('');
  }
  function close() {
    if (!busy) dismiss();
  }
  return (
    <Dialog
      ref={dialog}
      className="project-editor"
      aria-label={defaults ? t('Application settings') : t('Project editor')}
      onCancel={(event) => {
        event.preventDefault();
        close();
      }}
    >
      <div className="project-editor-header">
        <h2>
          {defaults ? t('Application settings') : project ? t('Edit project') : t('New project')}
        </h2>
        <Button
          type="button"
          className="project-editor-close"
          aria-label={t('Close settings')}
          title={t('Close settings')}
          disabled={busy}
          onClick={close}
        >
          <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
            <path d="m4 4 8 8M12 4l-8 8" fill="none" stroke="currentColor" strokeWidth="1.5" />
          </svg>
        </Button>
      </div>
      {defaults && (
        <p className="muted">
          {t(
            'Copied to projects when their actions are first initialized. Existing project settings stay unchanged.',
          )}
        </p>
      )}
      {defaults && configPath && <p className="muted">{configPath}</p>}
      {(project || defaults) && (
        <TabList
          aria-label={t('Project settings')}
          className="settings-tabs"
          onKeyDown={(event) => {
            const index = views.indexOf(view);
            const next =
              event.key === 'ArrowRight'
                ? (index + 1) % views.length
                : event.key === 'ArrowLeft'
                  ? (index + views.length - 1) % views.length
                  : event.key === 'Home'
                    ? 0
                    : event.key === 'End'
                      ? views.length - 1
                      : null;
            if (next !== null && !busy) {
              event.preventDefault();
              void switchView(views[next]);
              document.getElementById(`settings-${views[next]}`)?.focus();
            }
          }}
        >
          {views.map((item) => (
            <Tab
              key={item}
              id={`settings-${item}`}
              type="button"
              aria-selected={view === item}
              aria-controls={`settings-panel-${item}`}
              tabIndex={view === item ? 0 : -1}
              disabled={busy || (item !== 'general' && !loaded)}
              onClick={() => void switchView(item)}
            >
              {item === 'general'
                ? t('General')
                : item === 'actions'
                  ? t('Actions')
                  : item === 'appearance'
                    ? t('Appearance')
                    : t('YAML')}
            </Tab>
          ))}
        </TabList>
      )}
      <TabPanel
        id="settings-panel-general"
        aria-labelledby="settings-general"
        hidden={view !== 'general'}
      >
        <form
          onSubmit={(event) => {
            event.preventDefault();
            setBusy(true);
            void save(name, directory)
              .then((saved) => {
                if (saved) {
                  if (dirty)
                    setNotice('Project saved. Save your action changes in Actions or YAML.');
                  else dismiss();
                }
              })
              .finally(() => setBusy(false));
          }}
        >
          <label>
            {t('Name')}
            <Input
              required
              autoFocus
              value={name}
              disabled={busy}
              onChange={(event) => setName(event.target.value)}
            />
          </label>
          <label>
            {t('Root directory')}
            <Input
              required
              value={directory}
              disabled={busy}
              onChange={(event) => setDirectory(event.target.value)}
            />
          </label>
          <Button
            type="button"
            disabled={busy}
            onClick={() => {
              setBusy(true);
              void open({
                directory: true,
                multiple: false,
                defaultPath: directory,
                title: 'Choose project root',
              })
                .then((path) => {
                  if (typeof path === 'string') setDirectory(path);
                })
                .catch((error) => setError(String(error)))
                .finally(() => setBusy(false));
            }}
          >
            {t('Choose directory…')}
          </Button>
          <p className="muted">
            {t(
              'The root is the default directory for new sessions. Existing paths stay unchanged.',
            )}
          </p>
          {configPath && (
            <label>
              {t('Actions file')}
              <Input
                readOnly
                value={configPath}
                onFocus={(event) => event.currentTarget.select()}
              />
            </label>
          )}
          {!project && (
            <p className="muted">{t('Save this project first to customize its actions.')}</p>
          )}
          <div className="dialog-actions">
            <Button type="button" disabled={busy} onClick={close}>
              {t('Cancel')}
            </Button>
            <Button disabled={busy || !name.trim() || !directory}>{t('Save project')}</Button>
          </div>
        </form>
      </TabPanel>
      <TabPanel
        id="settings-panel-actions"
        aria-labelledby="settings-actions"
        hidden={view !== 'actions'}
        className="action-form"
      >
        <p className="muted">
          {t(
            'The first terminal action starts automatically in new sessions. External commands open applications without a tab.',
          )}
        </p>
        <section className="common-env" aria-label={t('Common environment variables')}>
          <h3>{t('Common environment variables')}</h3>
          <p className="muted">
            {t(
              'Shared by all actions. Action-specific overrides take precedence. Changes apply to future launches.',
            )}
          </p>
          {commonEnv.map((row) => (
            <div className="env-row" key={row.id}>
              <label>
                {t('Name')}
                <Input
                  aria-label={t('Common variable name')}
                  disabled={busy}
                  value={row.name}
                  onChange={(event) => editEnv(row.id, { name: event.target.value })}
                />
              </label>
              <label>
                {t('Value')}
                <Input
                  aria-label={t('Common variable value')}
                  disabled={busy}
                  value={row.value}
                  onChange={(event) => editEnv(row.id, { value: event.target.value })}
                />
              </label>
              <Button
                type="button"
                disabled={busy}
                onClick={() => {
                  setCommonEnv((current) => current.filter((item) => item.id !== row.id));
                  setDirty(true);
                  setNotice('');
                }}
              >
                {t('Remove variable')}
              </Button>
            </div>
          ))}
          <Button
            type="button"
            disabled={busy}
            onClick={() => {
              setCommonEnv((current) => [
                ...current,
                {
                  id: `env-${crypto.getRandomValues(new Uint32Array(2)).join('-')}`,
                  name: '',
                  value: '',
                },
              ]);
              setDirty(true);
              setNotice('');
            }}
          >
            {t('Add variable')}
          </Button>
        </section>
        <section className="common-env" aria-label={t('Session hooks')}>
          <h3>{t('Session hooks')}</h3>
          <p className="muted">
            {t(
              'Scripts run in the session directory before the operation. Failure cancels it. Maximum duration: 20 seconds.',
            )}
          </p>
          {(['beforeArchive', 'beforeDelete'] as const).map((event) => (
            <label key={event}>
              {event === 'beforeArchive'
                ? t('Before session archive')
                : t('Before permanent session deletion')}
              <Textarea
                value={hooks[event] ?? ''}
                disabled={busy}
                spellCheck={false}
                onChange={(e) => {
                  setHooks((current) => ({
                    ...current,
                    [event]: e.target.value.trim() ? e.target.value : undefined,
                  }));
                  setDirty(true);
                  setNotice('');
                }}
              />
            </label>
          ))}
        </section>
        <div className="action-grid">
          {draft.map((action, index) => (
            <fieldset key={action.id} disabled={busy}>
              <legend>
                {index + 1}. {action.name || t('New action')}
              </legend>
              <label>
                {t('Name')}
                <Input
                  aria-label={t('Action name')}
                  value={action.name}
                  onChange={(event) => patch(action.id, { name: event.target.value })}
                />
              </label>
              <label>
                {t('Action type')}
                <Select
                  aria-label={t('Action type')}
                  value={action.kind}
                  onChange={(event) =>
                    patch(action.id, {
                      kind: event.target.value,
                      configVersion: 1,
                      pluginConfig: actionEditor(event.target.value)!.toDraft(
                        event.target.value === 'terminal' || event.target.value === 'command'
                          ? { executable: 'bash' }
                          : {},
                      ),
                    })
                  }
                >
                  {plugins.map((plugin) => (
                    <option key={plugin.id} value={plugin.id}>
                      {t(plugin.label)}
                      {t(' tab')}
                    </option>
                  ))}
                  <option value="command">{t('External command')}</option>
                </Select>
              </label>
              {action.kind === 'command' && (
                <p className="muted">
                  {t('Runs independently of session tabs. Arguments and directory support')}{' '}
                  {'{{session.path}}'}, {'{{session.name}}'}
                  {t(' and ')}
                  {'{{project.path}}'}
                  {t(
                    '. Output is discarded. Use SESSION_PATH and PROJECT_PATH environment variables in shell-command mode.',
                  )}
                </p>
              )}
              {(() => {
                const Editor = actionEditor(action.kind)?.ConfigurationEditor;
                return Editor ? (
                  <Editor
                    value={action.pluginConfig}
                    onChange={(pluginConfig) => patch(action.id, { pluginConfig })}
                  />
                ) : (
                  <p>
                    {t('Plugin unavailable: ')}
                    {action.kind}
                  </p>
                );
              })()}
              <div className="action-controls">
                <Button type="button" disabled={index === 0} onClick={() => move(index, -1)}>
                  {t('Move earlier')}
                </Button>
                <Button
                  type="button"
                  disabled={index === draft.length - 1}
                  onClick={() => move(index, 1)}
                >
                  {t('Move later')}
                </Button>
                <Button
                  type="button"
                  disabled={draft.length <= 1}
                  onClick={() => {
                    setDraft((current) => current.filter((item) => item.id !== action.id));
                    setDirty(true);
                    setNotice('');
                  }}
                >
                  {t('Remove action')}
                </Button>
              </div>
            </fieldset>
          ))}
        </div>
        <Button
          type="button"
          disabled={busy || draft.length >= 100}
          onClick={() => {
            setDraft((current) => [
              ...current,
              {
                id: `action-${crypto.getRandomValues(new Uint32Array(2)).join('-')}`,
                name: 'New action',
                kind: 'terminal',
                configVersion: 1,
                pluginConfig: actionEditor('terminal')!.toDraft({ executable: 'bash' }),
              },
            ]);
            setDirty(true);
            setNotice('');
          }}
        >
          {t('Add action')}
        </Button>
      </TabPanel>
      {defaults && (
        <TabPanel
          id="settings-panel-appearance"
          aria-labelledby="settings-appearance"
          hidden={view !== 'appearance'}
        >
          <AppearanceSettings
            value={appearanceDraft}
            disabled={busy || !loaded}
            onChange={(value) => {
              setAppearanceDraft(value);
              setDirty(true);
              setNotice('');
            }}
          />
        </TabPanel>
      )}
      <TabPanel
        id="settings-panel-yaml"
        aria-labelledby="settings-yaml"
        hidden={view !== 'yaml'}
        className="action-yaml"
      >
        <label htmlFor="project-actions-yaml">
          {defaults ? t('Configuration (YAML)') : t('Actions (YAML)')}
        </label>
        <Textarea
          id="project-actions-yaml"
          spellCheck={false}
          maxLength={65536}
          value={yaml}
          disabled={busy || !loaded}
          onChange={(event) => {
            setYaml(event.target.value);
            setDirty(true);
            setNotice('');
          }}
        />
        <p className="muted">
          {t('Use the actions list. The first terminal entry is the default for new sessions.')}
        </p>
      </TabPanel>
      {(error || externalError) && (
        <p role="alert" className="error">
          {error || externalError}
        </p>
      )}
      {notice && <p role="status">{notice}</p>}
      {dirty && (
        <p className="muted">
          {defaults ? t('Unsaved configuration changes') : t('Unsaved action changes')}
        </p>
      )}
      {view !== 'general' && (
        <div className="dialog-actions settings-footer">
          <Button type="button" disabled={busy} onClick={close}>
            {t('Close')}
          </Button>
          <Button
            type="button"
            disabled={busy || !loaded || !dirty}
            onClick={() => void saveSettings()}
          >
            {defaults ? t('Save configuration') : t('Save actions')}
          </Button>
        </div>
      )}
    </Dialog>
  );
}
