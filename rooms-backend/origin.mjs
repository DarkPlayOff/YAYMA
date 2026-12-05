// The WS endpoint must refuse a browser page from another site and keep
// working for the native app, which sends no Origin.
import { createRequire } from 'node:module';
const WebSocket = createRequire(import.meta.url)('ws');

const URL = process.env.ROOM_URL ?? 'ws://127.0.0.1:8080/ws';
const ALLOWED = process.env.ALLOWED_ORIGIN; // set by the caller for the allowlist run

const assert = (ok, label) => {
  if (!ok) throw new Error(`FAILED: ${label}`);
  console.log(`ok - ${label}`);
};

function attempt(origin) {
  const ws = new WebSocket(URL, origin ? { headers: { Origin: origin } } : {});
  return new Promise((resolve) => {
    ws.on('open', () => {
      ws.send(JSON.stringify({ t: 'hello', v: 1, code: '', name: 'Guest' }));
      ws.on('message', (data) => {
        if (JSON.parse(data).t === 'joined') {
          ws.close();
          resolve('joined');
        }
      });
    });
    ws.on('unexpected-response', (_req, res) => resolve(res.statusCode));
    ws.on('error', (error) => resolve(error.message));
  });
}

assert((await attempt('https://evil.example')) === 403, 'a foreign browser origin is refused');
assert((await attempt(null)) === 'joined', 'a native client without Origin still joins');
if (ALLOWED) {
  assert((await attempt(ALLOWED)) === 'joined', 'a listed origin is accepted');
}

console.log('\norigin handling passed');
process.exit(0);
