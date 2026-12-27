//! A JSON reader and writer. Errors are worded like those of the library the
//! original uses, as designs that import JSON show them.

use crate::diag::Put;
use crate::Bytes;

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    /// The value and how it was written.
    Number(f64, String),
    String(Bytes),
    Array(Vec<Json>),
    /// In the order of the text, duplicates included.
    Object(Vec<(Bytes, Json)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token {
    None,
    True,
    False,
    Null,
    String,
    Number,
    BeginArray,
    BeginObject,
    EndArray,
    EndObject,
    Colon,
    Comma,
    Invalid,
    End,
    AnyValue,
}

impl Token {
    fn name(self) -> &'static str {
        match self {
            Token::None => "<uninitialized>",
            Token::True => "true literal",
            Token::False => "false literal",
            Token::Null => "null literal",
            Token::String => "string literal",
            Token::Number => "number literal",
            Token::BeginArray => "'['",
            Token::BeginObject => "'{'",
            Token::EndArray => "']'",
            Token::EndObject => "'}'",
            Token::Colon => "':'",
            Token::Comma => "','",
            Token::Invalid => "<parse error>",
            Token::End => "end of input",
            Token::AnyValue => "'[', '{', or a literal",
        }
    }
}

struct Reader<'a> {
    text: &'a [u8],
    /// Characters read, counting the attempt to read past the end.
    pos: usize,
    start: usize,
    token: Token,
    string: Vec<u8>,
    error: &'static str,
}

type Result<T> = std::result::Result<T, String>;

const MAX_DEPTH: usize = 10_000;

impl Reader<'_> {
    fn get(&mut self) -> Option<u8> {
        self.pos += 1;
        self.text.get(self.pos - 1).copied()
    }

    fn unget(&mut self) {
        self.pos -= 1;
    }

    fn next(&mut self) -> Token {
        while matches!(self.get(), Some(b' ' | b'\t' | b'\n' | b'\r')) {}
        self.start = self.pos - 1;
        self.token = match self.text.get(self.start) {
            None => Token::End,
            Some(b'[') => Token::BeginArray,
            Some(b']') => Token::EndArray,
            Some(b'{') => Token::BeginObject,
            Some(b'}') => Token::EndObject,
            Some(b':') => Token::Colon,
            Some(b',') => Token::Comma,
            Some(b't') => self.literal("true", Token::True),
            Some(b'f') => self.literal("false", Token::False),
            Some(b'n') => self.literal("null", Token::Null),
            Some(b'"') => self.checked(Reader::scan_string, Token::String),
            Some(b'-' | b'0'..=b'9') => self.checked(Reader::scan_number, Token::Number),
            Some(_) => self.fail("invalid literal"),
        };
        self.token
    }

    fn fail(&mut self, why: &'static str) -> Token {
        self.error = why;
        Token::Invalid
    }

    fn checked(&mut self, scan: fn(&mut Self) -> std::result::Result<(), &'static str>, ok: Token) -> Token {
        match scan(self) {
            Ok(()) => ok,
            Err(why) => self.fail(why),
        }
    }

    fn literal(&mut self, word: &str, token: Token) -> Token {
        for c in &word.as_bytes()[1..] {
            if self.get() != Some(*c) {
                return self.fail("invalid literal");
            }
        }
        token
    }

    fn digits(&mut self) {
        while matches!(self.get(), Some(b'0'..=b'9')) {}
        self.unget();
    }

    fn scan_number(&mut self) -> std::result::Result<(), &'static str> {
        let mut c = Some(self.text[self.start]);
        if c == Some(b'-') {
            c = self.get();
        }
        match c {
            Some(b'0') => {}
            Some(b'1'..=b'9') => self.digits(),
            _ => return Err("invalid number; expected digit after '-'"),
        }
        let mut c = self.get();
        if c == Some(b'.') {
            if !matches!(self.get(), Some(b'0'..=b'9')) {
                return Err("invalid number; expected digit after '.'");
            }
            self.digits();
            c = self.get();
        }
        if matches!(c, Some(b'e' | b'E')) {
            match self.get() {
                Some(b'0'..=b'9') => {}
                Some(b'+' | b'-') => {
                    if !matches!(self.get(), Some(b'0'..=b'9')) {
                        return Err("invalid number; expected digit after exponent sign");
                    }
                }
                _ => return Err("invalid number; expected '+', '-', or digit after exponent"),
            }
            self.digits();
            self.get();
        }
        self.unget();
        Ok(())
    }

    fn hex4(&mut self) -> std::result::Result<u32, &'static str> {
        let mut v = 0;
        for _ in 0..4 {
            let d = self.get().and_then(|c| (c as char).to_digit(16));
            v = v * 16 + d.ok_or("invalid string: '\\u' must be followed by 4 hex digits")?;
        }
        Ok(v)
    }

    fn scan_string(&mut self) -> std::result::Result<(), &'static str> {
        const UNPAIRED: &str = "invalid string: surrogate U+D800..U+DBFF must be followed by U+DC00..U+DFFF";
        self.string.clear();
        loop {
            let c = match self.get().ok_or("invalid string: missing closing quote")? {
                b'"' => return Ok(()),
                b'\\' => match self.get() {
                    Some(c @ (b'"' | b'\\' | b'/')) => c,
                    Some(b'b') => 8,
                    Some(b'f') => 12,
                    Some(b'n') => b'\n',
                    Some(b'r') => b'\r',
                    Some(b't') => b'\t',
                    Some(b'u') => {
                        let mut v = self.hex4()?;
                        if (0xd800..0xdc00).contains(&v) {
                            if self.get() != Some(b'\\') || self.get() != Some(b'u') {
                                return Err(UNPAIRED);
                            }
                            let low = self.hex4()?;
                            if !(0xdc00..0xe000).contains(&low) {
                                return Err(UNPAIRED);
                            }
                            v = 0x10000 + ((v - 0xd800) << 10) + (low - 0xdc00);
                        }
                        let c = char::from_u32(v)
                            .ok_or("invalid string: surrogate U+DC00..U+DFFF must follow U+D800..U+DBFF")?;
                        self.string.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                        continue;
                    }
                    _ => return Err("invalid string: forbidden character after backslash"),
                },
                0..=0x1f => return Err("invalid string: control character must be escaped"),
                c if c < 0x80 => c,
                c => {
                    let n = match c {
                        0xc2..=0xdf => 2,
                        0xe0..=0xef => 3,
                        0xf0..=0xf4 => 4,
                        _ => return Err("invalid string: ill-formed UTF-8 byte"),
                    };
                    let from = self.pos - 1;
                    let whole = self.text.get(from..from + n).filter(|b| std::str::from_utf8(b).is_ok());
                    let whole = whole.ok_or("invalid string: ill-formed UTF-8 byte")?;
                    self.string.extend_from_slice(whole);
                    self.pos += n - 1;
                    continue;
                }
            };
            self.string.push(c);
        }
    }

    fn error<T>(&self, expected: Token, context: &str) -> Result<T> {
        let read = &self.text[..self.pos.min(self.text.len())];
        // The end of the last line read belongs to the next one.
        let line = read.iter().filter(|c| **c == b'\n').count();
        let line_start = read.iter().rposition(|c| *c == b'\n').map_or(0, |i| i + 1);
        let mut m = format!(
            "[json.exception.parse_error.101] parse error at line {}, column {}: ",
            line + 1,
            // A number is only known to end once the line break has been read,
            // and the original does not restore the column then.
            if self.token == Token::Number && self.text.get(self.pos) == Some(&b'\n') { 0 } else { self.pos - line_start }
        );
        if self.token == Token::End && self.pos == 1 {
            m += "attempting to parse an empty input; check that your input string or stream contains the expected JSON";
            return Err(m);
        }
        m += &format!("syntax error while parsing {context} - ");
        if self.token == Token::Invalid {
            let mut last = String::new();
            for c in String::from_utf8_lossy(&read[self.start.min(read.len())..]).chars() {
                if c < ' ' {
                    last += &format!("<U+{:04X}>", c as u32);
                } else {
                    last.push(c);
                }
            }
            m += &format!("{}; last read: '{last}'", self.error);
        } else {
            m += &format!("unexpected {}", self.token.name());
        }
        if expected != Token::None {
            m += &format!("; expected {}", expected.name());
        }
        Err(m)
    }

    /// The value starting with the current token.
    fn value(&mut self, depth: usize) -> Result<Json> {
        if depth > MAX_DEPTH {
            return Err("nested too deeply".into());
        }
        Ok(match self.token {
            Token::Null => Json::Null,
            Token::True => Json::Bool(true),
            Token::False => Json::Bool(false),
            Token::String => Json::String(self.string.as_slice().into()),
            Token::Number => {
                let text = String::from_utf8_lossy(&self.text[self.start..self.pos]).into_owned();
                Json::Number(text.parse().unwrap_or(f64::NAN), text)
            }
            Token::BeginArray => {
                let mut items = Vec::new();
                if self.next() == Token::EndArray {
                    return Ok(Json::Array(items));
                }
                loop {
                    items.push(self.value(depth + 1)?);
                    match self.next() {
                        Token::Comma => self.next(),
                        Token::EndArray => return Ok(Json::Array(items)),
                        _ => return self.error(Token::EndArray, "array"),
                    };
                }
            }
            Token::BeginObject => {
                let mut items = Vec::new();
                if self.next() == Token::EndObject {
                    return Ok(Json::Object(items));
                }
                loop {
                    if self.token != Token::String {
                        return self.error(Token::String, "object key");
                    }
                    let key = self.string.as_slice().into();
                    if self.next() != Token::Colon {
                        return self.error(Token::Colon, "object separator");
                    }
                    self.next();
                    items.push((key, self.value(depth + 1)?));
                    match self.next() {
                        Token::Comma => self.next(),
                        Token::EndObject => return Ok(Json::Object(items)),
                        _ => return self.error(Token::EndObject, "object"),
                    };
                }
            }
            Token::Invalid => return self.error(Token::None, "value"),
            _ => return self.error(Token::AnyValue, "value"),
        })
    }
}

pub fn parse(text: &[u8]) -> Result<Json> {
    let pos = if text.starts_with(b"\xef\xbb\xbf") { 3 } else { 0 };
    let mut r = Reader { text, pos, start: 0, token: Token::None, string: Vec::new(), error: "" };
    r.next();
    let v = r.value(0)?;
    if r.next() != Token::End {
        return r.error(Token::End, "value");
    }
    Ok(v)
}

pub fn text(s: &str) -> Json {
    Json::string(s.as_bytes())
}

pub fn object(fields: Vec<(&str, Json)>) -> Json {
    Json::Object(fields.into_iter().map(|(k, v)| (k.as_bytes().into(), v)).collect())
}

/// What a string says, or nothing if it is something else.
pub fn string(j: Option<&Json>) -> Option<String> {
    match j {
        Some(Json::String(s)) => Some(String::from_utf8_lossy(s).into_owned()),
        _ => None,
    }
}

fn quote(out: &mut Vec<u8>, s: &[u8]) {
    out.push(b'"');
    for c in String::from_utf8_lossy(s).chars() {
        match c {
            '"' => "\\\"".put(out),
            '\\' => "\\\\".put(out),
            '\n' => "\\n".put(out),
            '\r' => "\\r".put(out),
            '\t' => "\\t".put(out),
            '\u{8}' => "\\b".put(out),
            '\u{c}' => "\\f".put(out),
            c if c < ' ' => format!("\\u{:04x}", c as u32).put(out),
            c => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
    out.push(b'"');
}

impl Json {
    /// A number, written so that it reads back unchanged.
    pub fn number(v: f64) -> Json {
        let text = if !v.is_finite() {
            "null".into()
        } else if v != 0.0 && !(1e-5..1e15).contains(&v.abs()) {
            format!("{v:e}")
        } else {
            format!("{v:?}")
        };
        Json::Number(v, text)
    }

    pub fn string(s: &[u8]) -> Json {
        Json::String(s.into())
    }

    pub fn get(&self, key: &str) -> Option<&Json> {
        let Json::Object(o) = self else { return None };
        o.iter().find(|(k, _)| **k == *key.as_bytes()).map(|e| &e.1)
    }

    /// With line breaks if `indent` is positive.
    pub fn write(&self, out: &mut Vec<u8>, indent: usize) {
        self.write_at(out, indent, 0);
    }

    fn write_at(&self, out: &mut Vec<u8>, indent: usize, level: usize) {
        let line = |out: &mut Vec<u8>, level: usize| {
            if indent > 0 {
                out.push(b'\n');
                out.resize(out.len() + indent * level, b' ');
            }
        };
        match self {
            Json::Null => "null".put(out),
            Json::Bool(b) => if *b { "true" } else { "false" }.put(out),
            Json::Number(_, text) => text.put(out),
            Json::String(s) => quote(out, s),
            Json::Array(items) if items.is_empty() => "[]".put(out),
            Json::Object(items) if items.is_empty() => "{}".put(out),
            Json::Array(items) => {
                out.push(b'[');
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    line(out, level + 1);
                    v.write_at(out, indent, level + 1);
                }
                line(out, level);
                out.push(b']');
            }
            Json::Object(items) => {
                out.push(b'{');
                for (i, (k, v)) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(b',');
                    }
                    line(out, level + 1);
                    quote(out, k);
                    if indent > 0 { ": " } else { ":" }.put(out);
                    v.write_at(out, indent, level + 1);
                }
                line(out, level);
                out.push(b'}');
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let text = br#"{"a":[1,-2.5e3,true,null,"x\n\u00e5\ud83d\ude00"],"b":{}}"#;
        let mut out = Vec::new();
        parse(text).unwrap().write(&mut out, 0);
        assert_eq!(String::from_utf8(out).unwrap(), "{\"a\":[1,-2.5e3,true,null,\"x\\n\u{e5}\u{1f600}\"],\"b\":{}}");
    }

    #[test]
    fn errors() {
        let e = parse(b"[1, 2,]").unwrap_err();
        assert!(e.ends_with("line 1, column 7: syntax error while parsing value - unexpected ']'; expected '[', '{', or a literal"), "{e}");
        let e = parse(b"[1]\n[").unwrap_err();
        assert!(e.contains("line 2, column 1") && e.ends_with("unexpected '['; expected end of input"), "{e}");
        assert!(parse(b"").unwrap_err().contains("empty input"));
        assert!(parse(b"nul").unwrap_err().ends_with("invalid literal; last read: 'nul'"));
    }
}
