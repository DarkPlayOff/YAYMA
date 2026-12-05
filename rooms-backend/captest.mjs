// Confirms the connection ceiling rejects with `server_busy` and that the
// slot is reused after a client leaves. Serve with `MAX_CONNECTIONS=5`.
import { createRequire } from 'node:module';
const WebSocket = createRequire(import.meta.url)('ws');

const URL = process.env.ROOM_URL ?? 'ws://127.0.0.1:8080/ws';
const MAX = Number(process.env.MAX_CONNECTIONS ?? 5);

function open(code) {
  return new Promise((resolve) => {
    const ws = new WebSocket(URL);
    let settled = false;
    const finish = (result) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      resolve({ ...result, ws });
    };
    const timer = setTimeout(() => finish({ kind: 'timeout' }), 10000);
    ws.on('open', () =>
      ws.send(JSON.stringify({ t: 'hello', code, name: 'X' })),
    );
    ws.on('message', (data) => {
      const message = JSON.parse(data);
      if (message.t === 'joined') finish({ kind: 'joined', code: message.code });
      if (message.t === 'error') finish({ kind: 'error', code: message.code });
      if (message.t === 'closed') finish({ kind: 'closed', reason: message.reason });
    });
    ws.on('error', () => finish({ kind: 'socket_error' }));
  });
}

const assert = (ok, label) => {
  if (!ok) throw new Error(`FAILED: ${label}`);
  console.log(`ok - ${label}`);
};

const host = await open('');
assert(host.kind === 'joined', 'host joins');
const code = host.code;

const listeners = [];
while (listeners.length < MAX - 1) {
  const l = await open(code);
  assert(l.kind === 'joined', `listener ${listeners.length + 1} joins`);
  listeners.push(l);
}

const rejected = await open(code);
console.log('  6th result:', rejected.kind, rejected.code ?? rejected.reason ?? '');
assert(rejected.kind === 'error', 'extra listener is rejected');
assert(rejected.code === 'server_busy', `rejected with server_busy (${rejected.code})`);

// A new room at capacity must also be refused.
const newRoom = await open('');
assert(
  newRoom.kind === 'error' && newRoom.code === 'server_busy',
  'creating a room at capacity is refused',
);

// Freeing a slot lets the next client in.
listeners[0].ws.close();
await new Promise((r) => setTimeout(r, 300));
const retry = await open(code);
assert(retry.kind === 'joined', 'slot is reused after a leave');

for (const client of [host, ...listeners.slice(1), retry]) client.ws.close();
console.log('\ncap works');
process.exit(0);
