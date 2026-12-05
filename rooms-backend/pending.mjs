// The pre-hello cap: sockets that never say hello must not be unbounded.
import { createRequire } from 'node:module';
const WebSocket = createRequire(import.meta.url)('ws');

const URL = process.env.ROOM_URL ?? 'ws://127.0.0.1:8080/ws';
const WANT = 700;

let open = 0;
const sockets = [];
for (let i = 0; i < WANT; i += 1) {
  const ws = new WebSocket(URL);
  ws.on('open', () => {
    open += 1;
  });
  ws.on('close', () => {
    open -= 1;
  });
  ws.on('error', () => {});
  sockets.push(ws);
}

// Sample before the 3 s hello timeout can free any slot, so this measures the
// cap and not the timeout: inside that window all 700 must still be waiting.
await new Promise((r) => setTimeout(r, 1500));
console.log(`opened ${WANT} sockets, ${open} still held without hello`);
if (open > 520 || open < 400) {
  throw new Error(`FAILED: pre-hello cap did not apply (${open})`);
}
console.log('ok - pre-hello sockets are capped');

for (const ws of sockets) ws.terminate();
process.exit(0);
