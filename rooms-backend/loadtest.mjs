// Load test: N rooms x M members, measuring real wire traffic.
// "Received" on the clients is what the host pays for (server egress).
//
//   node loadtest.mjs
//   ROOMS=100 MEMBERS=5 IDLE_SECONDS=60 ROOM_URL=ws://127.0.0.1:8080/ws \
//     node loadtest.mjs
const URL = process.env.ROOM_URL ?? 'ws://127.0.0.1:8080/ws';
const ROOMS = Number(process.env.ROOMS ?? 100);
const MEMBERS = Number(process.env.MEMBERS ?? 5);
const IDLE_SECONDS = Number(process.env.IDLE_SECONDS ?? 60);

const AVATAR_ID = '12345/avatar-PLACEHOLDER-1';
const NAMES = ['Сигма', 'Навальный', 'Билли', 'Петрович', 'Oleg'];

const counters = {
  receivedFrames: 0,
  receivedBytes: 0,
  sentBytes: 0,
  byType: {},
};

function snapshot() {
  return {
    receivedFrames: counters.receivedFrames,
    receivedBytes: counters.receivedBytes,
    sentBytes: counters.sentBytes,
    byType: { ...counters.byType },
  };
}

function diff(a, b) {
  const byType = {};
  for (const [type, bytes] of Object.entries(b.byType)) {
    const delta = bytes - (a.byType[type] ?? 0);
    if (delta !== 0) byType[type] = delta;
  }
  return {
    receivedFrames: b.receivedFrames - a.receivedFrames,
    receivedBytes: b.receivedBytes - a.receivedBytes,
    sentBytes: b.sentBytes - a.sentBytes,
    byType,
  };
}

function connect() {
  const ws = new WebSocket(URL);
  const queue = [];
  const waiters = [];
  ws.addEventListener('message', (event) => {
    const bytes = Buffer.byteLength(event.data);
    counters.receivedFrames += 1;
    counters.receivedBytes += bytes;
    const message = JSON.parse(event.data);
    counters.byType[message.t] = (counters.byType[message.t] ?? 0) + bytes;
    const index = waiters.findIndex((w) => w.predicate(message));
    if (index >= 0) waiters.splice(index, 1)[0].resolve(message);
    else queue.push(message);
  });
  const waitFor = (predicate, label) =>
    new Promise((resolve, reject) => {
      const index = queue.findIndex(predicate);
      if (index >= 0) return resolve(queue.splice(index, 1)[0]);
      const timer = setTimeout(
        () => reject(new Error(`timeout: ${label}`)),
        30000,
      );
      waiters.push({
        predicate,
        resolve: (m) => {
          clearTimeout(timer);
          resolve(m);
        },
      });
    });
  const opened = new Promise((resolve, reject) => {
    ws.addEventListener('open', resolve, { once: true });
    ws.addEventListener('error', reject, { once: true });
  });
  const send = (message) => {
    const text = JSON.stringify(message);
    counters.sentBytes += Buffer.byteLength(text);
    ws.send(text);
  };
  return { ws, opened, waitFor, send };
}

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

const rooms = Array.from({ length: ROOMS }, () => ({ code: null, host: null }));

async function createHost(room) {
  const c = connect();
  await c.opened;
  c.send({ t: 'hello', code: '', name: NAMES[0], avatar_id: AVATAR_ID });
  const joined = await c.waitFor((m) => m.t === 'joined', 'host');
  room.code = joined.code;
  room.host = c;
}

console.log(`creating ${ROOMS} rooms...`);
for (let offset = 0; offset < ROOMS; offset += 20) {
  await Promise.all(rooms.slice(offset, offset + 20).map(createHost));
}

const listeners = [];
for (const room of rooms) {
  const crew = [];
  for (let i = 1; i < MEMBERS; i += 1) {
    const c = connect();
    crew.push(
      (async () => {
        await c.opened;
        c.send({
          t: 'hello',
          code: room.code,
          name: NAMES[i],
          avatar_id: AVATAR_ID,
        });
        await c.waitFor((m) => m.t === 'joined', 'listener');
        return c;
      })(),
    );
  }
  listeners.push(...(await Promise.all(crew)));
}

const everyone = [...rooms.map((r) => r.host), ...listeners];
const joinedSnapshot = snapshot();
console.log(
  `${ROOMS} rooms x ${MEMBERS} = ${everyone.length} connections up; ` +
    `join cost ${(joinedSnapshot.receivedBytes / 1024).toFixed(0)} KB egress`,
);

// One track per room, exactly as playback start does.
const playAll = () => {
  for (const room of rooms) {
    room.host.send({
      t: 'control',
      state: {
        track_id: '12345678',
        title: 'Название трека',
        artists: 'Исполнитель',
        duration_ms: 214000,
        playing: true,
        position_ms: 12000,
      },
    });
  }
};

// Clients probe for the clock every 30 s, as the app does.
const pinger = setInterval(() => {
  for (const c of everyone) {
    c.send({ t: 'ping', n: Date.now() % 100000, rtt_ms: 40 });
  }
}, 30_000);

playAll();
// Let the one-time latency report of every member land before measuring.
await sleep(35_000);

const idleStart = snapshot();
await sleep(IDLE_SECONDS * 1000);
const idle = diff(idleStart, snapshot());

const songStart = snapshot();
playAll();
await sleep(3_000);
const song = diff(songStart, snapshot());

const elapsedIdle = IDLE_SECONDS;
const perHour = (bytes) => (bytes / elapsedIdle) * 3600;
const egressHour = perHour(idle.receivedBytes);
const ingressHour = perHour(idle.sentBytes);
const totalHour = egressHour + ingressHour;
const mb = (bytes) => (bytes / 1024 ** 2).toFixed(2);
const clients = everyone.length;

console.log(
  `\n=== idle: ${ROOMS} rooms, ${clients} clients, ${elapsedIdle}s ===`,
);
console.log(
  `egress  ${(egressHour / 1024).toFixed(1)} KB/h ` +
    `(${(egressHour / clients).toFixed(0)} B/h per client)`,
);
console.log(
  `ingress ${(ingressHour / 1024).toFixed(1)} KB/h ` +
    `(${(ingressHour / clients).toFixed(0)} B/h per client)`,
);
console.log(`frames by type: ${JSON.stringify(idle.byType)}`);
console.log(
  `both ways: ${(totalHour / 1024).toFixed(1)} KB/h ` +
    `= ${mb(totalHour * 24 * 30)} MB per 30 days of 24/7 uptime`,
);
console.log(
  `1 GB lasts ${(1024 ** 3 / totalHour / 24).toFixed(1)} days of 24/7 with ` +
    `all ${clients} clients connected`,
);
console.log(
  `1 GB = ${(1024 ** 3 / (totalHour / clients) / 1000).toFixed(0)}k client-hours`,
);

const songPerListenerBytes = song.receivedBytes / (clients - ROOMS); // hosts get none
const songHourBytes = songPerListenerBytes * 15 * (clients - ROOMS);
const totalHourBytes = totalHour; // already bytes/hour
console.log(`\n=== one track change in every room ===`);
console.log(
  `egress ${(song.receivedBytes / 1024).toFixed(1)} KB for ${ROOMS} rooms ` +
    `(${(song.receivedBytes / ROOMS / 1024).toFixed(2)} KB per room, ` +
    `${songPerListenerBytes.toFixed(0)} B per listener)`,
);
console.log(
  `at 15 songs/hour: ${(songHourBytes / 1024).toFixed(1)} KB/h ` +
    `(${mb(songHourBytes * 24 * 30)} MB per 30 days) ` +
    `= ${((songHourBytes / totalHourBytes) * 100).toFixed(1)}% of idle traffic`,
);

for (const c of everyone) c.ws.close();
process.exit(0);
