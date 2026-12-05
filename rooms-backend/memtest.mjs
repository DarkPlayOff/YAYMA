// Ramps the server to a connection count and holds it, for memory sampling.
// Requires `npm i ws`. On Windows the client runs out of ephemeral ports at
// ~15 800 connections no matter which source address it picks.
//   ROOMS=375 MEMBERS=16 HOLD_SECONDS=60 node memtest.mjs
import { createRequire } from 'node:module';
import net from 'node:net';

const WebSocket = createRequire(import.meta.url)('ws');

const URL = process.env.ROOM_URL ?? 'ws://127.0.0.1:8080/ws';
// The server accepts at most MAX_ROOMS (512) live rooms; asking for more just
// fails the extra hosts with rooms_exhausted.
const ROOMS = Number(process.env.ROOMS ?? 512);
// A room holds at most MAX_MEMBERS (16); asking for more just fails the rest.
const MEMBERS = Number(process.env.MEMBERS ?? 16);
const HOLD_SECONDS = Number(process.env.HOLD_SECONDS ?? 30);
const PORTS_PER_SOURCE = 14000; // leave slack below 16384
const BATCH = Number(process.env.BATCH ?? 2000);

const AVATAR_ID = '12345/avatar-PLACEHOLDER-1';
const NAME = 'Участник';

const sockets = new Set();
let opened = 0;
let failed = 0;
let sourceIndex = 2;
let usedFromSource = 0;

function nextSource() {
  if (usedFromSource >= PORTS_PER_SOURCE) {
    sourceIndex += 1;
    usedFromSource = 0;
  }
  usedFromSource += 1;
  return `127.0.${(sourceIndex >> 8) & 0xff}.${sourceIndex & 0xff}`;
}

function open(code) {
  return new Promise((resolve) => {
    const localAddress = nextSource();
    const ws = new WebSocket(URL, {
      perMessageDeflate: false,
      createConnection: (opts) => net.connect({ ...opts, localAddress }),
    });
    sockets.add(ws);
    let settled = false;
    const finish = (ok, joinedCode) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      if (ok) opened += 1;
      else {
        failed += 1;
        sockets.delete(ws);
        ws.terminate();
      }
      resolve(ok ? joinedCode : null);
    };
    const timer = setTimeout(() => finish(false), 30000);
    ws.on('open', () => {
      ws.send(
        JSON.stringify({ t: 'hello', code, name: NAME, avatar_id: AVATAR_ID }),
      );
    });
    ws.on('message', (data) => {
      try {
        const message = JSON.parse(data);
        if (message.t === 'joined') finish(true, message.code);
      } catch {
        // ignore
      }
    });
    ws.on('error', () => finish(false));
    ws.on('close', () => {
      if (!settled) finish(false);
    });
  });
}

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const t0 = Date.now();
const elapsed = () => ((Date.now() - t0) / 1000).toFixed(1);

console.log(`creating ${ROOMS} rooms...`);
const codes = [];
for (let offset = 0; offset < ROOMS; offset += BATCH) {
  const batch = await Promise.all(
    Array.from({ length: Math.min(BATCH, ROOMS - offset) }, () => open('')),
  );
  for (const code of batch) if (code) codes.push(code);
  console.log(
    `  ${opened} ok, ${failed} failed, ${elapsed()}s, src=127.0.0.${sourceIndex}`,
  );
}

console.log(`filling ${codes.length} rooms to ${MEMBERS}...`);
const wanted = codes.length * (MEMBERS - 1);
let started = 0;
while (started < wanted) {
  const chunk = [];
  for (let i = 0; i < BATCH && started < wanted; i += 1, started += 1) {
    const code = codes[Math.floor(started / (MEMBERS - 1))];
    chunk.push(open(code));
  }
  await Promise.all(chunk);
  console.log(
    `  ${opened} ok, ${failed} failed, ${elapsed()}s, sockets=${sockets.size}`,
  );
  if (failed > 20000) {
    console.log('too many failures, stopping');
    break;
  }
}

console.log(
  `\nPEAK ${opened} live sockets (${failed} failed) after ${elapsed()}s`,
);
console.log(`holding ${HOLD_SECONDS}s...`);
// The server drops a connection that sends nothing for 90 s, so keep them
// alive like the real clients do, or a long hold measures a shrinking set.
const keepalive = setInterval(() => {
  for (const ws of sockets) {
    if (ws.readyState === ws.OPEN) ws.send(JSON.stringify({ t: 'ping', n: 1 }));
  }
}, 30_000);
await sleep(HOLD_SECONDS * 1000);
clearInterval(keepalive);

console.log('closing...');
for (const ws of sockets) ws.terminate();
await sleep(3000);
process.exit(0);
