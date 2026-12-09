import type { SessionTag } from '../../../sdk';

const tags: Record<string, SessionTag> = {
  DRAFT: { name: 'PR: Draft', dot: '#9198A1' },
  OPEN: { name: 'PR: Open', dot: '#3FB950' },
  CLOSED: { name: 'PR: Closed', dot: '#F85149' },
  MERGED: { name: 'PR: Merged', dot: '#A371F7' },
};
export function pullRequestStatus(pr: { state: string; isDraft: boolean }): string {
  return pr.state === 'OPEN' && pr.isDraft ? 'DRAFT' : pr.state;
}

type TagService = {
  setTag(key: string, tag: SessionTag): Promise<SessionTag[]>;
  removeTag(name: string): Promise<SessionTag[]>;
};

/** Update a tab-owned tag without changing tags published by other PR tabs. */
async function updateTag(
  service: TagService,
  key: string,
  desired: SessionTag | undefined,
  isCurrent: () => boolean,
) {
  if (!isCurrent()) return;
  if (desired) await service.setTag(key, desired);
  else await service.removeTag(key);
}

export async function updatePullRequestTag(
  service: TagService,
  state: string | null,
  number: number | undefined,
  isCurrent: () => boolean = () => true,
) {
  const status = state === null ? undefined : tags[state];
  if (state !== null && !status) throw new Error(`Unknown PR state: ${state}`);
  await updateTag(
    service,
    'pr-status',
    status && number
      ? { ...status, name: status.name.replace('PR:', `PR #${number}:`) }
      : undefined,
    isCurrent,
  );
}

export function pipelineStatus(checks: import('./github').Check[]): string {
  if (!checks.length) return 'No checks';
  const states = checks.map((check) =>
    check.status && check.status !== 'COMPLETED'
      ? 'PENDING'
      : check.conclusion || check.state || 'UNKNOWN',
  );
  if (
    states.some((state) =>
      [
        'FAILURE',
        'ERROR',
        'TIMED_OUT',
        'CANCELLED',
        'ACTION_REQUIRED',
        'STARTUP_FAILURE',
        'STALE',
      ].includes(state),
    )
  )
    return 'Failed';
  if (states.some((state) => state === 'PENDING' || state === 'EXPECTED')) return 'Pending';
  if (states.every((state) => ['SUCCESS', 'NEUTRAL', 'SKIPPED'].includes(state))) return 'Passed';
  return 'Unknown';
}

export async function updatePipelineTag(
  service: TagService,
  failed: boolean,
  number: number | undefined,
  isCurrent: () => boolean = () => true,
) {
  await updateTag(
    service,
    'pr-pipeline',
    failed && number ? { name: `PR #${number}: Pipeline failed`, dot: '#F85149' } : undefined,
    isCurrent,
  );
}
