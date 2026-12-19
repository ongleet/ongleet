import { SdkError, type Namespace } from '../../../sdk';

export const MAX_MESSAGE_BYTES = 4096;
export const MAX_ROOM_BYTES = 48 * 1024;
export const MAX_MESSAGES = 200;
export const MAX_PARTICIPANTS = 16;
export const ROOM_VERSION = 1;

/** `tabId` is null for messages typed by the user in the room itself. */
export type RoomMessage = {
  id: number;
  tabId: number | null;
  author: string;
  text: string;
  at: string;
};
export type Participant = { tabId: number; name: string };
export type Room = {
  nextId: number;
  paused: boolean;
  participants: Participant[];
  messages: RoomMessage[];
};
type Storage = {
  read: () => Promise<Namespace<unknown> | null>;
  replace: (revision: number, value: Room) => Promise<Namespace<Room>>;
};

const encoder = new TextEncoder();
const bytes = (value: string) => encoder.encode(value).length;
const emptyRoom = (): Room => ({ nextId: 1, paused: false, participants: [], messages: [] });
const positive = (value: unknown) => Number.isSafeInteger(value) && (value as number) > 0;

function validName(name: unknown) {
  return typeof name === 'string' && name.length > 0 && bytes(name) <= 256;
}

export function validateText(text: string) {
  const trimmed = text.trim();
  if (!trimmed) throw new SdkError('invalid_arguments', 'Message text is empty.');
  if (bytes(trimmed) > MAX_MESSAGE_BYTES)
    throw new SdkError(
      'limit_exceeded',
      `Messages allow at most ${MAX_MESSAGE_BYTES} UTF-8 bytes.`,
    );
  if (trimmed.includes('\0')) throw new SdkError('invalid_arguments', 'Message contains NUL.');
  return trimmed;
}

function validate(value: unknown): Room {
  const room = value as Room;
  if (
    !room ||
    !positive(room.nextId) ||
    typeof room.paused !== 'boolean' ||
    !Array.isArray(room.participants) ||
    room.participants.length > MAX_PARTICIPANTS ||
    !Array.isArray(room.messages) ||
    room.messages.length > MAX_MESSAGES
  )
    throw new SdkError('unavailable', 'Unsupported saved meeting room format.');
  const tabs = new Set<number>();
  for (const participant of room.participants) {
    if (
      !positive(participant?.tabId) ||
      !validName(participant.name) ||
      tabs.has(participant.tabId)
    )
      throw new SdkError('unavailable', 'Invalid saved meeting room participant.');
    tabs.add(participant.tabId);
  }
  let previous = 0;
  for (const message of room.messages) {
    if (
      !positive(message?.id) ||
      message.id <= previous ||
      message.id >= room.nextId ||
      (message.tabId !== null && !positive(message.tabId)) ||
      !validName(message.author) ||
      typeof message.text !== 'string' ||
      bytes(message.text) > MAX_MESSAGE_BYTES ||
      typeof message.at !== 'string'
    )
      throw new SdkError('unavailable', 'Invalid saved meeting room message.');
    previous = message.id;
  }
  return room;
}

/** Drop the oldest messages so the persisted namespace stays within its bound. */
export function trim(room: Room) {
  const messages = room.messages.slice(-MAX_MESSAGES);
  const result = { ...room, messages };
  while (messages.length && bytes(JSON.stringify(result)) > MAX_ROOM_BYTES) messages.shift();
  return result;
}

/** Serialized, revision-checked persistence of one room. Readers observe saved state only. */
export class RoomModel {
  room: Room = emptyRoom();
  revision = 0;
  loading = true;
  error = '';
  observedAt: string | null = null;
  private chain: Promise<unknown> = Promise.resolve();
  constructor(
    private storage: Storage,
    private changed: () => void,
  ) {}

  async load() {
    this.loading = true;
    this.changed();
    try {
      const record = await this.storage.read();
      if (record && record.version !== ROOM_VERSION)
        throw new SdkError('unavailable', 'Unsupported saved meeting room format.');
      this.room = record ? validate(record.value) : emptyRoom();
      this.revision = record?.revision ?? 0;
      this.observedAt = new Date().toISOString();
      this.error = '';
    } catch (error) {
      this.error = String(error);
      throw error;
    } finally {
      this.loading = false;
      this.changed();
    }
  }

  /** Apply a pure update to the saved room; the result is visible only after persistence. */
  private mutate<T>(update: (room: Room) => { room: Room; result: T }, signal?: AbortSignal) {
    const run = async () => {
      if (this.loading) throw new SdkError('busy', 'Meeting room is loading.');
      signal?.throwIfAborted();
      const { room, result } = update(structuredClone(this.room));
      const next = trim(room);
      try {
        const saved = await this.storage.replace(this.revision, next);
        this.room = next;
        this.revision = saved.revision;
        this.observedAt = new Date().toISOString();
        this.error = '';
        return result;
      } catch (error) {
        this.error = String(error);
        throw error;
      } finally {
        this.changed();
      }
    };
    const next = this.chain.then(run, run);
    this.chain = next.catch(() => {});
    return next;
  }

  async post(author: { tabId: number | null; name: string }, text: string, signal?: AbortSignal) {
    const body = validateText(text);
    return this.mutate((room) => {
      const message: RoomMessage = {
        id: room.nextId,
        tabId: author.tabId,
        author: author.name.slice(0, 128) || 'Unknown',
        text: body,
        at: new Date().toISOString(),
      };
      room.nextId++;
      room.messages.push(message);
      // Senders never receive their own message, even if subscribed.
      const recipients = room.participants.filter((p) => p.tabId !== author.tabId);
      return {
        room,
        result: { message, recipients, participants: room.participants, paused: room.paused },
      };
    }, signal);
  }

  subscribe(participant: Participant, signal?: AbortSignal) {
    return this.mutate((room) => {
      const existing = room.participants.find((p) => p.tabId === participant.tabId);
      if (existing) existing.name = participant.name.slice(0, 128);
      else {
        if (room.participants.length >= MAX_PARTICIPANTS)
          throw new SdkError(
            'limit_exceeded',
            `A room allows at most ${MAX_PARTICIPANTS} participants.`,
          );
        room.participants.push({ tabId: participant.tabId, name: participant.name.slice(0, 128) });
      }
      return { room, result: room.participants };
    }, signal);
  }

  unsubscribe(tabId: number, signal?: AbortSignal) {
    return this.mutate((room) => {
      room.participants = room.participants.filter((p) => p.tabId !== tabId);
      return { room, result: room.participants };
    }, signal);
  }

  setPaused(paused: boolean, signal?: AbortSignal) {
    return this.mutate((room) => {
      room.paused = paused;
      return { room, result: paused };
    }, signal);
  }

  clear(signal?: AbortSignal) {
    return this.mutate((room) => {
      room.messages = [];
      return { room, result: room.nextId };
    }, signal);
  }

  /** Oldest-first page after `after`; without it, the latest `limit` messages. */
  read(after: number | undefined, limit: number) {
    const messages = this.room.messages;
    if (after === undefined) return messages.slice(-limit);
    return messages.filter((message) => message.id > after).slice(0, limit);
  }
}

/** Text typed into each recipient terminal; bounded below the 8 KiB input limit. */
export function deliveryText(
  room: { tabId: number; name: string },
  message: RoomMessage,
  recipient: Participant,
  participants: Participant[],
) {
  // Reserve space for the full message and all 16 tab IDs, even with multibyte names.
  const roster = participants
    .map(({ name, tabId }) => {
      const chars = Array.from(name.replace(/\s+/g, ' '));
      const label = chars.length > 32 ? chars.slice(0, 31).join('') + '…' : chars.join('');
      return `${label} (tab ${tabId})`;
    })
    .join(', ');
  return `[Meeting room "${room.name}" · tab ${room.tabId}] Message #${message.id} from ${message.author}${message.tabId ? ` (tab ${message.tabId})` : ''} to ${recipient.name}\nParticipants: ${roster}\n\n${message.text}\n\n(You are subscribed to this meeting room as tab ${recipient.tabId}. Reply only when useful: ongleet room post ${room.tabId} --text "..." — everyone else in the room receives it; you never receive your own messages. History: ongleet room read ${room.tabId}. Leave: ongleet room leave ${room.tabId})`;
}
