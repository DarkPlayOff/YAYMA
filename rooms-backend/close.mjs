// A socket the server removed must actually close. Before, the registry
// dropped it from the member map but the reader loop kept running, so a client
// that ignored the `closed` frame and kept pinging held a socket forever.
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
  const closed = new Promise((resolve) => {
    ws.on('close', () => resolve(true));
    setTimeout(() => resolve(false), 5000);
  });
  return { ws, opened, closed, waitFor, send: (m) => ws.send(JSON.stringify(m)) };
}

const assert = (ok, label) => {
  if (!ok) throw new Error(`FAILED: ${label}`);
  console.log(`ok - ${label}`);
};

// Host closes the room; the listener keeps pinging so an idle timeout cannot
// be what ends its socket.
const host = connect();
await host.opened;
host.send({ t: 'hello', v: 1, code: '', name: 'Host' });
const created = await host.waitFor((m) => m.t === 'joined', 'created');

const listener = connect();
await listener.opened;
listener.send({ t: 'hello', v: 1, code: created.code, name: 'Guest' });
await listener.waitFor((m) => m.t === 'joined', 'joined');

const pinger = setInterval(() => {
  if (listener.ws.readyState === WebSocket.OPEN) listener.send({ t: 'ping', n: 1 });
}, 300);

const closedFrame = listener.waitFor((m) => m.t === 'closed', 'closed frame');
host.send({ t: 'close' });
assert((await closedFrame).reason === 'room_closed', 'listener is told why');
assert(await listener.closed, 'the removed socket is actually closed');
clearInterval(pinger);

// A host reconnect evicts the old socket; that one must close too.
const host2 = connect();
await host2.opened;
host2.send({ t: 'hello', v: 1, code: '', name: 'Host' });
const created2 = await host2.waitFor((m) => m.t === 'joined', 'created2');

const takeover = connect();
await takeover.opened;
takeover.send({
  t: 'hello',
  v: 1,
  code: created2.code,
  name: 'Host',
  host_token: created2.host_token,
});
const takeoverJoined = await takeover.waitFor((m) => m.t === 'joined', 'takeover');
assert(takeoverJoined.role === 'host', 'token reclaims the host slot');
assert(
  (await host2.waitFor((m) => m.t === 'closed', 'replaced')).reason === 'replaced',
  'the old host is told it was replaced',
);
assert(await host2.closed, 'the evicted socket is actually closed');
takeover.ws.close();

console.log('\nclose handling passed');
process.exit(0);
