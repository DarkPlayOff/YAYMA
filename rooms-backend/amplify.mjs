// Measures what a hostile host can actually push to listeners now that
// broadcasts are budgeted per room.
import { createRequire } from 'node:module';
const WebSocket = createRequire(import.meta.url)('ws');

const URL = process.env.ROOM_URL ?? 'ws://127.0.0.1:8080/ws';
const LISTENERS = 3;
const SECONDS = 6;
const CONTROLS_PER_SEC = 4; // below the 8-frame per-connection budget

function open() {
  const ws = new WebSocket(URL);
  const state = { bytes: 0, frames: 0, code: null, joined: false };
  ws.on('message', (data) => {
    const bytes = Buffer.byteLength(data);
    const message = JSON.parse(data);
    if (message.t === 'joined') {
      state.code = message.code;
      state.joined = true;
    }
    if (message.t === 'state') {
      state.bytes += bytes;
      state.frames += 1;
    }
  });
  return { ws, state };
}

const host = open();
await new Promise((r) => host.ws.on('open', r));
host.ws.send(JSON.stringify({ t: 'hello', code: '', name: 'Host' }));
await new Promise((r) => setTimeout(r, 300));

const listeners = [];
for (let i = 0; i < LISTENERS; i += 1) {
  const l = open();
  await new Promise((r) => l.ws.on('open', r));
  l.ws.send(JSON.stringify({ t: 'hello', code: host.state.code, name: `L${i}` }));
  listeners.push(l);
}
await new Promise((r) => setTimeout(r, 500));

let sent = 0;
const timer = setInterval(() => {
  for (let i = 0; i < CONTROLS_PER_SEC; i += 1) {
    sent += 1;
    host.ws.send(
      JSON.stringify({
        t: 'control',
        state: {
          track_id: '1',
          title: 'T',
          artists: 'A',
          duration_ms: 200000,
          playing: true,
          // A different position every time, so nothing is deduplicated.
          position_ms: sent * 137,
        },
      }),
    );
  }
}, 1000);

await new Promise((r) => setTimeout(r, SECONDS * 1000));
clearInterval(timer);

const total = listeners.reduce((sum, l) => sum + l.state.bytes, 0);
const frames = listeners.reduce((sum, l) => sum + l.state.frames, 0);
console.log(
  `host sent ${sent} controls, listeners got ${frames} state frames ` +
    `(${total} B total, ${(total / SECONDS).toFixed(0)} B/s for ${LISTENERS})`,
);
const perRoom = (total / SECONDS) / listeners.length * 16;
console.log(
  `worst case with 15 listeners: ~${(perRoom / 1024).toFixed(1)} KB/s per room`,
);

for (const l of listeners) l.ws.close();
host.ws.close();
process.exit(0);
