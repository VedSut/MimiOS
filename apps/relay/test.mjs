// Проверка посредника: node test.mjs http://127.0.0.1:8787 (npx wrangler dev) или настоящий адрес
import assert from "node:assert";
import { randomBytes } from "node:crypto";
import http from "node:http";
import https from "node:https";

const base = new URL(process.argv[2] ?? "http://127.0.0.1:8787");
const room = () => randomBytes(32).toString("base64url");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

/** маленький клиент WebSocket: встроенный в Node не даёт поставить заголовок и всегда шлёт Origin */
function open(path, headers = {}) {
  return new Promise((done, fail) => {
    const req = (base.protocol === "https:" ? https : http).request(new URL(path, base), { headers: { Connection: "Upgrade", Upgrade: "websocket", "Sec-WebSocket-Version": 13, "Sec-WebSocket-Key": randomBytes(16).toString("base64"), ...headers } });
    req.on("response", (r) => { r.resume(); done({ code: r.statusCode }); });
    req.on("error", fail);
    req.on("upgrade", (r, s, head) => {
      let buf = head; const got = [], waits = []; let closed = false;
      const put = (x) => (waits.length ? waits.shift()(x) : got.push(x));
      const eat = () => {
        for (;;) {
          if (buf.length < 2) return;
          let n = buf[1] & 127, at = 2;
          if (n === 126) { if (buf.length < 4) return; n = buf.readUInt16BE(2); at = 4; } else if (n === 127) { if (buf.length < 10) return; n = Number(buf.readBigUInt64BE(2)); at = 10; }
          if (buf.length < at + n) return;
          const op = buf[0] & 15, d = buf.subarray(at, at + n);
          buf = buf.subarray(at + n);
          if (op === 1) put(d.toString()); else if (op === 2 || op === 0) put(Buffer.from(d)); else if (op === 8) { closed = true; put(null); s.end(); }
        }
      };
      const send = (d, op = typeof d === "string" ? 1 : 2) => {
        d = Buffer.from(d);
        const h = d.length < 126 ? Buffer.from([128 | op, 128 | d.length]) : d.length < 65536 ? Buffer.from([128 | op, 254, d.length >> 8, d.length & 255]) : Buffer.concat([Buffer.from([128 | op, 255]), (() => { const b = Buffer.alloc(8); b.writeBigUInt64BE(BigInt(d.length)); return b; })()]);
        s.write(Buffer.concat([h, Buffer.alloc(4), d])); // маска из нулей: данные не меняет
      };
      s.on("data", (d) => { buf = Buffer.concat([buf, d]); eat(); });
      s.on("error", () => {}); s.on("close", () => { if (!closed) { closed = true; put(null); } });
      eat();
      done({ code: 101, send, close: () => send(Buffer.from([3, 232]), 8), kill: () => s.destroy(), next: (ms = 8000) => (got.length ? Promise.resolve(got.shift()) : new Promise((ok, no) => { const t = setTimeout(() => no(new Error("тишина")), ms); waits.push((x) => { clearTimeout(t); ok(x); }); })) });
    });
    req.end();
  });
}
const pcOf = (r) => open("/1/pc", { "X-Mimi-Room": r });
const phoneOf = (r) => open("/1/phone", { "X-Mimi-Room": r });
async function pair(r, pc) { const a = await phoneOf(r); assert.equal(a.code, 101); const n = await pc.next(); const b = await open("/1/pc/" + n, { "X-Mimi-Room": r }); assert.equal(b.code, 101); assert.equal(await a.next(), "go"); return [a, b, n]; }

const r = room();
// мусор и чужие
assert.equal((await open("/")).code, 404);
assert.equal((await open("/1/phone/" + crypto.randomUUID(), { "X-Mimi-Room": r })).code, 404);
assert.equal((await open("/1/pc", { "X-Mimi-Room": "short" })).code, 400);
assert.equal((await open("/1/pc", { "X-Mimi-Room": r, Origin: "https://example.com" })).code, 403);
assert.equal((await phoneOf(r)).code, 404, "компьютера нет");
const pc = await pcOf(r);
assert.equal(pc.code, 101);
assert.equal((await phoneOf(room())).code, 404, "в чужую комнату не попасть");
pc.send("ping"); assert.equal(await pc.next(), "pong");

// обмен в обе стороны и подтверждения
const [a, b, n] = await pair(r, pc);
assert.equal((await open("/1/pc/" + n, { "X-Mimi-Room": r })).code, 404, "вызов уже принят");
assert.equal((await open("/1/pc/" + n, { "X-Mimi-Room": room() })).code, 404, "вызов из другой комнаты");
const big = randomBytes(262_200);
a.send(big); assert.deepEqual(await b.next(), big);
b.send(Buffer.from([1, 2])); assert.deepEqual(await a.next(), Buffer.from([1, 2]));
b.send("a262200"); assert.equal(await a.next(), "a262200");
// два соединения сразу не мешают друг другу
const [a2, b2] = await pair(r, pc);
a2.send(Buffer.from("второе")); a.send(Buffer.from("первое"));
assert.equal((await b2.next()).toString(), "второе"); assert.equal((await b.next()).toString(), "первое");
// одна сторона ушла, другая узнаёт; обрыв без прощания — тоже
a.close(); assert.equal(await b.next(), null);
b2.kill(); assert.equal(await a2.next(), null);
// посторонние слова рвут соединение
const [a3, b3] = await pair(r, pc);
a3.send("что угодно"); assert.equal(await b3.next(), null);
// слишком большое
const [a4, b4] = await pair(r, pc);
a4.send(randomBytes(600_000)); assert.equal(await b4.next(), null);
// компьютер переподключился: прежнее соединение закрыто, вызовы идут в новое
const pc2 = await pcOf(r);
assert.equal(await pc.next(), null);
const [a5, b5] = await pair(r, pc2);
// больше восьми соединений в комнату не пускаем
const more = [];
for (let i = 0; i < 7; i++) { const x = await phoneOf(r); assert.equal(x.code, 101); more.push(x); }
assert.equal((await phoneOf(r)).code, 429);
// компьютер ушёл: принятое соединение живёт дальше, непринятые закрыты сразу
pc2.close();
for (const x of more) assert.equal(await x.next(), null);
a5.send(Buffer.from([9])); assert.deepEqual(await b5.next(), Buffer.from([9]));
for (const x of [a5, b5]) x.close();
await sleep(300);
assert.equal((await phoneOf(r)).code, 404, "компьютер отключился");
console.log("посредник: всё в порядке");
process.exit(0);
