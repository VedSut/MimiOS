// Посредник для связи телефона с компьютером вне дома. Описание — ../phone/PROTOCOL.md, раздел «Вне дома».
//
// Обе стороны приходят сюда сами, исходящим соединением. Посредник только пересылает байты: рукопожатие и шифр между телефоном
// и компьютером проходят внутри, ключей у него нет. Он ничего не хранит и не записывает.

import { DurableObject } from "cloudflare:workers";

const STREAMS = 8; // соединений с одного телефона: связь и файлы
const MESSAGE = 512 * 1024;
const WAIT = 20_000; // столько телефон ждёт, пока компьютер ответит на вызов

const no = (code) => new Response(null, { status: code });

export default {
  async fetch(req, env) {
    const m = /^\/1\/(pc|phone)(?:\/([0-9a-f-]{36}))?$/.exec(new URL(req.url).pathname);
    if (!m || (m[1] === "phone" && m[2])) return no(404);
    if (req.headers.get("Upgrade")?.toLowerCase() !== "websocket") return no(426);
    // браузеру здесь делать нечего: чужая страница не должна открывать соединения от имени посетителя
    if (req.headers.has("Origin")) return no(403);
    const room = req.headers.get("X-Mimi-Room") ?? "";
    if (!/^[\w-]{43}$/.test(room)) return no(400);
    const { success } = await env.GATE.limit({ key: req.headers.get("CF-Connecting-IP") ?? "" });
    if (!success) return no(429);
    const h = await crypto.subtle.digest("SHA-256", new TextEncoder().encode(room));
    const name = [...new Uint8Array(h)].map((b) => b.toString(16).padStart(2, "0")).join("");
    return env.ROOMS.get(env.ROOMS.idFromName(name)).fetch(req);
  },
};

/** Комната одного телефона. Метки соединений: pc — компьютер ждёт вызова, a:N — телефон, b:N — ответ компьютера на вызов N */
export class Room extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    // на проверку связи отвечает сама Cloudflare, комната при этом спит
    ctx.setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"));
  }

  open(tag) { return this.ctx.getWebSockets(tag).filter((w) => w.readyState === WebSocket.OPEN); }

  async fetch(req) {
    const [, , role, call] = new URL(req.url).pathname.split("/");
    const { 0: client, 1: server } = new WebSocketPair();
    if (role === "phone") {
      const pc = this.open("pc")[0];
      if (!pc) return no(404);
      let live = 0;
      for (const w of this.open("phone")) {
        const { n, at } = w.deserializeAttachment();
        if (Date.now() - at > WAIT && !this.open("b:" + n).length) shut(w, 1001); else live++;
      }
      if (live >= STREAMS) return no(429);
      const n = crypto.randomUUID();
      this.ctx.acceptWebSocket(server, ["phone", "a:" + n]);
      server.serializeAttachment({ n, at: Date.now(), to: "b:" + n });
      pc.send(n);
    } else if (call) {
      const phone = this.open("a:" + call)[0];
      if (!phone || this.open("b:" + call).length) return no(404);
      this.ctx.acceptWebSocket(server, ["b:" + call]);
      server.serializeAttachment({ n: call, to: "a:" + call });
      phone.send("go");
    } else {
      // прежнее соединение компьютера осталось от другой сети
      for (const w of this.open("pc")) shut(w, 4000);
      this.ctx.acceptWebSocket(server, ["pc"]);
    }
    return new Response(null, { status: 101, webSocket: client });
  }

  webSocketMessage(ws, m) {
    const at = ws.deserializeAttachment();
    const peer = at && this.open(at.to)[0];
    const good = typeof m === "string" ? /^a\d{1,15}$/.test(m) : m.byteLength <= MESSAGE;
    if (!peer || !good) return this.drop(ws, 1008);
    try { peer.send(m); } catch { this.drop(ws, 1001); }
  }
  webSocketClose(ws) { this.drop(ws, 1000); }
  webSocketError(ws) { this.drop(ws, 1001); }

  drop(ws, code) {
    const at = ws.deserializeAttachment();
    if (at) for (const p of this.open(at.to)) shut(p, code);
    // компьютер ушёл: тем, кого он ещё не принял, ждать некого
    else if (!this.open("pc").some((p) => p !== ws)) for (const p of this.open("phone")) if (!this.open(p.deserializeAttachment().to).length) shut(p, code);
    shut(ws, code);
  }
}

function shut(ws, code) { try { ws.close(code); } catch {} }
