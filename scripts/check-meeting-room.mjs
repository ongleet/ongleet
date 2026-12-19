import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
import ts from 'typescript';
const moduleUrl = (source) =>
  `data:text/javascript;base64,${Buffer.from(ts.transpileModule(source, { compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 } }).outputText).toString('base64')}`;
const types = moduleUrl(await readFile('src/sdk/types.ts', 'utf8'));
const { RoomModel, deliveryText, MAX_ROOM_BYTES, MAX_MESSAGE_BYTES, MAX_PARTICIPANTS } =
  await import(
    moduleUrl(
      (await readFile('src/plugins/meeting-room/src/model.ts', 'utf8')).replaceAll(
        "'../../../sdk'",
        JSON.stringify(types),
      ),
    )
  );

let record = null;
let writes = 0;
let fail = false;
const storage = {
  read: async () => record && structuredClone(record),
  replace: async (revision, value) => {
    writes++;
    await new Promise((resolve) => setImmediate(resolve));
    if (fail) throw new Error('disk full');
    if (revision !== (record?.revision ?? 0)) throw new Error('revision_conflict');
    record = { version: 1, revision: revision + 1, value: structuredClone(value) };
    return record;
  },
};
const room = new RoomModel(storage, () => {});
await room.load();
assert.equal(room.room.messages.length, 0);

const alice = { tabId: 11, name: 'Alice' };
const bob = { tabId: 12, name: 'Bob' };
const carol = { tabId: 13, name: 'Carol' };
await Promise.all([room.subscribe(alice), room.subscribe(bob), room.subscribe(carol)]);
await room.subscribe({ tabId: 12, name: 'Bob renamed' });
assert.deepEqual(
  room.room.participants.map((p) => p.name),
  ['Alice', 'Bob renamed', 'Carol'],
  'Concurrent subscriptions serialize; resubscribing only renames',
);

// The sender never receives its own message; a user message reaches everyone.
const fromBob = await room.post(bob, '  Parser done  ');
assert.equal(fromBob.message.text, 'Parser done');
assert.deepEqual(
  fromBob.recipients.map((p) => p.tabId),
  [11, 13],
);
const fromUser = await room.post({ tabId: null, name: 'User' }, 'Status?');
assert.deepEqual(
  fromUser.recipients.map((p) => p.tabId),
  [11, 12, 13],
);
const outsider = await room.post({ tabId: 99, name: 'Dave' }, 'Not subscribed');
assert.equal(outsider.recipients.length, 3);
assert.deepEqual(
  room.room.messages.map((m) => m.id),
  [1, 2, 3],
);

const identity = { tabId: 42, name: 'Design' };
for (const post of [fromBob, fromUser, outsider]) {
  const copy = deliveryText(identity, post.message, alice, post.participants);
  assert.equal(
    copy.split('\n')[1],
    'Participants: Alice (tab 11), Bob renamed (tab 12), Carol (tab 13)',
  );
}

const followUp = deliveryText(identity, fromUser.message, alice, fromUser.participants);
assert.ok(followUp.includes('Status?'));
assert.ok(!followUp.includes('Parser done'));
assert.ok(followUp.includes('ongleet room read 42'));

await assert.rejects(room.post(bob, '   '), /empty/);
await assert.rejects(room.post(bob, 'é'.repeat(MAX_MESSAGE_BYTES / 2 + 1)), /4096/);

// Paging: latest page, then incremental reads after a known ID.
assert.deepEqual(
  room.read(undefined, 2).map((m) => m.id),
  [2, 3],
);
assert.deepEqual(
  room.read(1, 10).map((m) => m.id),
  [2, 3],
);
assert.deepEqual(room.read(3, 10), []);

await room.setPaused(true);
assert.equal((await room.post(alice, 'Quiet')).paused, true);
await room.setPaused(false);

await room.unsubscribe(13);
await room.unsubscribe(13);
const afterLeave = await room.post(alice, 'After leave');
assert.deepEqual(
  afterLeave.recipients.map((p) => p.tabId),
  [12],
);
assert.equal(
  deliveryText(identity, afterLeave.message, bob, afterLeave.participants).split('\n')[1],
  'Participants: Alice (tab 11), Bob renamed (tab 12)',
);

// A failed write leaves the visible room unchanged and later writes still proceed.
const before = JSON.stringify(room.room);
fail = true;
await assert.rejects(room.post(alice, 'Lost'), /disk full/);
assert.equal(JSON.stringify(room.room), before);
assert.match(room.error, /disk full/);
fail = false;
await room.post(alice, 'Recovered');
assert.equal(room.error, '');

// History is trimmed oldest-first within the namespace bound; IDs stay monotonic.
for (let i = 0; i < 30; i++) await room.post(alice, `${i} ${'x'.repeat(3000)}`);
const size = new TextEncoder().encode(JSON.stringify(record.value)).length;
assert.ok(size <= MAX_ROOM_BYTES, `${size} bytes`);
assert.ok(room.room.messages[0].id > 1);
assert.equal(room.room.messages.at(-1).id, room.room.nextId - 1);

for (let i = 100; room.room.participants.length < MAX_PARTICIPANTS; i++)
  await room.subscribe({ tabId: i, name: `Agent ${i}` });
await assert.rejects(room.subscribe({ tabId: 500, name: 'Extra' }), /at most/);

// A reload restores the saved room exactly; unsupported versions are refused.
const reloaded = new RoomModel(storage, () => {});
await reloaded.load();
assert.deepEqual(reloaded.room, room.room);
const saved = record;
record = { ...saved, version: 2 };
await assert.rejects(new RoomModel(storage, () => {}).load(), /Unsupported/);
record = { ...saved, value: { ...saved.value, messages: [{ id: 0 }] } };
await assert.rejects(new RoomModel(storage, () => {}).load(), /Invalid/);
record = saved;

// The longest delivery stays within the terminal's 8 KiB input including Enter.
const longest = {
  id: 999999,
  tabId: 99999,
  author: 'é'.repeat(128),
  text: 'é'.repeat(MAX_MESSAGE_BYTES / 2),
  at: new Date().toISOString(),
};
const fullRoom = Array.from({ length: MAX_PARTICIPANTS }, (_, i) => ({
  tabId: Number.MAX_SAFE_INTEGER - i,
  name: '😀'.repeat(64),
}));
const text = deliveryText(
  { tabId: 99999, name: 'é'.repeat(128) },
  longest,
  {
    tabId: 99999,
    name: 'é'.repeat(128),
  },
  fullRoom,
);
for (const { tabId } of fullRoom) assert.ok(text.includes(`(tab ${tabId})`));
assert.ok(text.includes(longest.text));
assert.ok(new TextEncoder().encode(text).length <= 8191);
assert.match(text, /ongleet room post 99999 --text/);
console.log(`Meeting room model checks passed (${writes} writes).`);
