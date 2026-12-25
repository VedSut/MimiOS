//! JSON для связи с телефоном. Свой разбор вместо библиотеки: нужно немного, а данные чужие, поэтому глубина и размер ограничены.

#[derive(Clone, Debug, PartialEq)]
pub enum J { Null, Bool(bool), Num(f64), Str(String), Arr(Vec<J>), Obj(Vec<(String, J)>) }

const DEPTH: usize = 8;
const ITEMS: usize = 5000;

impl J {
    pub fn get(&self, k: &str) -> &J { match self { J::Obj(v) => v.iter().find(|x| x.0 == k).map_or(&J::Null, |x| &x.1), _ => &J::Null } }
    pub fn str(&self, k: &str) -> &str { match self.get(k) { J::Str(s) => s, _ => "" } }
    pub fn flag(&self, k: &str) -> Option<bool> { match self.get(k) { J::Bool(b) => Some(*b), _ => None } }
    pub fn f64(&self, k: &str) -> Option<f64> { match self.get(k) { J::Num(n) if n.is_finite() => Some(*n), _ => None } }
    /// целое без знака, которое f64 хранит точно
    pub fn u64(&self, k: &str) -> Option<u64> { self.f64(k).filter(|n| *n >= 0.0 && *n <= 9007199254740991.0 && n.fract() == 0.0).map(|n| n as u64) }
    pub fn arr(&self, k: &str) -> &[J] { match self.get(k) { J::Arr(v) => v, _ => &[] } }
    pub fn set(&mut self, k: &str, x: J) { if let J::Obj(v) = self { match v.iter_mut().find(|a| a.0 == k) { Some(a) => a.1 = x, None => v.push((k.into(), x)) } } }

    pub fn parse(s: &str) -> Option<J> {
        let mut p = P { b: s.as_bytes(), i: 0, n: 0 };
        let v = p.value(0)?;
        p.ws();
        (p.i == p.b.len()).then_some(v)
    }
    fn put(&self, o: &mut String) {
        match self {
            J::Null => o.push_str("null"),
            J::Bool(b) => o.push_str(if *b { "true" } else { "false" }),
            J::Num(n) => if n.is_finite() { o.push_str(&n.to_string()) } else { o.push_str("null") },
            J::Str(s) => quote(s, o),
            J::Arr(v) => { o.push('['); for (i, x) in v.iter().enumerate() { if i > 0 { o.push(','); } x.put(o); } o.push(']'); }
            J::Obj(v) => { o.push('{'); for (i, (k, x)) in v.iter().enumerate() { if i > 0 { o.push(','); } quote(k, o); o.push(':'); x.put(o); } o.push('}'); }
        }
    }
}
/// одной строкой: перевод строки внутри текста записывается как \u000a
impl std::fmt::Display for J { fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result { let mut o = String::new(); self.put(&mut o); f.write_str(&o) } }

fn quote(s: &str, o: &mut String) {
    o.push('"');
    for c in s.chars() { match c { '"' | '\\' => { o.push('\\'); o.push(c); } c if (c as u32) < 32 || c == '\u{2028}' || c == '\u{2029}' => o.push_str(&format!("\\u{:04x}", c as u32)), c => o.push(c) } }
    o.push('"');
}

impl From<&str> for J { fn from(s: &str) -> J { J::Str(s.into()) } }
impl From<&String> for J { fn from(s: &String) -> J { J::Str(s.clone()) } }
impl From<String> for J { fn from(s: String) -> J { J::Str(s) } }
impl From<bool> for J { fn from(b: bool) -> J { J::Bool(b) } }
impl From<f32> for J { fn from(v: f32) -> J { J::Num(v as f64) } }
impl From<f64> for J { fn from(n: f64) -> J { J::Num(n) } }
impl From<u64> for J { fn from(n: u64) -> J { J::Num(n as f64) } }
impl From<u32> for J { fn from(n: u32) -> J { J::Num(n as f64) } }
impl From<Vec<J>> for J { fn from(v: Vec<J>) -> J { J::Arr(v) } }
impl<T: Into<J>> From<Option<T>> for J { fn from(v: Option<T>) -> J { v.map_or(J::Null, Into::into) } }

/// obj! { "op" => "ping", "n" => 1u64 }
#[macro_export]
macro_rules! obj { ($($k:expr => $v:expr),* $(,)?) => { $crate::link::json::J::Obj(vec![$(($k.to_string(), $crate::link::json::J::from($v))),*]) } }

struct P<'a> { b: &'a [u8], i: usize, n: usize }
impl P<'_> {
    fn ws(&mut self) { while matches!(self.b.get(self.i), Some(b' ' | b'\t' | b'\r' | b'\n')) { self.i += 1; } }
    fn eat(&mut self, c: u8) -> Option<()> { self.ws(); (self.b.get(self.i) == Some(&c)).then(|| self.i += 1) }
    fn word(&mut self, w: &str, v: J) -> Option<J> { self.b[self.i..].starts_with(w.as_bytes()).then(|| { self.i += w.len(); v }) }

    fn value(&mut self, depth: usize) -> Option<J> {
        self.n += 1;
        if depth > DEPTH || self.n > ITEMS { return None; }
        self.ws();
        match *self.b.get(self.i)? {
            b'n' => self.word("null", J::Null),
            b't' => self.word("true", J::Bool(true)),
            b'f' => self.word("false", J::Bool(false)),
            b'"' => self.string().map(J::Str),
            b'[' => {
                self.i += 1;
                let mut v = Vec::new();
                if self.eat(b']').is_some() { return Some(J::Arr(v)); }
                loop { v.push(self.value(depth + 1)?); if self.eat(b',').is_none() { self.eat(b']')?; return Some(J::Arr(v)); } }
            }
            b'{' => {
                self.i += 1;
                let mut v: Vec<(String, J)> = Vec::new();
                if self.eat(b'}').is_some() { return Some(J::Obj(v)); }
                loop {
                    self.ws();
                    let k = self.string()?;
                    self.eat(b':')?;
                    let x = self.value(depth + 1)?;
                    // два одинаковых ключа читали бы по-разному разные стороны
                    if v.len() > 64 || v.iter().any(|a| a.0 == k) { return None; }
                    v.push((k, x));
                    if self.eat(b',').is_none() { self.eat(b'}')?; return Some(J::Obj(v)); }
                }
            }
            b'-' | b'0'..=b'9' => {
                let a = self.i;
                while matches!(self.b.get(self.i), Some(b'-' | b'+' | b'.' | b'e' | b'E' | b'0'..=b'9')) { self.i += 1; }
                if self.i - a > 32 { return None; }
                std::str::from_utf8(&self.b[a..self.i]).ok()?.parse::<f64>().ok().filter(|n| n.is_finite()).map(J::Num)
            }
            _ => None,
        }
    }

    fn hex4(&mut self) -> Option<u32> {
        let h = self.b.get(self.i..self.i + 4)?;
        if !h.iter().all(u8::is_ascii_hexdigit) { return None; }
        self.i += 4;
        u32::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()
    }

    fn string(&mut self) -> Option<String> {
        if self.b.get(self.i) != Some(&b'"') { return None; }
        self.i += 1;
        let mut o = Vec::new();
        loop {
            let c = *self.b.get(self.i)?;
            self.i += 1;
            match c {
                b'"' => return String::from_utf8(o).ok(),
                0..=31 => return None,
                b'\\' => {
                    let e = *self.b.get(self.i)?;
                    self.i += 1;
                    let ch = match e {
                        b'n' => '\n', b't' => '\t', b'r' => '\r', b'b' => '\u{8}', b'f' => '\u{c}', b'"' | b'\\' | b'/' => e as char,
                        b'u' => {
                            let mut v = self.hex4()?;
                            if (0xD800..0xDC00).contains(&v) {
                                if self.b.get(self.i..self.i + 2) != Some(b"\\u") { return None; }
                                self.i += 2;
                                let l = self.hex4()?;
                                if !(0xDC00..0xE000).contains(&l) { return None; }
                                v = 0x10000 + ((v - 0xD800) << 10) + (l - 0xDC00);
                            }
                            char::from_u32(v)?
                        }
                        _ => return None,
                    };
                    o.extend(ch.encode_utf8(&mut [0; 4]).bytes());
                }
                c => o.push(c),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::J;

    #[test]
    fn reads_and_writes() {
        let t = "{\"a\":[1,-2.5,true,null,\"\\u041f\\ud83d\\ude00\\n\\\"\"],\"b\":{\"c\":\"д\"}}";
        let v = J::parse(t).unwrap();
        assert_eq!(v.arr("a")[4], J::Str("П😀\n\"".into()));
        assert_eq!(v.get("b").str("c"), "д");
        let s = v.to_string();
        assert!(!s.contains('\n'));
        assert_eq!(J::parse(&s), Some(v));
        assert_eq!(J::parse("{\"n\":5}").unwrap().u64("n"), Some(5));
        assert_eq!(J::parse("{\"n\":-5}").unwrap().u64("n"), None);
    }

    #[test]
    fn rejects_garbage() {
        let deep = "[".repeat(100_000);
        let wide = format!("[{}1]", "1,".repeat(20_000));
        for t in ["", "{", "}", "[1,]", "{\"a\"}", "{\"a\":1,\"a\":2}", "\"\\ud800\"", "\"\\u12", "\"\\ud83d\\u0041\"", "nul", "1 2", "\"\n\"", "--1", "1e999", "\"\\", "\"\\u+123\"", "{1:2}", &deep, &wide] { assert_eq!(J::parse(t), None, "{}", t.chars().take(30).collect::<String>()); }
        // случайный мусор не роняет разбор
        let base = "{\"op\":\"put\",\"name\":\"a\\u0041\",\"size\":[1,2,{\"x\":null}]}".as_bytes();
        for _ in 0..20_000 {
            let mut b = base.to_vec();
            for _ in 0..3 { let i = crate::util::rand_u32() as usize % b.len(); b[i] = crate::util::rand_u32() as u8; }
            b.truncate(crate::util::rand_u32() as usize % (b.len() + 1));
            let _ = J::parse(&String::from_utf8_lossy(&b));
        }
    }
}
