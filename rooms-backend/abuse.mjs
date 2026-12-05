// Checks the abuse guards: an idle socket that never says hello must not be
// held forever, and a frame flooder must be disconnected.
import { createRequire } from 'node:module';
const WebSocket = createRequire(import.meta.url)('ws');

const URL = process.env.ROOM_URL ?? 'ws://127.0.0.1:8080/ws';
const assert = (ok, label) => {
  if (!ok) throw new Error(`FAILED: ${label}`);
  console.log(`ok - ${label}`);
};

function open(sendHello) {
  const ws = new WebSocket(URL);
  ws.on('open', () => {
    if (sendHello) ws.send(JSON.stringify({ t: 'hello', code: '', name: 'X' }));
  });
  return ws;
}

// A cut is either a close frame or silence: the server closed its side, but a
// proxy can keep the client's socket alive while it drains what we sent.
const flooderClosedOk = ({ closed, answered }) => closed || answered === false;

// 1. Frame flood: a joined client that spams must be cut off. Over a proxy the
// TCP close may never reach us (Suga keeps the socket while draining its
// buffer), so detect the cut the way the server makes it: it stops answering.
const flooder = open(true);
let floodPongs = 0;
const flooderCut = await new Promise((resolve) => {
  flooder.on('message', (data) => {
    const message = JSON.parse(data);
    if (message.t === 'pong') {
      floodPongs += 1;
      return;
    }
    if (message.t !== 'joined') return;
    let sent = 0;
    const burst = setInterval(() => {
      for (let i = 0; i < 40; i += 1) {
        if (flooder.readyState !== WebSocket.OPEN) break;
        flooder.send(JSON.stringify({ t: 'ping', n: (sent += 1) }));
      }
    }, 50);
    flooder.on('close', () => {
      clearInterval(burst);
      resolve({ sent, closed: true });
    });
    // Stop flooding, let the server settle, then probe it once. A live
    // connection answers; a cut one stays silent.
    setTimeout(() => {
      clearInterval(burst);
      const before = floodPongs;
      flooder.send(JSON.stringify({ t: 'ping', n: 999_999 }));
      setTimeout(
        () => resolve({ sent, closed: false, answered: floodPongs > before }),
        4000,
      );
    }, 3000);
  });
  setTimeout(() => resolve({ sent: 0, closed: false, answered: true }), 15000);
});
assert(flooderClosedOk(flooderCut), 'flooder is cut off');
assert(flooderCut.sent > 8, `flooder sent ${flooderCut.sent} frames before the cut`);

// 2. Honest client keeps working.
const honest = open(true);
const joined = await new Promise((resolve, reject) => {
  honest.on('message', (d) => {
    const m = JSON.parse(d);
    if (m.t === 'joined') resolve(m);
  });
  honest.on('error', reject);
  setTimeout(() => reject(new Error('honest client never joined')), 8000);
});
assert(typeof joined.code === 'string', 'honest client still joins');
honest.send(JSON.stringify({ t: 'ping', n: 1 }));
await new Promise((r) => setTimeout(r, 500));
assert(honest.readyState === WebSocket.OPEN, 'honest client survives');

// 3. Idle sockets are dropped without hello (3 s timeout).
const idle = open(false);
const idleClosed = await new Promise((resolve) => {
  idle.on('close', () => resolve(true));
  setTimeout(() => resolve(false), 6000);
});
assert(idleClosed, 'idle socket without hello is closed');

honest.close();
console.log('\nguards work');
process.exit(0);
