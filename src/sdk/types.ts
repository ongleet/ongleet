export type ProcessStatus = { state: 'running' } | { state: 'exited'; code: number };
/** Program-owned metadata; never authorizes terminal input or queued delivery. */
export type ProgramStatus = {
  id: string;
  state: 'idle' | 'working' | 'done' | 'blocked' | 'error';
  app: string | null;
  kind: 'permission' | 'question' | 'auth' | null;
  progress: number | null;
  title: string | null;
  message: string | null;
  source: 'osc' | 'hooks';
};

export type PtyOutput =
  | { type: 'data'; seq: number; bytes: number[] }
  | { type: 'size'; seq: number; cols: number; rows: number }
  | { type: 'ready'; seq: number }
  | { type: 'exit'; code: number }
  | { type: 'programStatus' }
  | { type: 'inputPrivacy'; private: boolean }
  | { type: 'eof' }
  | { type: 'error'; message: string };
export type Attachment = {
  inputGeneration?: number;
  id: number;
  cols: number;
  rows: number;
  replay: boolean;
};
export type TextDocument = {
  path: string;
  text: string;
  revision: string;
  lineEnding: string;
  bom: boolean;
};
export type Listing = {
  folder: string;
  parent: string | null;
  entries: { name: string; path: string; directory: boolean; symlink: boolean }[];
  nextOffset: number | null;
};
export type ProcessRequest = {
  executable: string;
  args?: string[];
  env?: Record<string, string>;
  cwd?: string;
  timeoutMs?: number;
  outputLimit?: number;
};
export type ProcessResult = { stdout: string; stderr: string; code: number };
export type Scope = 'session' | 'tab' | 'settings' | 'globalSettings';
export type Namespace<T = unknown> = { version: number; revision: number; value: T };
export class SdkError extends Error {
  constructor(
    public readonly code: string,
    message: string,
  ) {
    super(message);
    this.name = 'SdkError';
  }
}

export type SortOrder =
  | 'nameAscending'
  | 'nameDescending'
  | 'dateAscending'
  | 'dateDescending'
  | 'sizeAscending'
  | 'sizeDescending';

export type SessionTag = {
  name: string;
  background?: string;
  dot?: string;
  priority?: number;
  indicators?: { label: string; color: string; count: number; members: string[] }[];
};

export type HttpRequest = {
  url: string;
  method: string;
  headers?: Record<string, string>;
  body?: string;
  signal?: AbortSignal;
};
export type HttpResponse = { status: number; headers: Record<string, string>; body: string };

export type InteractionHandler = (
  args: Record<string, unknown>,
  context: { signal: AbortSignal },
) => unknown | Promise<unknown>;
export type InteractionHandlers = {
  state?: InteractionHandler;
  actions?: Record<string, InteractionHandler>;
};
export type TabState = {
  summary: string;
  data: unknown;
  observedAt: string | null;
  stale: boolean;
};

export type InteractionOperation = {
  description: string;
  inputSchema: Record<string, unknown>;
  outputSchema: Record<string, unknown>;
  examples: { args: unknown; result?: unknown }[];
};
export type InteractionDescriptor = {
  version: 1;
  state?: InteractionOperation;
  actions: Record<string, InteractionOperation & { readOnly: boolean }>;
};
export type TabIdentity = { id: number; sessionId: number; kind: string; name: string };
export type TabCapabilities = {
  tab: TabIdentity;
  interactions: InteractionDescriptor | null;
  available: boolean;
  stateAvailable: boolean;
  availableActions: string[];
};

export type FileSearch = {
  matches: { path: string; relativePath: string; line?: number; text?: string }[];
  truncated: boolean;
  skipped: number;
};

export type AgentActivity = 'starting' | 'working' | 'question' | 'approval' | 'idle' | 'stopped';
