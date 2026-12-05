// End-to-end smoke test for the room server protocol.
const URL = process.env.ROOM_URL ?? 'ws://127.0.0.1:8080/ws';

function connect() {
  const ws = new WebSocket(URL);
  const queue = [];
  const waiters = [];
  ws.addEventListener('message', (event) => {
    const message = JSON.parse(event.data);
    const waiter = waiters.findIndex((w) => w.predicate(message));
    if (waiter >= 0) {
      const [w] = waiters.splice(waiter, 1);
      w.resolve(message);
    } else {
      queue.push(message);
    }
  });
  const waitFor = (predicate, label) =>
    new Promise((resolve, reject) => {
      const index = queue.findIndex(predicate);
      if (index >= 0) return resolve(queue.splice(index, 1)[0]);
      const timer = setTimeout(
        () => reject(new Error(`timeout waiting for ${label}`)),
        5000,
      );
      waiters.push({
        predicate,
        resolve: (message) => {
          clearTimeout(timer);
          resolve(message);
        },
      });
    });
  const opened = new Promise((resolve, reject) => {
    ws.addEventListener('open', resolve, { once: true });
    ws.addEventListener('error', reject, { once: true });
  });
  return { ws, opened, waitFor };
}

function send(ws, message) {
  ws.send(JSON.stringify(message));
}

const assert = (condition, label) => {
  if (!condition) throw new Error(`assertion failed: ${label}`);
  console.log(`ok - ${label}`);
};

const host = connect();
await host.opened;
send(host.ws, {
  t: 'hello',
  v: 1,
  code: '',
  name: 'Host',
  avatar_id: '4f0f2a1b-9c3d',
});
const hostJoined = await host.waitFor(
  (m) => m.t === 'joined',
  'host joined',
);
assert(hostJoined.role === 'host', 'creator is host');
assert(/^[0-9A-HJKMNP-TV-Z]{8}$/.test(hostJoined.code), 'base32 code');
assert(typeof hostJoined.host_token === 'string', 'host token issued');
assert(
  hostJoined.members[0].avatar_id === '4f0f2a1b-9c3d',
  'avatar id is echoed to members',
);

const listener = connect();
await listener.opened;
send(listener.ws, {
  t: 'hello',
  code: hostJoined.code,
  name: 'Guest',
  avatar_id: 'https://evil.example/pixel.png',
});
const listenerJoined = await listener.waitFor(
  (m) => m.t === 'joined',
  'listener joined',
);
assert(listenerJoined.role === 'listener', 'joiner is listener');
assert(listenerJoined.host_token === undefined, 'token not leaked');
const guest = listenerJoined.members.find((m) => m.name === 'Guest');
assert(guest.avatar_id === undefined, 'a URL is not accepted as an id');

await host.waitFor(
  (m) => m.t === 'members' && m.members.length === 2,
  'member broadcast',
);

// Latency rides on the clock probe: the client reports its own round trip.
send(host.ws, { t: 'ping', n: 1 });
await host.waitFor((m) => m.t === 'pong' && m.n === 1, 'pong');
send(host.ws, { t: 'ping', n: 2, rtt_ms: 42 });
const latency = await host.waitFor((m) => m.t === 'latency', 'latency');
const hostEntry = latency.entries.find((e) => e.id === hostJoined.self_id);
assert(hostEntry?.ms === 42, 'latency reported in a tiny frame');
assert(
  !('members' in latency),
  'latency frame does not resend names or avatars',
);

send(host.ws, {
  t: 'control',
  state: {
    track_id: '42',
    title: 'Song',
    artists: 'Artist',
    duration_ms: 200000,
    playing: true,
    position_ms: 5000,
  },
});
const state = await listener.waitFor((m) => m.t === 'state', 'state');
assert(state.state.track_id === '42', 'track reaches listener');
assert(state.state.version === 1, 'version starts at one');
assert(state.state.updated_at >= 0, 'server stamped the snapshot');

send(listener.ws, { t: 'ping', n: 7 });
const pong = await listener.waitFor((m) => m.t === 'pong' && m.n === 7, 'pong');
assert(typeof pong.server_ms === 'number', 'pong carries server clock');

send(listener.ws, {
  t: 'control',
  state: {
    track_id: '99',
    title: 'Hijack',
    artists: '',
    duration_ms: 1000,
    playing: true,
    position_ms: 0,
  },
});
const rejected = await listener.waitFor((m) => m.t === 'error', 'not_host');
assert(rejected.code === 'not_host', 'listener cannot control');

// Host loss freezes the room instead of leaving listeners running.
host.ws.close();
const frozen = await listener.waitFor(
  (m) => m.t === 'state' && m.state.playing === false,
  'freeze on host loss',
);
assert(frozen.state.track_id === '42', 'frozen state is the last track');

listener.ws.close();

// Version handshake: a future protocol is refused with a reason, and a build
// from before the field existed (no `v`) is treated as version 1.
const future = connect();
await future.opened;
send(future.ws, { t: 'hello', v: 99, code: '', name: 'Future' });
const refused = await future.waitFor((m) => m.t === 'error', 'version refusal');
assert(refused.code === 'client_too_new', 'unknown protocol is refused');

const legacy = connect();
await legacy.opened;
send(legacy.ws, { t: 'hello', code: '', name: 'Legacy', avatar_id: '' });
const legacyJoined = await legacy.waitFor(
  (m) => m.t === 'joined',
  'legacy joined',
);
assert(typeof legacyJoined.code === 'string', 'missing v counts as version 1');
legacy.ws.close();
future.ws.close();

// The inbound frame ceiling. The largest legitimate frame is the host's queue
// window (~8 KB with long titles), so anything well past that is refused. The
// socket is dropped, so nothing joins.
const huge = connect();
await huge.opened;
const hugeClosed = new Promise((resolve) => {
  huge.ws.addEventListener('close', () => resolve(true), { once: true });
  send(huge.ws, { t: 'hello', v: 1, code: '', name: 'x'.repeat(32 * 1024) });
});
assert(await hugeClosed, 'an oversized frame closes the socket');

console.log('smoke test passed');
// Let the sockets finish closing; exiting during close trips a libuv assert.
setTimeout(() => process.exit(0), 300);
