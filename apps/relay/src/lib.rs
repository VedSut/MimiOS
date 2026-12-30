//! Посредник для связи телефона с компьютером вне дома. Описание — ../phone/PROTOCOL.md, раздел «Вне дома».
//!
//! Обе стороны приходят сюда сами, исходящим соединением. Посредник только пересылает байты: рукопожатие и шифр между телефоном
//! и компьютером проходят внутри, ключей у него нет. Он ничего не хранит и не записывает.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use worker::wasm_bindgen::{self, prelude::wasm_bindgen};
use worker::*;

const STREAMS: usize = 8; // соединений с одного телефона: связь и файлы
const MESSAGE: usize = 512 * 1024;
const WAIT: f64 = 20_000.0; // столько телефон ждёт, пока компьютер ответит на вызов

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = crypto, js_name = randomUUID)]
    fn random_uuid() -> String;
}

fn no(code: u16) -> Result<Response> { Ok(Response::empty()?.with_status(code)) }

#[derive(Debug, PartialEq)]
enum Role<'a> { Phone, Pc, /** компьютер отвечает на вызов с этим номером */ Call(&'a str) }

fn role(path: &str) -> Option<Role<'_>> {
    match path.strip_prefix("/1/")? {
        "phone" => Some(Role::Phone),
        "pc" => Some(Role::Pc),
        p => p.strip_prefix("pc/").filter(|n| n.len() == 36 && n.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f' | b'-'))).map(Role::Call),
    }
}
fn room_ok(r: &str) -> bool { r.len() == 43 && r.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')) }
/// текстом стороны говорят только «получено столько-то»: a и до пятнадцати цифр
fn ack_ok(t: &str) -> bool { t.strip_prefix('a').is_some_and(|n| (1..=15).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit())) }

#[event(fetch)]
async fn fetch(req: Request, env: Env, _ctx: Context) -> Result<Response> {
    let h = req.headers();
    if role(&req.path()).is_none() { return no(404); }
    if !h.get("Upgrade")?.is_some_and(|u| u.eq_ignore_ascii_case("websocket")) { return no(426); }
    // браузеру здесь делать нечего: чужая страница не должна открывать соединения от имени посетителя
    if h.has("Origin")? { return no(403); }
    let Some(room) = h.get("X-Mimi-Room")?.filter(|r| room_ok(r)) else { return no(400) };
    if !env.rate_limiter("GATE")?.limit(h.get("CF-Connecting-IP")?.unwrap_or_default()).await?.success { return no(429); }
    let name: String = Sha256::digest(room).iter().map(|b| format!("{b:02x}")).collect();
    env.durable_object("ROOMS")?.id_from_name(&name)?.get_stub()?.fetch_with_request(req).await
}

/// Что комната помнит о соединении: номер вызова, когда пришёл телефон и метка другой стороны
#[derive(Serialize, Deserialize)]
struct Note { n: String, at: Option<f64>, to: String }
fn note(w: &WebSocket) -> Option<Note> { w.deserialize_attachment().ok().flatten() }

/// Комната одного телефона. Метки соединений: pc — компьютер ждёт вызова, a:N — телефон, b:N — ответ компьютера на вызов N
#[durable_object(websocket)]
pub struct Room { state: State }

impl DurableObject for Room {
    fn new(state: State, _env: Env) -> Self {
        // на проверку связи отвечает сама Cloudflare, комната при этом спит
        if let Ok(p) = WebSocketRequestResponsePair::new("ping", "pong") { state.set_websocket_auto_response(&p); }
        Self { state }
    }

    async fn fetch(&self, req: Request) -> Result<Response> {
        let path = req.path();
        let Some(role) = role(&path) else { return no(404) };
        let WebSocketPair { client, server } = WebSocketPair::new()?;
        match role {
            Role::Phone => {
                let Some(pc) = self.first("pc") else { return no(404) };
                let now = Date::now().as_millis() as f64;
                let mut live = 0;
                for w in self.open("phone") {
                    let late = note(&w).is_some_and(|t| now - t.at.unwrap_or(now) > WAIT && self.first(&t.to).is_none());
                    if late { shut(&w, 1001) } else { live += 1 }
                }
                if live >= STREAMS { return no(429); }
                let n = random_uuid();
                self.state.accept_websocket_with_tags(&server, &["phone", &format!("a:{n}")]);
                server.serialize_attachment(Note { to: format!("b:{n}"), n: n.clone(), at: Some(now) })?;
                pc.send_with_str(n)?;
            }
            Role::Call(n) => {
                let (a, b) = (format!("a:{n}"), format!("b:{n}"));
                let Some(phone) = self.first(&a).filter(|_| self.first(&b).is_none()) else { return no(404) };
                self.state.accept_websocket_with_tags(&server, &[&b]);
                server.serialize_attachment(Note { n: n.into(), at: None, to: a })?;
                phone.send_with_str("go")?;
            }
            Role::Pc => {
                // прежнее соединение компьютера осталось от другой сети
                for w in self.open("pc") { shut(&w, 4000); }
                self.state.accept_websocket_with_tags(&server, &["pc"]);
            }
        }
        Response::from_websocket(client)
    }

    async fn websocket_message(&self, ws: WebSocket, m: WebSocketIncomingMessage) -> Result<()> {
        let Some(peer) = note(&ws).and_then(|t| self.first(&t.to)) else { self.drop(&ws, 1008); return Ok(()) };
        let sent = match &m {
            WebSocketIncomingMessage::String(t) if ack_ok(t) => peer.send_with_str(t),
            WebSocketIncomingMessage::Binary(b) if b.len() <= MESSAGE => peer.send_with_bytes(b),
            _ => { self.drop(&ws, 1008); return Ok(()) }
        };
        if sent.is_err() { self.drop(&ws, 1001); }
        Ok(())
    }
    async fn websocket_close(&self, ws: WebSocket, _code: usize, _reason: String, _clean: bool) -> Result<()> { self.drop(&ws, 1000); Ok(()) }
    async fn websocket_error(&self, ws: WebSocket, _error: Error) -> Result<()> { self.drop(&ws, 1001); Ok(()) }
}

impl Room {
    fn open(&self, tag: &str) -> impl Iterator<Item = WebSocket> { self.state.get_websockets_with_tag(tag).into_iter().filter(|w| w.as_ref().ready_state() == 1) }
    fn first(&self, tag: &str) -> Option<WebSocket> { self.open(tag).next() }

    fn drop(&self, ws: &WebSocket, code: u16) {
        if let Some(t) = note(ws) { for p in self.open(&t.to) { shut(&p, code); } }
        // компьютер ушёл: тем, кого он ещё не принял, ждать некого
        else if !self.open("pc").any(|p| p != *ws) { for p in self.open("phone") { if note(&p).is_some_and(|t| self.first(&t.to).is_none()) { shut(&p, code); } } }
        shut(ws, code);
    }
}

fn shut(ws: &WebSocket, code: u16) { let _ = ws.close(Some(code), None::<&str>); }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_words() {
        let n = "0189abcd-0189-0189-0189-0123456789ab";
        assert_eq!(role("/1/phone"), Some(Role::Phone));
        assert_eq!(role("/1/pc"), Some(Role::Pc));
        assert_eq!(role(&format!("/1/pc/{n}")), Some(Role::Call(n)));
        for p in ["", "/", "/1/", "/1/pc/", "/2/pc", "/1/pcx", "/1/pc/abc", &format!("/1/phone/{n}"), &format!("/1/pc/{n}/"), &format!("/1/pc/{}", n.to_uppercase())] { assert_eq!(role(p), None, "{p}"); }
        assert!(room_ok(&"aZ0_-".repeat(9)[..43]) && !room_ok(&"a".repeat(42)) && !room_ok(&"a".repeat(44)) && !room_ok(&"+".repeat(43)));
        assert!(ack_ok("a0") && ack_ok("a123456789012345"));
        for t in ["", "a", "a1234567890123456", "a-1", "a1 ", "b1", "a١"] { assert!(!ack_ok(t), "{t}"); }
    }
}
