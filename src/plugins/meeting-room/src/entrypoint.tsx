import { useEffect, useRef, useState, useSyncExternalStore } from 'react';
import { t } from '../../../i18n';
import { Button, Select, TabPanel, Textarea } from '../../../components/Controls';
import { Checkbox } from '../../../components/Checkbox';
import { agentQueues } from '../../../components/agent-queue-service';
import { availableSendTargets } from '../../../components/tab-send';
import type { AgentTarget } from '../../../components/agent-recipient';
import {
  SdkError,
  useSdk,
  useTabInteractions,
  type AgentActivity,
  type PluginSdk,
} from '../../../sdk';
import type { PluginContentProps } from '../../types';
import { deliveryText, MAX_MESSAGE_BYTES, RoomModel, type Participant } from './model';
import { MessageBody } from './MessageBody';
import '../assets/meeting-room.css';

type Delivery = { queued: number[]; skipped: { tabId: number; reason: string }[] };
const encoder = new TextEncoder();

/** Queue one copy per recipient; the shared agent queue waits until each agent is idle. */
async function deliver(
  sdk: PluginSdk,
  sessionId: number,
  room: { tabId: number; name: string },
  { message, recipients, participants }: Awaited<ReturnType<RoomModel['post']>>,
): Promise<Delivery> {
  const delivery: Delivery = { queued: [], skipped: [] };
  if (!recipients.length) return delivery;
  const { tabs } = await sdk.tabs.list({ sessionId });
  const present = participants.flatMap(({ tabId }) => {
    const tab = tabs.find((t) => t.id === tabId && t.sessionId === sessionId);
    return tab?.isOpen && tab.agentReceiver ? [{ tabId, name: tab.name }] : [];
  });
  for (const recipient of recipients) {
    const target = present.find((p) => p.tabId === recipient.tabId);
    if (!target) {
      delivery.skipped.push({ tabId: recipient.tabId, reason: 'unavailable' });
      continue;
    }
    try {
      agentQueues().enqueue(sessionId, recipient.tabId, {
        sourceId: room.tabId,
        text: deliveryText(room, message, target, present),
        label: `Meeting room ${room.name}: #${message.id}`,
      });
      delivery.queued.push(recipient.tabId);
    } catch (error) {
      delivery.skipped.push({
        tabId: recipient.tabId,
        reason: error instanceof Error ? error.message : String(error),
      });
    }
  }
  return delivery;
}

function speakerColor(tabId: number | null) {
  return tabId === null ? 'user' : `agent-${tabId % 5}`;
}

type MeetingTarget = AgentTarget & { codexActivity: AgentActivity | null };

const activityLabels = {
  working: 'Working',
  starting: 'Starting',
  idle: 'Idle',
  question: 'Waiting for input',
  approval: 'Awaiting approval',
  stopped: 'Stopped',
  unknown: 'Unknown',
  unavailable: 'Agent unavailable',
};

function ParticipantStatus({
  sessionId,
  roomId,
  participant,
  target,
  loaded,
}: {
  sessionId: number;
  roomId: number;
  participant: Participant;
  target?: MeetingTarget;
  loaded: boolean;
}) {
  const { tabId } = participant;
  const activity = target?.codexActivity ?? (loaded && !target ? 'unavailable' : 'unknown');
  const queues = agentQueues();
  const delivery = useSyncExternalStore(queues.subscribe, () => {
    const queue = queues.get(sessionId, tabId);
    const item = queue?.items.find((item) => item.sourceId === roomId);
    if (!item) return null;
    if (item.state === 'uncertain') return 'Delivery uncertain';
    if (item.state === 'sending') return 'Sending…';
    return queue?.paused ? 'Queue paused' : 'Queued message';
  });
  return (
    <li data-speaker={speakerColor(tabId)} data-activity={activity}>
      <strong title={t('Tab {id}', { id: tabId })}>{target?.name ?? participant.name}</strong>
      <span>{t(activityLabels[activity])}</span>
      {delivery && <span>· {t(delivery)}</span>}
    </li>
  );
}

function Content({ tab, session, visible }: PluginContentProps) {
  const sdk = useSdk();
  const [, render] = useState(0);
  const [room] = useState(
    () =>
      new RoomModel(
        {
          read: () => sdk.storage.read('tab'),
          replace: (revision, value) => sdk.storage.replace('tab', revision, 1, value),
        },
        () => render((value) => value + 1),
      ),
  );
  const [targets, setTargets] = useState<MeetingTarget[] | null>(null);
  const [choice, setChoice] = useState<number>();
  const [draft, setDraft] = useState('');
  const [busy, setBusy] = useState(false);
  const [status, setStatus] = useState('');
  const [error, setError] = useState('');
  const log = useRef<HTMLOListElement>(null);
  const identity = { tabId: tab.id, name: tab.name };

  useEffect(() => {
    void room.load().catch(() => {});
  }, [room]);

  // Metadata events cover tab openings, closures, renames and agent opt-in changes.
  useEffect(() => {
    let active = true;
    let dispose: (() => void) | undefined;
    const refresh = () =>
      void availableSendTargets(sdk.tabs, session.id, tab.id)
        .then((list) => {
          if (active) setTargets(list);
        })
        .catch(() => {
          if (active) setTargets(null);
        });
    void sdk.storage
      .subscribe(refresh)
      .then((unsubscribe) => {
        if (active) dispose = unsubscribe;
        else unsubscribe();
      })
      .catch(() => {});
    refresh();
    return () => {
      active = false;
      dispose?.();
    };
  }, [sdk, session.id, tab.id]);

  const followLatest = useRef(true);
  const lastId = room.room.messages.at(-1)?.id;
  useEffect(() => {
    if (visible && log.current && followLatest.current)
      log.current.scrollTop = log.current.scrollHeight;
  }, [lastId, visible]);

  async function resolveAuthor(fromTabId: unknown) {
    if (fromTabId === undefined || fromTabId === null) return { tabId: null, name: 'User' };
    const id = fromTabId as number;
    const participant = room.room.participants.find((p) => p.tabId === id);
    const listed = (await sdk.tabs.list()).tabs.find((candidate) => candidate.id === id);
    if (!listed) throw new SdkError('invalid_arguments', `Unknown sender tab ${id}.`);
    return { tabId: id, name: listed.name || participant?.name || `Tab ${id}` };
  }

  async function post(
    author: { tabId: number | null; name: string },
    text: string,
    signal?: AbortSignal,
  ) {
    const result = await room.post(author, text, signal);
    const delivery = result.paused
      ? {
          queued: [],
          skipped: result.recipients.map((p) => ({ tabId: p.tabId, reason: 'paused' })),
        }
      : await deliver(sdk, session.id, identity, result);
    setStatus(
      result.paused
        ? t('Message #{id} saved; delivery is paused.', { id: result.message.id })
        : t('Message #{id} queued for {count} participant(s).', {
            id: result.message.id,
            count: delivery.queued.length,
          }) +
            (delivery.skipped.length
              ? ' ' +
                t('Not delivered to tabs: {ids}.', {
                  ids: delivery.skipped.map((s) => s.tabId).join(', '),
                })
              : ''),
    );
    return { id: result.message.id, deliveredTo: delivery.queued, skipped: delivery.skipped };
  }

  async function subscribe(tabId: number, signal?: AbortSignal) {
    if (tabId === tab.id)
      throw new SdkError('invalid_arguments', 'A room cannot subscribe to itself.');
    const listed = (await sdk.tabs.list({ sessionId: session.id })).tabs.find(
      (candidate) => candidate.id === tabId && candidate.sessionId === session.id,
    );
    if (!listed)
      throw new SdkError('invalid_arguments', `Tab ${tabId} is not in this room's session.`);
    if (!listed.agentReceiver)
      throw new SdkError(
        'invalid_arguments',
        `Tab ${tabId} is not an agent receiver; enable "agentReceiver" in its configuration.`,
      );
    return room.subscribe({ tabId, name: listed.name }, signal);
  }

  useTabInteractions({
    state: (args) => {
      const limit = (args.limit as number | undefined) ?? 20;
      const messages = room.read(args.after as number | undefined, limit);
      return {
        summary: room.loading
          ? 'Loading meeting room'
          : `${room.room.participants.length} participant(s), ${room.room.messages.length} message(s)${room.room.paused ? ', delivery paused' : ''}`,
        data: {
          participants: room.room.participants,
          messages,
          lastMessageId: room.room.messages.at(-1)?.id ?? null,
          paused: room.room.paused,
          loading: room.loading,
          error: room.error || null,
        },
        observedAt: room.observedAt,
        stale: room.loading || !!room.error,
      };
    },
    actions: {
      post: async (args, { signal }) =>
        post(await resolveAuthor(args.fromTabId), args.text as string, signal),
      subscribe: async (args, { signal }) => ({
        participants: await subscribe(args.tabId as number, signal),
      }),
      unsubscribe: async (args, { signal }) => ({
        participants: await room.unsubscribe(args.tabId as number, signal),
      }),
      'set-paused': async (args, { signal }) => ({
        paused: await room.setPaused(args.paused as boolean, signal),
      }),
    },
  });

  async function act(action: () => Promise<unknown>) {
    setBusy(true);
    setError('');
    try {
      await action();
      return true;
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure));
      return false;
    } finally {
      setBusy(false);
    }
  }
  async function send() {
    followLatest.current = true;
    if (await act(() => post({ tabId: null, name: 'User' }, draft))) setDraft('');
  }

  const candidates = (targets ?? []).filter(
    (target) => !room.room.participants.some((p) => p.tabId === target.id),
  );
  const draftBytes = encoder.encode(draft.trim()).length;
  const disabled = room.loading || busy;
  return (
    <TabPanel
      className="plugin-panel meeting-room-panel"
      id={`tab-panel-${tab.id}`}
      aria-labelledby={`tab-${tab.id}`}
      hidden={!visible}
    >
      <div className="meeting-room-toolbar">
        <ul className="meeting-room-participants" aria-label={t('Participants')}>
          {room.room.participants.map((participant) => (
            <li key={participant.tabId} data-speaker={speakerColor(participant.tabId)}>
              <span title={t('Tab {id}', { id: participant.tabId })}>{participant.name}</span>
              <Button
                aria-label={t('Remove {name}', { name: participant.name })}
                title={t('Remove {name}', { name: participant.name })}
                disabled={disabled}
                onClick={() => void act(() => room.unsubscribe(participant.tabId))}
              >
                <span aria-hidden="true">×</span>
              </Button>
            </li>
          ))}
          {!room.room.participants.length && <li className="muted">{t('No participants yet')}</li>}
        </ul>
        {(candidates.length > 0 || !room.room.participants.length) && (
          <>
            <Select
              aria-label={t('Agent to add')}
              value={choice ?? ''}
              disabled={disabled || !candidates.length}
              onChange={(event) =>
                setChoice(event.target.value ? Number(event.target.value) : undefined)
              }
            >
              <option value="">
                {candidates.length ? t('Add an agent…') : t('No other agent in this session')}
              </option>
              {candidates.map((target) => (
                <option key={target.id} value={target.id}>
                  {target.name}
                </option>
              ))}
            </Select>
            <Button
              disabled={disabled || choice === undefined}
              onClick={() =>
                void act(async () => {
                  await subscribe(choice!);
                  setChoice(undefined);
                })
              }
            >
              {t('Add')}
            </Button>
          </>
        )}
        <label className="meeting-room-pause">
          <Checkbox
            checked={room.room.paused}
            disabled={disabled}
            onChange={(event) => void act(() => room.setPaused(event.target.checked))}
          />
          {t('Pause delivery')}
        </label>
      </div>
      <ol
        className="meeting-room-log"
        ref={log}
        onScroll={(event) => {
          const el = event.currentTarget;
          followLatest.current = el.scrollHeight - el.scrollTop - el.clientHeight < 48;
        }}
        aria-label={t('Messages')}
        aria-live="polite"
      >
        {room.room.messages.map((message) => (
          <li
            key={message.id}
            className="meeting-room-message"
            data-speaker={speakerColor(message.tabId)}
          >
            {message.tabId !== null && (
              <span className="meeting-room-avatar" aria-hidden="true">
                {Array.from(message.author.trim()).slice(0, 2).join('')}
              </span>
            )}
            <div className="meeting-room-bubble">
              <div className="meeting-room-meta">
                <strong>{message.tabId === null ? t('You') : message.author}</strong>
                <span>
                  #{message.id} · {new Date(message.at).toLocaleTimeString()}
                </span>
              </div>
              <MessageBody text={message.text} onError={setError} />
            </div>
          </li>
        ))}
        {!room.loading && !room.room.messages.length && (
          <li className="muted">
            {t('No messages yet. Agents post with: ongleet room post {id} --text "…"', {
              id: tab.id,
            })}
          </li>
        )}
      </ol>
      {visible && room.room.participants.length > 0 && (
        <ul className="meeting-room-activity" aria-label={t('Agent activity')} aria-live="polite">
          {room.room.participants.map((participant) => (
            <ParticipantStatus
              key={participant.tabId}
              sessionId={session.id}
              roomId={tab.id}
              participant={participant}
              loaded={targets !== null}
              target={targets?.find((target) => target.id === participant.tabId)}
            />
          ))}
        </ul>
      )}
      <form
        className="meeting-room-composer"
        onSubmit={(event) => {
          event.preventDefault();
          void send();
        }}
      >
        <Textarea
          aria-label={t('Message')}
          placeholder={t('Message all participants (Ctrl+Enter to send)')}
          value={draft}
          readOnly={disabled}
          onChange={(event) => setDraft(event.target.value)}
          onKeyDown={(event) => {
            if (!disabled && event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
              event.preventDefault();
              void send();
            }
          }}
        />
        <Button
          type="submit"
          disabled={disabled || !draft.trim() || draftBytes > MAX_MESSAGE_BYTES}
        >
          {t('Send')}
        </Button>
      </form>
      {(error || room.error) && <p role="alert">{error || room.error}</p>}
      <div className="plugin-statusbar" role="status">
        {status || t('Room tab {id}', { id: tab.id })} · {draftBytes} / {MAX_MESSAGE_BYTES}
      </div>
    </TabPanel>
  );
}

function ConfigurationEditor() {
  return (
    <p>
      {t(
        'A shared channel for agents in this session. Subscribed agents receive every message except their own; history is saved with this tab.',
      )}
    </p>
  );
}

export default {
  // Attached at startup so CLI posts are delivered before the room is first viewed.
  background: true,
  Content,
  ConfigurationEditor,
  toDraft: JSON.stringify,
  fromDraft: JSON.parse,
};
