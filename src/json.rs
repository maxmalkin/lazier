#![allow(dead_code)]

use std::fmt;

const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn parse(text: &str) -> Result<Json, String> {
        Node::parse(text).map(Node::into_json)
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_u64(&self) -> Option<u64> {
        let n = self.as_f64()?;
        (n >= 0.0 && n.fract() == 0.0 && n < 9.0e15).then_some(n as u64)
    }

    pub fn as_i64(&self) -> Option<i64> {
        let n = self.as_f64()?;
        (n.abs() < 9.0e15 && n.fract() == 0.0).then_some(n as i64)
    }

    pub fn as_array(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(a) => Some(a),
            _ => None,
        }
    }

    pub fn str_at(&self, key: &str) -> Option<&str> {
        self.get(key)?.as_str()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub start: usize,
    pub end: usize,
    pub kind: Kind,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Leaf(Json),
    Arr(Vec<Node>),
    Obj(Vec<Member>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub key: String,
    pub key_start: usize,
    pub value: Node,
}

impl Node {
    pub fn parse(text: &str) -> Result<Node, String> {
        let mut p = Parser { s: text.as_bytes(), i: 0 };
        let v = p.value(0)?;
        p.ws();
        if p.i != p.s.len() {
            return Err(p.err("extra text after the value"));
        }
        Ok(v)
    }

    pub fn into_json(self) -> Json {
        match self.kind {
            Kind::Leaf(v) => v,
            Kind::Arr(items) => Json::Arr(items.into_iter().map(Node::into_json).collect()),
            Kind::Obj(items) => {
                Json::Obj(items.into_iter().map(|m| (m.key, m.value.into_json())).collect())
            }
        }
    }

    pub fn member(&self, key: &str) -> Option<&Node> {
        match &self.kind {
            Kind::Obj(items) => items.iter().find(|m| m.key == key).map(|m| &m.value),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match &self.kind {
            Kind::Leaf(Json::Str(s)) => Some(s),
            _ => None,
        }
    }
}

impl fmt::Display for Json {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Json::Null => f.write_str("null"),
            Json::Bool(b) => write!(f, "{b}"),
            Json::Num(n) => write_num(f, *n),
            Json::Str(s) => write_str(f, s),
            Json::Arr(items) => {
                f.write_str("[")?;
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(",")?;
                    }
                    write!(f, "{v}")?;
                }
                f.write_str("]")
            }
            Json::Obj(items) => {
                f.write_str("{")?;
                for (i, (k, v)) in items.iter().enumerate() {
                    if i > 0 {
                        f.write_str(",")?;
                    }
                    write_str(f, k)?;
                    write!(f, ":{v}")?;
                }
                f.write_str("}")
            }
        }
    }
}

fn write_num(f: &mut fmt::Formatter<'_>, n: f64) -> fmt::Result {
    if !n.is_finite() {
        f.write_str("null")
    } else if n.fract() == 0.0 && n.abs() < 1.0e15 {
        write!(f, "{}", n as i64)
    } else {
        write!(f, "{n}")
    }
}

fn write_str(f: &mut fmt::Formatter<'_>, s: &str) -> fmt::Result {
    f.write_str("\"")?;
    for c in s.chars() {
        match c {
            '"' => f.write_str("\\\"")?,
            '\\' => f.write_str("\\\\")?,
            '\n' => f.write_str("\\n")?,
            '\r' => f.write_str("\\r")?,
            '\t' => f.write_str("\\t")?,
            c if (c as u32) < 0x20 => write!(f, "\\u{:04x}", c as u32)?,
            c => write!(f, "{c}")?,
        }
    }
    f.write_str("\"")
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn err(&self, what: &str) -> String {
        format!("{what} at byte {}", self.i)
    }

    fn ws(&mut self) {
        while matches!(self.s.get(self.i), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    fn eat(&mut self, c: u8) -> Result<(), String> {
        if self.s.get(self.i) == Some(&c) {
            self.i += 1;
            Ok(())
        } else {
            Err(self.err(&format!("expected '{}'", c as char)))
        }
    }

    fn leaf(&mut self, start: usize, v: Json) -> Result<Node, String> {
        Ok(Node { start, end: self.i, kind: Kind::Leaf(v) })
    }

    fn word(&mut self, w: &str, v: Json) -> Result<Node, String> {
        let start = self.i;
        if self.s[start..].starts_with(w.as_bytes()) {
            self.i += w.len();
            self.leaf(start, v)
        } else {
            Err(self.err("bad word"))
        }
    }

    fn value(&mut self, depth: usize) -> Result<Node, String> {
        if depth > MAX_DEPTH {
            return Err(self.err("nested too deep"));
        }
        self.ws();
        let start = self.i;
        match self.s.get(start) {
            None => Err(self.err("input ends early")),
            Some(b'n') => self.word("null", Json::Null),
            Some(b't') => self.word("true", Json::Bool(true)),
            Some(b'f') => self.word("false", Json::Bool(false)),
            Some(b'"') => {
                let s = self.string()?;
                self.leaf(start, Json::Str(s))
            }
            Some(b'[') => self.array(depth),
            Some(b'{') => self.object(depth),
            Some(b'-' | b'0'..=b'9') => {
                let n = self.number()?;
                self.leaf(start, n)
            }
            Some(_) => Err(self.err("unexpected byte")),
        }
    }

    fn array(&mut self, depth: usize) -> Result<Node, String> {
        let start = self.i;
        self.eat(b'[')?;
        let mut items = Vec::new();
        self.ws();
        if self.s.get(self.i) == Some(&b']') {
            self.i += 1;
            return Ok(Node { start, end: self.i, kind: Kind::Arr(items) });
        }
        loop {
            items.push(self.value(depth + 1)?);
            self.ws();
            match self.s.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b']') => {
                    self.i += 1;
                    return Ok(Node { start, end: self.i, kind: Kind::Arr(items) });
                }
                _ => return Err(self.err("expected ',' or ']'")),
            }
        }
    }

    fn object(&mut self, depth: usize) -> Result<Node, String> {
        let start = self.i;
        self.eat(b'{')?;
        let mut items = Vec::new();
        self.ws();
        if self.s.get(self.i) == Some(&b'}') {
            self.i += 1;
            return Ok(Node { start, end: self.i, kind: Kind::Obj(items) });
        }
        loop {
            self.ws();
            let key_start = self.i;
            let key = self.string()?;
            self.ws();
            self.eat(b':')?;
            let value = self.value(depth + 1)?;
            items.push(Member { key, key_start, value });
            self.ws();
            match self.s.get(self.i) {
                Some(b',') => self.i += 1,
                Some(b'}') => {
                    self.i += 1;
                    return Ok(Node { start, end: self.i, kind: Kind::Obj(items) });
                }
                _ => return Err(self.err("expected ',' or '}'")),
            }
        }
    }

    fn digits(&mut self) -> usize {
        let start = self.i;
        while matches!(self.s.get(self.i), Some(b'0'..=b'9')) {
            self.i += 1;
        }
        self.i - start
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.i;
        if self.s.get(self.i) == Some(&b'-') {
            self.i += 1;
        }
        let lead_zero = self.s.get(self.i) == Some(&b'0');
        let n = self.digits();
        if n == 0 || (lead_zero && n > 1) {
            return Err(self.err("bad number"));
        }
        if self.s.get(self.i) == Some(&b'.') {
            self.i += 1;
            if self.digits() == 0 {
                return Err(self.err("bad number"));
            }
        }
        if matches!(self.s.get(self.i), Some(b'e' | b'E')) {
            self.i += 1;
            if matches!(self.s.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if self.digits() == 0 {
                return Err(self.err("bad number"));
            }
        }
        let text = std::str::from_utf8(&self.s[start..self.i]).map_err(|e| e.to_string())?;
        text.parse::<f64>().map(Json::Num).map_err(|_| self.err("bad number"))
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let end = self.i + 4;
        let part = self.s.get(self.i..end).ok_or_else(|| self.err("short \\u"))?;
        let text = std::str::from_utf8(part).map_err(|_| self.err("bad \\u"))?;
        if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(self.err("bad \\u"));
        }
        self.i = end;
        u32::from_str_radix(text, 16).map_err(|_| self.err("bad \\u"))
    }

    fn unicode(&mut self) -> Result<char, String> {
        let hi = self.hex4()?;
        if !(0xD800..0xDC00).contains(&hi) {
            return Ok(char::from_u32(hi).unwrap_or('\u{fffd}'));
        }
        if self.s[self.i..].starts_with(b"\\u") {
            let save = self.i;
            self.i += 2;
            let lo = self.hex4()?;
            if (0xDC00..0xE000).contains(&lo) {
                let code = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                return Ok(char::from_u32(code).unwrap_or('\u{fffd}'));
            }
            self.i = save;
        }
        Ok('\u{fffd}')
    }

    fn escape(&mut self, out: &mut Vec<u8>) -> Result<(), String> {
        let c = *self.s.get(self.i).ok_or_else(|| self.err("input ends early"))?;
        self.i += 1;
        let ch = match c {
            b'"' => '"',
            b'\\' => '\\',
            b'/' => '/',
            b'b' => '\u{8}',
            b'f' => '\u{c}',
            b'n' => '\n',
            b'r' => '\r',
            b't' => '\t',
            b'u' => self.unicode()?,
            _ => return Err(self.err("bad escape")),
        };
        let mut buf = [0u8; 4];
        out.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
        Ok(())
    }

    fn string(&mut self) -> Result<String, String> {
        self.eat(b'"')?;
        let mut out = Vec::new();
        loop {
            let c = *self.s.get(self.i).ok_or_else(|| self.err("string not closed"))?;
            self.i += 1;
            match c {
                b'"' => break,
                b'\\' => self.escape(&mut out)?,
                0..0x20 => return Err(self.err("control byte in string")),
                _ => out.push(c),
            }
        }
        String::from_utf8(out).map_err(|_| self.err("bad utf-8"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt(text: &str) -> Json {
        let v = Json::parse(text).unwrap();
        assert_eq!(Json::parse(&v.to_string()).unwrap(), v);
        v
    }

    #[test]
    fn reads_scalars() {
        assert_eq!(rt("null"), Json::Null);
        assert_eq!(rt(" true "), Json::Bool(true));
        assert_eq!(rt("false"), Json::Bool(false));
        assert_eq!(rt("42"), Json::Num(42.0));
        assert_eq!(rt("-3.5e2"), Json::Num(-350.0));
        assert_eq!(rt("0"), Json::Num(0.0));
    }

    #[test]
    fn reads_simple_escapes() {
        let v = rt(r#""a\nb\"c\\d\/e\tf\rg\bh\fi""#);
        assert_eq!(v.as_str(), Some("a\nb\"c\\d/e\tf\rg\u{8}h\u{c}i"));
    }

    #[test]
    fn reads_unicode_escapes() {
        assert_eq!(rt(r#""\u0041\u00e9""#).as_str(), Some("Aé"));
        assert_eq!(rt(r#""\ud83d\ude00""#).as_str(), Some("\u{1F600}"));
        assert_eq!(rt(r#""\ud83d""#).as_str(), Some("\u{fffd}"));
        assert_eq!(rt(r#""\ude00x""#).as_str(), Some("\u{fffd}x"));
        assert_eq!(rt(r#""\ud83d\u0041""#).as_str(), Some("\u{fffd}A"));
    }

    #[test]
    fn keeps_raw_utf8() {
        assert_eq!(rt("\"h\u{e9}llo \u{1F600}\"").as_str(), Some("h\u{e9}llo \u{1F600}"));
    }

    #[test]
    fn writes_escapes() {
        let v = Json::Str("a\"b\\c\nd\u{1}e\te\r".into());
        assert_eq!(v.to_string(), r#""a\"b\\c\nd\u0001e\te\r""#);
        assert_eq!(Json::parse(&v.to_string()).unwrap(), v);
    }

    #[test]
    fn reads_nested_values() {
        let v = rt(r#"{"a":[1,{"b":[true,null,"x"]},[]],"c":{},"d":{"e":{"f":-1}}}"#);
        let a = v.get("a").unwrap().as_array().unwrap();
        assert_eq!(a.len(), 3);
        assert_eq!(a[1].get("b").unwrap().as_array().unwrap()[2].as_str(), Some("x"));
        assert_eq!(v.get("d").unwrap().get("e").unwrap().get("f").unwrap().as_i64(), Some(-1));
        assert_eq!(v.get("c"), Some(&Json::Obj(vec![])));
        assert_eq!(v.get("zz"), None);
    }

    #[test]
    fn writes_numbers() {
        assert_eq!(Json::Num(7.0).to_string(), "7");
        assert_eq!(Json::Num(-7.0).to_string(), "-7");
        assert_eq!(Json::Num(1.5).to_string(), "1.5");
        assert_eq!(Json::Num(f64::NAN).to_string(), "null");
        assert_eq!(Json::Num(1_700_000_000.0).to_string(), "1700000000");
    }

    #[test]
    fn converts_numbers() {
        assert_eq!(Json::Num(5.0).as_u64(), Some(5));
        assert_eq!(Json::Num(-5.0).as_u64(), None);
        assert_eq!(Json::Num(5.5).as_i64(), None);
        assert_eq!(Json::Str("5".into()).as_u64(), None);
    }

    #[test]
    fn keeps_object_order() {
        let v = Json::Obj(vec![("z".into(), Json::Num(1.0)), ("a".into(), Json::Null)]);
        assert_eq!(v.to_string(), r#"{"z":1,"a":null}"#);
    }

    #[test]
    fn rejects_bad_input() {
        let bad = [
            "",
            " ",
            "nul",
            "tru",
            "{",
            "[",
            "[1,",
            "[1 2]",
            "{\"a\"}",
            "{\"a\":}",
            "{a:1}",
            "{\"a\":1,}",
            "[1,]",
            "\"abc",
            "\"\\x\"",
            "\"\\u12\"",
            "\"\\u12zz\"",
            "01",
            "-",
            "1.",
            ".5",
            "1e",
            "+1",
            "1 2",
            "{} x",
            "\"a\nb\"",
            "'a'",
        ];
        for text in bad {
            assert!(Json::parse(text).is_err(), "should fail: {text:?}");
        }
    }

    #[test]
    fn rejects_deep_nesting() {
        let deep = "[".repeat(200) + &"]".repeat(200);
        assert!(Json::parse(&deep).is_err());
        let ok = "[".repeat(40) + &"]".repeat(40);
        assert!(Json::parse(&ok).is_ok());
    }

    #[test]
    fn round_trips_a_written_tree() {
        let v = Json::Obj(vec![
            ("k\"ey".into(), Json::Arr(vec![Json::Num(1.0), Json::Str("\u{1F600}\n".into())])),
            ("n".into(), Json::Null),
            ("b".into(), Json::Bool(false)),
        ]);
        assert_eq!(Json::parse(&v.to_string()).unwrap(), v);
    }

    #[test]
    fn nodes_know_their_byte_spans() {
        let text = "{ \"a\": [1, 2.50,  {\"b\":null}], \"c\" : \"x\" }";
        let root = Node::parse(text).unwrap();
        assert_eq!((root.start, root.end), (0, text.len()));
        let a = root.member("a").unwrap();
        assert_eq!(&text[a.start..a.end], "[1, 2.50,  {\"b\":null}]");
        let Kind::Arr(items) = &a.kind else { panic!() };
        assert_eq!(&text[items[1].start..items[1].end], "2.50");
        let Kind::Obj(members) = &root.kind else { panic!() };
        assert_eq!(&text[members[1].key_start..members[1].key_start + 3], "\"c\"");
        assert_eq!(root.member("c").unwrap().as_str(), Some("x"));
        assert_eq!(root.clone().into_json(), Json::parse(text).unwrap());
    }
}
