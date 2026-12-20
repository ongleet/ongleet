import type { PluginTab } from './plugins/types';
import type { ProcessStatus } from './sdk/types';

type Workspace = {
  selectedId: number | null;
  sessions: { id: number; tabs: PluginTab[] }[];
};
type Batch = { session: number; tabs: Set<number>; until?: number };
export type ResumeQueue = Batch[];

// An agent can wait indefinitely for confirmation before reporting readiness.
const STARTUP_TIMEOUT = 10_000;

function eligible(tab: PluginTab) {
  return (
    tab.isOpen &&
    tab.kind === 'terminal' &&
    tab.resumeOnStart &&
    (tab.config as { loadOnDemand?: boolean } | null)?.loadOnDemand !== true
  );
}

// Capture only cold starts from the first snapshot. Reattach live PTYs and
// handle later tab creations immediately, independently of this queue.
export function initialQueue(workspace: Workspace): ResumeQueue {
  return workspace.sessions
    .map((session) => ({
      session: session.id,
      tabs: new Set(
        session.tabs.filter((tab) => eligible(tab) && !tab.runtimePresent).map((tab) => tab.id),
      ),
    }))
    .filter((batch) => batch.tabs.size);
}

function waitingForStartup(tab: PluginTab, status: ProcessStatus | null | undefined) {
  if (status === undefined) return true;
  if (status?.state !== 'running') return false;
  const executable = (tab.config as { executable?: string } | null)?.executable;
  // A running wrapper only confirms the PTY, not agent readiness.
  return (
    !!executable &&
    /(?:^|[\\/])ong-(codex|claude|opencode)(?:\.exe)?$/.test(executable) &&
    (!tab.codexActivity || tab.codexActivity === 'starting')
  );
}

export function advanceQueue(
  queue: ResumeQueue,
  workspace: Workspace,
  statuses: Record<number, ProcessStatus | null>,
  now: number,
): ResumeQueue {
  if (!queue.length) return queue;
  const tabs = new Map(
    workspace.sessions.flatMap((session) => session.tabs.map((tab) => [tab.id, tab] as const)),
  );
  const remaining = queue.flatMap((batch) => {
    if (batch.until !== undefined && now >= batch.until) return [];
    const ids = [...batch.tabs].filter((id) => {
      const tab = tabs.get(id);
      if (!tab || !eligible(tab)) return false;
      return batch.until === undefined ? !tab.runtimePresent : waitingForStartup(tab, statuses[id]);
    });
    if (!ids.length) return [];
    return ids.length === batch.tabs.size ? [batch] : [{ ...batch, tabs: new Set(ids) }];
  });
  // A focus change bypasses the background wait. Never unmount or cancel
  // work already launched. Resume automatic admission once it has settled.
  const selected = remaining.find((batch) => batch.session === workspace.selectedId);
  const next =
    selected ?? (remaining.some((batch) => batch.until !== undefined) ? undefined : remaining[0]);
  if (next && next.until === undefined) {
    return remaining.map((batch) =>
      batch === next ? { ...batch, until: now + STARTUP_TIMEOUT } : batch,
    );
  }
  return remaining.length === queue.length && remaining.every((batch, i) => batch === queue[i])
    ? queue
    : remaining;
}
