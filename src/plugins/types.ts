export type CodexActivity = 'starting' | 'working' | 'question' | 'approval' | 'idle' | 'stopped';
import type { ProcessStatus } from '../terminal';
export type PluginTab = {
  pluginData?: Record<string, { version: number; revision: number; value: unknown }>;
  runtimePresent?: boolean;
  notifications?: Record<string, number>;
  codexActivity?: CodexActivity;
  id: number;
  kind: string;
  configVersion: number;
  isOpen: boolean;
  resumeOnStart: boolean;
  name: string;
  displayOrder: number;
  config: unknown;
};
export type PluginContentProps = {
  tab: PluginTab;
  session: { id: number; pullRequest: { repository: string; number: number } | null };
  visible: boolean;
  configurationOpen?: boolean;
  openConfiguration?: () => void;
  sessionConfigurationOpen?: boolean;
  openSessionConfiguration?: () => void;
  dismissSessionConfiguration?: () => void;
  dismissConfiguration?: () => void;
  reportStatus: (id: number, status: ProcessStatus | null) => void;
  markRestoring: (delta: number) => void;
};
