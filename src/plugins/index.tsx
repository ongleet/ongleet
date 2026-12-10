import { agentQueues, attachAgentQueues } from '../components/agent-queue-service';
import { t } from '../i18n';
import { Button, Dialog, Select, TabPanel } from '../components/Controls';
import { listen } from '@tauri-apps/api/event';
import { invoke, convertFileSrc } from '@tauri-apps/api/core';
import * as React from 'react';
import * as publicSdk from '../sdk';
import {
  Component,
  useEffect,
  useState,
  useSyncExternalStore,
  type ComponentType,
  type ReactNode,
} from 'react';
import { createSdk } from '../sdk/transport';
import { SdkContext, type PluginSdk } from '../sdk';
import type { PluginContentProps } from './types';
import {
  CommandConfigurationEditor,
  launchDraft,
  launchConfig,
} from './terminal/src/ConfigurationEditor';

export type ConfigurationEditorProps = { value: string; onChange: (value: string) => void };
export type TabPlugin = {
  id: string;
  label: string;
  icon: string;
  capabilities?: string[];
  configVersion: number;
  // Attach before first visibility when the plugin owns background work.
  background?: boolean;
  // React attachment/cleanup effects and the visibility prop form the content lifecycle.
  Content: ComponentType<PluginContentProps>;
  ConfigurationEditor: ComponentType<ConfigurationEditorProps>;
  toDraft: (config: unknown) => string;
  fromDraft: (draft: string) => unknown;
  contentConfiguration?: boolean;
  SessionConfiguration?: ComponentType<{ sessionId: number; scope: 'settings' | 'globalSettings' }>;
  beforeQuit?: () => Promise<void>;
};
const manifests = import.meta.glob<{
  default: {
    id: string;
    label: string;
    icon: string;
    configVersion: number;
    sdkVersion: number;
    entrypoint: string;
  };
}>('./*/manifest.json', { eager: true });
const entrypoints = import.meta.glob<{
  default: Omit<TabPlugin, 'id' | 'label' | 'icon' | 'configVersion'>;
}>('./*/src/entrypoint.tsx', { eager: true });
const icons = import.meta.glob('./*/assets/icon.svg', {
  eager: true,
  query: '?url',
  import: 'default',
});
export const plugins: TabPlugin[] = Object.entries(manifests).flatMap(
  ([path, { default: manifest }]) => {
    const entrypoint = entrypoints[path.replace('manifest.json', manifest.entrypoint)];
    const icon = icons[path.replace('manifest.json', manifest.icon)];
    if (typeof icon !== 'string') throw new Error(`Missing icon for plugin ${manifest.id}`);
    return manifest.sdkVersion === 1 && entrypoint
      ? [{ ...entrypoint.default, ...manifest, icon }]
      : [];
  },
);
type InstalledPackage = {
  manifest: {
    id: string;
    label: string;
    configVersion: number;
    capabilities: string[];
    entrypoint: string;
    icon: string;
    stylesheet?: string;
  };
  revision: string;
};
const bundledCount = plugins.length;
const installed = new Map<
  string,
  { revision: string; plugin: TabPlugin; style?: HTMLLinkElement }
>();
const catalogListeners = new Set<() => void>();
let catalogVersion = 0;
export function usePluginCatalog() {
  useSyncExternalStore(
    (listener) => {
      catalogListeners.add(listener);
      return () => {
        catalogListeners.delete(listener);
      };
    },
    () => catalogVersion,
  );
}
let refreshQueue = Promise.resolve();
/** Serialize catalog refreshes and keep unchanged component identities mounted. */
export function refreshInstalledPlugins(): Promise<void> {
  refreshQueue = refreshQueue.catch(console.error).then(async () => {
    const records = await invoke<InstalledPackage[]>('installed_plugins');
    const next = new Map<
      string,
      { revision: string; plugin: TabPlugin; style?: HTMLLinkElement }
    >();
    for (const { manifest, revision } of records) {
      const previous = installed.get(manifest.id);
      if (previous?.revision === revision) {
        next.set(manifest.id, previous);
        continue;
      }
      const url = (file: string) => `${convertFileSrc(revision, 'ongleet-plugin')}/${file}`;
      let contract: Omit<TabPlugin, 'id' | 'label' | 'icon' | 'configVersion'>;
      try {
        const module = (await import(/* @vite-ignore */ url(manifest.entrypoint))) as {
          default: (host: { React: typeof React; sdk: typeof publicSdk }) => typeof contract;
        };
        if (typeof module.default !== 'function')
          throw new Error('Plugin must export a default factory');
        contract = module.default({ React, sdk: publicSdk });
        if (
          !contract ||
          !contract.Content ||
          !contract.ConfigurationEditor ||
          typeof contract.toDraft !== 'function' ||
          typeof contract.fromDraft !== 'function'
        )
          throw new Error('Invalid plugin factory contract');
      } catch (error) {
        const message = String(error);
        contract = {
          Content: () => {
            throw new Error(message);
          },
          ConfigurationEditor: () => <p role="alert">{message}</p>,
          toDraft: (config) => JSON.stringify(config),
          fromDraft: JSON.parse,
        };
      }
      let style: HTMLLinkElement | undefined;
      if (manifest.stylesheet) {
        style = document.createElement('link');
        style.rel = 'stylesheet';
        style.href = url(manifest.stylesheet);
        document.head.append(style);
      }
      next.set(manifest.id, {
        revision,
        style,
        plugin: {
          ...contract,
          ...manifest,
          ConfigurationEditor: (props) => (
            <PluginErrorBoundary>
              <contract.ConfigurationEditor {...props} />
            </PluginErrorBoundary>
          ),
          icon: url(manifest.icon),
        },
      });
    }
    for (const [id, old] of installed) if (next.get(id) !== old) old.style?.remove();
    installed.clear();
    for (const [id, record] of next) installed.set(id, record);
    plugins.splice(
      bundledCount,
      plugins.length - bundledCount,
      ...Array.from(next.values(), ({ plugin }) => plugin),
    );
    catalogVersion++;
    for (const listener of catalogListeners) listener();
  });
  return refreshQueue;
}
// Register first to catch installations racing the initial discovery request.
if ('__TAURI_INTERNALS__' in window) {
  void listen('plugins-changed', () => {
    void refreshInstalledPlugins().catch(console.error);
  })
    .then(() => refreshInstalledPlugins())
    .catch(console.error);
}
class PluginErrorBoundary extends Component<
  { children: ReactNode; hidden?: boolean },
  { error: string }
> {
  state = { error: '' };
  static getDerivedStateFromError(error: unknown) {
    return { error: String(error) };
  }
  render() {
    return this.state.error ? (
      <p role="alert" hidden={this.props.hidden}>
        {this.state.error}
      </p>
    ) : (
      this.props.children
    );
  }
}
export async function flushPlugins(quitting = false) {
  if (quitting) await agentQueues().shutdown();
  await Promise.all(plugins.map((plugin) => plugin.beforeQuit?.()));
}
type HostProps = PluginContentProps & { reportTitle: (id: number, title: string | null) => void };
export function TabHost(props: HostProps) {
  usePluginCatalog();
  const plugin = plugins.find((plugin) => plugin.id === props.tab.kind);
  const onDemand =
    props.tab.kind === 'terminal' &&
    (props.tab.config as { loadOnDemand?: boolean })?.loadOnDemand === true;
  const requested = !!(
    (plugin?.background && (!onDemand || props.tab.runtimePresent)) ||
    props.visible ||
    props.configurationOpen ||
    props.sessionConfigurationOpen
  );
  const [activated, setActivated] = useState(requested);
  useEffect(() => {
    if (!onDemand) return;
    let active = true;
    const off = listen<{ id: number }>('tab-wake', ({ payload }) => {
      if (active && payload.id === props.tab.id) setActivated(true);
    });
    // Subscribe first, then catch wake requests that raced host mounting.
    void off
      .then(async () => {
        if (
          active &&
          (await invoke<boolean>('sdk_tab_wake_pending', { id: props.tab.id })) &&
          active
        )
          setActivated(true);
      })
      .catch(console.error);
    return () => {
      active = false;
      void off.then((stop) => stop()).catch(console.error);
    };
  }, [onDemand, props.tab.id]);
  useEffect(() => {
    if (requested) setActivated(true);
  }, [requested]);
  // Once attached, retain the same SDK and content until explicit tab closure.
  if (!activated && !requested) return null;
  if (plugin && plugin.configVersion === props.tab.configVersion)
    return (
      <PluginErrorBoundary
        hidden={!props.visible}
        key={`${props.tab.id}-${installed.get(plugin.id)?.revision ?? 'bundled'}`}
      >
        <AttachedPlugin plugin={plugin} props={props} />
      </PluginErrorBoundary>
    );
  return (
    <TabPanel
      id={`tab-panel-${props.tab.id}`}
      aria-labelledby={`tab-${props.tab.id}`}
      hidden={!props.visible}
      className="plugin-panel"
    >
      <p>
        {t('Plugin unavailable: ')}
        {props.tab.kind}
        {t(' (configuration version ')}
        {props.tab.configVersion}
        {t('). Its saved configuration has been retained.')}
      </p>
    </TabPanel>
  );
}

// External commands reuse the launch form but remain outside the tab registry.
export const commandEditor = {
  ConfigurationEditor: CommandConfigurationEditor,
  toDraft: launchDraft,
  fromDraft: launchConfig,
};
export function actionEditor(kind: string) {
  return kind === 'command' ? commandEditor : plugins.find((plugin) => plugin.id === kind);
}

function AttachedPlugin({ plugin, props }: { plugin: TabPlugin; props: HostProps }) {
  const [settingsScope, setSettingsScope] = useState<'settings' | 'globalSettings'>('settings');
  const [sdk, setSdk] = useState<PluginSdk>();
  const [error, setError] = useState('');
  useEffect(() => {
    const instance = createSdk(props.tab.id, (title) => props.reportTitle(props.tab.id, title));
    let active = true;
    let unregister: (() => void) | undefined;
    const validationReady =
      import.meta.env.MODE === 'native-validation'
        ? import('../native-validation').then(({ registerSdk }) => {
            if (active) unregister = registerSdk(props.tab.id, instance);
          })
        : Promise.resolve();
    void Promise.all([instance.ready, validationReady])
      .then(() => {
        if (active) setSdk(instance);
      })
      .catch((error) => {
        if (active) setError(String(error));
      });
    return () => {
      active = false;
      unregister?.();
      void instance.dispose().catch(console.error);
    };
  }, [props.tab.id]);
  useEffect(() => {
    if (sdk && plugin.capabilities?.includes('tabs'))
      return attachAgentQueues(sdk, props.session.id, props.tab.id);
  }, [sdk, props.session.id, props.tab.id, plugin]);
  useEffect(() => {
    if (!sdk) return;
    const update = () => {
      void sdk.tab
        .setNotificationFocus(
          props.visible && document.hasFocus() && document.visibilityState === 'visible',
        )
        .catch(console.error);
    };
    update();
    window.addEventListener('focus', update);
    window.addEventListener('blur', update);
    document.addEventListener('visibilitychange', update);
    return () => {
      window.removeEventListener('focus', update);
      window.removeEventListener('blur', update);
      document.removeEventListener('visibilitychange', update);
      void sdk.tab.setNotificationFocus(false).catch(console.error);
    };
  }, [sdk, props.visible]);
  if (!sdk) return error ? <p role="alert">{error}</p> : null;
  return (
    <SdkContext.Provider value={sdk}>
      <plugin.Content {...props} />
      {props.sessionConfigurationOpen && plugin.SessionConfiguration && (
        <Dialog
          className="plugin-settings-dialog"
          ref={(node) => {
            if (node && !node.open) node.showModal();
          }}
          aria-label={t('Shared session settings')}
          onCancel={(event) => {
            event.preventDefault();
            props.dismissSessionConfiguration?.();
          }}
        >
          <h2>
            {t('Shared session settings')} · {t(plugin.label)}
          </h2>
          <p className="muted">
            {t(
              'Choose defaults for all projects or this session. Local tab overrides take priority.',
            )}
          </p>
          <label>
            {t('Settings scope')}
            <Select
              value={settingsScope}
              onChange={(event) => setSettingsScope(event.target.value as typeof settingsScope)}
            >
              <option value="globalSettings">{t('All projects')}</option>
              <option value="settings">{t('This session')}</option>
            </Select>
          </label>
          <plugin.SessionConfiguration
            key={settingsScope}
            sessionId={props.session.id}
            scope={settingsScope}
          />
          <div className="dialog-actions">
            <Button type="button" onClick={props.dismissSessionConfiguration}>
              {t('Close')}
            </Button>
          </div>
        </Dialog>
      )}
    </SdkContext.Provider>
  );
}

export function PluginIcon({ kind }: { kind: string }) {
  usePluginCatalog();
  const plugin = plugins.find((plugin) => plugin.id === kind);
  return plugin ? (
    <span
      className="plugin-icon"
      aria-hidden="true"
      style={{ maskImage: `url("${plugin.icon}")`, WebkitMaskImage: `url("${plugin.icon}")` }}
    />
  ) : null;
}
