// End-to-end check of the room queue: publish, request, approve, and the
// open-edit switch that skips approval.
import { createRequire } from 'node:module';
const WebSocket = createRequire(import.meta.url)('ws');

const URL = process.env.ROOM_URL ?? 'ws://127.0.0.1:8080/ws';

function connect() {
  const ws = new WebSocket(URL);
  const frames = [];
  const waiters = [];
  ws.on('message', (data) => {
    const message = JSON.parse(data);
    const index = waiters.findIndex((w) => w.predicate(message));
    if (index >= 0) waiters.splice(index, 1)[0].resolve(message);
    else frames.push(message);
  });
  const waitFor = (predicate, label, timeout = 8000) =>
    new Promise((resolve, reject) => {
      const index = frames.findIndex(predicate);
      if (index >= 0) return resolve(frames.splice(index, 1)[0]);
      const timer = setTimeout(() => reject(new Error(`timeout: ${label}`)), timeout);
      waiters.push({
        predicate,
        resolve: (message) => {
          clearTimeout(timer);
          resolve(message);
        },
      });
    });
  const opened = new Promise((resolve, reject) => {
    ws.on('open', resolve);
    ws.on('error', reject);
  });
  return { ws, opened, waitFor, send: (m) => ws.send(JSON.stringify(m)) };
}

const assert = (ok, label) => {
  if (!ok) throw new Error(`FAILED: ${label}`);
  console.log(`ok - ${label}`);
};

const track = (id, title) => ({
  track_id: id,
  title,
  artists: 'Artist',
  duration_ms: 200000,
});

const host = connect();
await host.opened;
host.send({ t: 'hello', v: 1, code: '', name: 'Host' });
const created = await host.waitFor((m) => m.t === 'joined', 'created');

const listener = connect();
await listener.opened;
listener.send({ t: 'hello', v: 1, code: created.code, name: 'Guest' });
const joined = await listener.waitFor((m) => m.t === 'joined', 'joined');
assert(joined.role === 'listener', 'listener joined');
assert(joined.self_id > 0, 'listener knows its own id');

host.send({
  t: 'queue',
  queue: { items: [track('1', 'One'), track('2', 'Two')], index: 0, start: 0, total: 2, open_edit: false },
});
const published = await listener.waitFor((m) => m.t === 'queue', 'queue');
assert(published.queue.items.length === 2, 'listener sees the queue');

listener.send({ t: 'queue', queue: { items: [], index: 0, open_edit: false } });
const notHost = await listener.waitFor((m) => m.t === 'error', 'not_host');
assert(notHost.code === 'not_host', 'listener cannot publish the queue');

listener.send({ t: 'queueop', op: { kind: 'remove', track_id: '2' } });
const request = await host.waitFor((m) => m.t === 'queuerequest', 'request');
assert(request.from_id === joined.self_id, 'request carries the sender');
assert(
  request.op.kind === 'remove' && request.op.track_id === '2',
  'request carries the op',
);

host.send({ t: 'queueresolve', id: request.id, accept: true });
const resolved = await listener.waitFor((m) => m.t === 'queueresolved', 'resolved');
assert(resolved.accept === true, 'requester is told the edit was accepted');

host.send({
  t: 'queue',
  queue: { items: [track('1', 'One')], index: 0, start: 0, total: 1, open_edit: true },
});
const open = await listener.waitFor(
  (m) => m.t === 'queue' && m.queue.open_edit === true,
  'open edit',
);
assert(open.queue.items.length === 1, 'host republished after the switch');

listener.send({ t: 'queueop', op: { kind: 'add', item: track('3', 'Three') } });
const addRequest = await host.waitFor((m) => m.t === 'queuerequest', 'add request');
assert(addRequest.op.kind === 'add', 'open mode still routes through the host');

// The per-connection frame budget is 8/s, so fill the inbox at a rate a real
// client could actually sustain.
for (let i = 0; i < 10; i += 1) {
  listener.send({ t: 'queueop', op: { kind: 'add', item: track(`9${i}`, 'X') } });
  await new Promise((r) => setTimeout(r, 200));
}
const busy = await listener.waitFor(
  (m) => m.t === 'error' && m.code === 'queue_busy',
  'queue_busy',
);
assert(busy.code === 'queue_busy', 'the host inbox is capped');

console.log('\nqueue protocol passed');
process.exit(0);
