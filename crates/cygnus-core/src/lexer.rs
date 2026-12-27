//! Tokeniser. `include` switches the input here, so the parser never sees it.
//!
//! Positions follow the original's flex scanner, including its quirks, because
//! they are visible in messages.

use crate::diag::{self, Group, HardWarning};
use crate::fileutils;
use crate::ident;
use crate::location::Location;
use crate::{cat, Bytes, Name};
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;

/// Separates the main file from commands given with `-D`.
pub const END_OF_MAIN: u8 = 3;

#[derive(Clone, Debug, PartialEq)]
pub enum Tok {
    Eof,
    /// Already reported; the parser follows up with a syntax error.
    Error,
    EndOfMain,
    Module,
    Function,
    If,
    Else,
    For,
    Let,
    Assert,
    Echo,
    Each,
    True,
    False,
    Undef,
    Id(Name),
    Str(Bytes),
    Num(f64),
    Use(String),
    Le,
    Ge,
    EqEq,
    Ne,
    And,
    Or,
    Shl,
    Shr,
    Ch(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub first_line: i32,
    pub first_col: i32,
    pub last_line: i32,
    pub last_col: i32,
}

impl Span {
    pub const START: Span = Span { first_line: 1, first_col: 1, last_line: 1, last_col: 1 };

    pub fn to(self, end: Span) -> Span {
        Span { last_line: end.last_line, last_col: end.last_col, ..self }
    }

    /// The empty span just after this one.
    pub fn after(self) -> Span {
        Span { first_line: self.last_line, first_col: self.last_col, ..self }
    }
}

/// A file named by `use` or `include` in the main file; the editor links these.
#[derive(Clone, Debug)]
pub struct Indicator {
    pub loc: Location,
    pub path: String,
}

struct Input {
    text: Rc<[u8]>,
    pos: usize,
    path: Rc<str>,
    span: Span,
    line: i32,
}

pub struct Lexer {
    stack: Vec<Input>,
    names: HashSet<Name>,
    pub dependencies: Vec<String>,
    pub includes: Vec<(String, String)>,
    pub indicators: Vec<Indicator>,
}

fn is_id_start(c: u8) -> bool {
    c.is_ascii_alphabetic() || c == b'_' || c == b'$'
}

fn is_id_rest(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Length of a UTF-8-shaped sequence at the start of `s`. Like the original's
/// pattern this does not reject overlong forms or surrogates.
fn unicode_len(s: &[u8]) -> usize {
    let n = match s.first() {
        Some(0xc2..=0xdf) => 2,
        Some(0xe0..=0xef) => 3,
        Some(0xf0..=0xf4) => 4,
        _ => return 0,
    };
    if s.len() >= n && s[1..n].iter().all(|b| (0x80..=0xbf).contains(b)) { n } else { 0 }
}

fn unicode_id_len(s: &[u8]) -> usize {
    if s.starts_with(b"\xc2\xa0") || s.starts_with(b"\xef\xbb\xbf") { 0 } else { unicode_len(s) }
}

fn digits(s: &[u8]) -> usize {
    s.iter().take_while(|c| c.is_ascii_digit()).count()
}

fn exponent_len(s: &[u8]) -> usize {
    if !matches!(s.first(), Some(b'e' | b'E')) {
        return 0;
    }
    let sign = matches!(s.get(1), Some(b'+' | b'-')) as usize;
    let d = digits(&s[1 + sign..]);
    if d == 0 { 0 } else { 1 + sign + d }
}

/// Length of a decimal number and whether it is a plain integer.
fn number_len(s: &[u8]) -> (usize, bool) {
    let whole = digits(s);
    let mut n = whole;
    if s.get(n) == Some(&b'.') {
        let frac = digits(&s[n + 1..]);
        if whole == 0 && frac == 0 {
            return (0, false);
        }
        n += 1 + frac;
    }
    if n == 0 {
        return (0, false);
    }
    let e = exponent_len(&s[n..]);
    (n + e, n == whole && e == 0)
}

/// Length of `word`, optional white space and `<`.
fn directive_len(s: &[u8], word: &[u8]) -> Option<usize> {
    let rest = s.strip_prefix(word)?;
    let ws = rest.iter().take_while(|c| b" \t\r\n".contains(c)).count();
    (rest.get(ws) == Some(&b'<')).then_some(word.len() + ws + 1)
}

fn converts_back(d: f64, n: u64) -> bool {
    d < 18446744073709551616.0 && d as u64 == n
}

/// Encodes a code point; zero and invalid ones become a space.
fn encode(c: u32, out: &mut Vec<u8>) {
    let c = char::from_u32(c).filter(|c| *c != '\0').unwrap_or(' ');
    out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
}

impl Lexer {
    pub fn new(text: Rc<[u8]>, path: Rc<str>) -> Self {
        Lexer {
            stack: vec![Input { text, pos: 0, path, span: Span::START, line: 1 }],
            names: HashSet::new(),
            dependencies: Vec::new(),
            includes: Vec::new(),
            indicators: Vec::new(),
        }
    }

    fn top(&mut self) -> &mut Input {
        self.stack.last_mut().expect("the main input is never popped")
    }

    fn cur(&self) -> &Input {
        self.stack.last().expect("the main input is never popped")
    }

    pub fn in_main_file(&self) -> bool {
        self.stack.len() == 1
    }

    pub fn path(&self) -> Rc<str> {
        self.cur().path.clone()
    }

    /// Byte offset in the main text, used to place the cursor on errors.
    pub fn main_pos(&self) -> usize {
        self.stack[0].pos
    }

    pub fn location(&self, s: Span) -> Location {
        Location::new(s.first_line, s.first_col, s.last_line, s.last_col, self.path())
    }

    fn here(&self) -> Location {
        self.location(self.cur().span)
    }

    pub fn error(&self, msg: &str) -> Result<(), HardWarning> {
        let loc = Location::new(self.cur().line, -1, -1, -1, self.path());
        diag::log(Group::Error, &loc, "", cat!("Parser error: ", msg))
    }

    fn fail(&self, msg: &str) -> Result<Tok, HardWarning> {
        self.error(msg)?;
        Ok(Tok::Error)
    }

    fn intern(&mut self, s: &str) -> Name {
        if let Some(n) = self.names.get(s) {
            return n.clone();
        }
        let n: Name = Rc::from(s);
        self.names.insert(n.clone());
        n
    }

    fn rest(&self) -> &[u8] {
        let i = self.cur();
        &i.text[i.pos..]
    }

    /// Consumes `n` bytes as one scanner match.
    fn eat(&mut self, n: usize) {
        let i = self.top();
        let newlines = i.text[i.pos..i.pos + n].iter().filter(|c| **c == b'\n').count();
        i.line += newlines as i32;
        i.pos += n;
        i.span.last_col += n as i32;
    }

    fn step(&mut self) {
        let s = &mut self.top().span;
        s.first_line = s.last_line;
        s.first_col = s.last_col;
    }

    fn new_line(&mut self) {
        let s = &mut self.top().span;
        s.last_col = 1;
        s.last_line += 1;
        self.step();
    }

    /// Counts the line breaks inside a directive just consumed.
    fn count_lines(&mut self, matched: &[u8]) {
        let s = &mut self.top().span;
        for c in matched {
            if *c == b'\n' {
                s.last_line += 1;
                s.last_col = 1;
            }
        }
    }

    pub fn next(&mut self) -> Result<(Tok, Span), HardWarning> {
        self.step();
        let tok = self.scan()?;
        Ok((tok, self.cur().span))
    }

    fn scan(&mut self) -> Result<Tok, HardWarning> {
        loop {
            let text = self.cur().text.clone();
            let s = &text[self.cur().pos..];
            let Some(&c) = s.first() else {
                if self.stack.len() == 1 {
                    return Ok(Tok::Eof);
                }
                self.stack.pop();
                let first = self.cur().span.first_line;
                self.top().line = first;
                continue;
            };
            match c {
                b' ' | b'\t' => {
                    self.eat(1);
                    self.step();
                    continue;
                }
                b'\n' => {
                    self.eat(1);
                    self.new_line();
                    continue;
                }
                b'\r' | 0xa0 => {
                    self.eat(1);
                    continue;
                }
                b'"' => {
                    self.eat(1);
                    return self.string();
                }
                b'/' if s.get(1) == Some(&b'/') => {
                    self.eat(s.iter().position(|c| *c == b'\n').unwrap_or(s.len()));
                    continue;
                }
                b'/' if s.get(1) == Some(&b'*') => {
                    if !self.block_comment() {
                        return self.fail("Unterminated comment");
                    }
                    continue;
                }
                END_OF_MAIN => {
                    self.eat(1);
                    return Ok(Tok::EndOfMain);
                }
                _ => {}
            }
            if s.starts_with(b"\xc2\xa0") {
                self.eat(2);
                continue;
            }
            if s.starts_with(b"\xef\xbb\xbf") {
                self.eat(3);
                continue;
            }
            if let Some(n) = directive_len(s, b"include") {
                self.eat(n);
                self.count_lines(&s[..n]);
                if !self.include()? {
                    return self.fail("Unterminated include statement");
                }
                continue;
            }
            if let Some(n) = directive_len(s, b"use") {
                self.eat(n);
                self.count_lines(&s[..n]);
                return self.use_library();
            }
            if c.is_ascii_digit() || c == b'.' {
                if let Some(t) = self.number(s)? {
                    return Ok(t);
                }
            }
            if is_id_start(c) || unicode_id_len(s) > 0 {
                return self.identifier(s);
            }
            let two = match s.get(..2) {
                Some(b"<=") => Some(Tok::Le),
                Some(b">=") => Some(Tok::Ge),
                Some(b"==") => Some(Tok::EqEq),
                Some(b"!=") => Some(Tok::Ne),
                Some(b"&&") => Some(Tok::And),
                Some(b"||") => Some(Tok::Or),
                Some(b"<<") => Some(Tok::Shl),
                Some(b">>") => Some(Tok::Shr),
                _ => None,
            };
            return Ok(match two {
                Some(t) => {
                    self.eat(2);
                    t
                }
                None => {
                    self.eat(1);
                    Tok::Ch(c)
                }
            });
        }
    }

    fn block_comment(&mut self) -> bool {
        self.eat(2);
        loop {
            let s = self.rest();
            let Some(&c) = s.first() else { return false };
            if s.starts_with(b"*/") {
                self.eat(2);
                return true;
            }
            self.eat(1);
            if c == b'\n' {
                self.new_line();
            }
        }
    }

    fn string(&mut self) -> Result<Tok, HardWarning> {
        let mut out = Vec::new();
        loop {
            let text = self.cur().text.clone();
            let s = &text[self.cur().pos..];
            let hex = |from: usize, n: usize| -> Option<u32> {
                let h = s.get(from..from + n)?;
                if !h.iter().all(u8::is_ascii_hexdigit) {
                    return None;
                }
                u32::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok()
            };
            match s {
                [] => return self.fail("Unterminated string"),
                [b'"', ..] => {
                    self.eat(1);
                    return Ok(Tok::Str(Rc::from(out)));
                }
                [b'\n', ..] => {
                    self.eat(1);
                    self.new_line();
                }
                [b'\\', b'\n', ..] => {
                    self.eat(2);
                    self.new_line();
                }
                [b'\\', b'\r', b'\n', ..] => {
                    self.eat(3);
                    self.new_line();
                }
                [b'\\', e @ (b'n' | b't' | b'r' | b'\\' | b'"'), ..] => {
                    out.push(match e {
                        b'n' => b'\n',
                        b't' => b'\t',
                        b'r' => b'\r',
                        other => *other,
                    });
                    self.eat(2);
                }
                [b'\\', b'x', b'0'..=b'7', ..] if hex(2, 2).is_some() => {
                    let c = hex(2, 2).unwrap_or(0) as u8;
                    out.push(if c == 0 { b' ' } else { c });
                    self.eat(4);
                }
                [b'\\', b'u', ..] if hex(2, 4).is_some() => {
                    encode(hex(2, 4).unwrap_or(0), &mut out);
                    self.eat(6);
                }
                [b'\\', b'U', ..] if hex(2, 6).is_some() => {
                    encode(hex(2, 6).unwrap_or(0), &mut out);
                    self.eat(8);
                }
                [b'\\', ..] => {
                    self.eat(1);
                    diag::log(Group::Warning, &self.here(), "", cat!("Undefined escape sequence"))?;
                }
                _ => {
                    let n = unicode_len(s).max(1);
                    out.extend_from_slice(&s[..n]);
                    self.eat(n);
                }
            }
        }
    }

    fn number(&mut self, s: &[u8]) -> Result<Option<Tok>, HardWarning> {
        // A name may start with a digit; the longest match wins, numbers on a tie.
        let name = if s[0].is_ascii_digit() { s.iter().take_while(|c| is_id_rest(**c)).count() } else { 0 };
        let hex = match s {
            [b'0', b'x', h @ ..] => h.iter().take_while(|c| c.is_ascii_hexdigit()).count(),
            _ => 0,
        };
        let text = |n: usize| std::str::from_utf8(&s[..n]).unwrap_or_default().to_string();
        if hex > 0 && hex + 2 >= name {
            let t = text(hex + 2);
            self.eat(hex + 2);
            let (value, problem) = match u64::from_str_radix(&t[2..], 16) {
                Ok(n) if converts_back(n as f64, n) => (n as f64, None),
                Ok(n) => (n as f64, Some(cat!("Integer \"", t, "\" cannot be represented precisely"))),
                Err(_) => (u64::MAX as f64, Some(cat!("Hexadecimal constant \"", t, "\" too large"))),
            };
            if let Some(p) = problem {
                diag::log(Group::Warning, &self.here(), "", p)?;
            }
            return Ok(Some(Tok::Num(value)));
        }
        let (n, integer) = number_len(s);
        if n > 0 && n >= name {
            let t = text(n);
            self.eat(n);
            let value: f64 = t.parse().unwrap_or(f64::NAN);
            if integer && !t.parse::<u64>().is_ok_and(|i| converts_back(i as f64, i)) {
                let m = cat!("Integer \"", t, "\" cannot be represented precisely");
                diag::log(Group::Warning, &self.here(), "", m)?;
            }
            return Ok(Some(Tok::Num(value)));
        }
        if name == 0 {
            return Ok(None);
        }
        let t = text(name);
        self.eat(name);
        let m = cat!(
            "Variable names starting with digits (\"", t, "\") will be removed in future releases."
        );
        diag::log(Group::Deprecated, &self.here(), "", m)?;
        Ok(Some(Tok::Id(self.intern(&t))))
    }

    fn identifier(&mut self, s: &[u8]) -> Result<Tok, HardWarning> {
        let mut n = 0;
        let mut ascii = true;
        while n < s.len() {
            let c = s[n];
            if is_id_rest(c) || (n == 0 && c == b'$') {
                n += 1;
                continue;
            }
            let u = unicode_id_len(&s[n..]);
            if u == 0 {
                break;
            }
            ascii = false;
            n += u;
        }
        self.eat(n);
        if !ascii {
            return match ident::normalize(&s[..n]) {
                Ok(name) => Ok(Tok::Id(self.intern(&name))),
                Err(e) => self.fail(&e.message()),
            };
        }
        Ok(match &s[..n] {
            b"module" => Tok::Module,
            b"function" => Tok::Function,
            b"if" => Tok::If,
            b"else" => Tok::Else,
            b"let" => Tok::Let,
            b"assert" => Tok::Assert,
            b"echo" => Tok::Echo,
            b"for" => Tok::For,
            b"each" => Tok::Each,
            b"true" => Tok::True,
            b"false" => Tok::False,
            b"undef" => Tok::Undef,
            name => Tok::Id(self.intern(std::str::from_utf8(name).unwrap_or_default())),
        })
    }

    fn open_files(&self) -> Vec<String> {
        self.stack[1..].iter().map(|i| i.path.to_string()).collect()
    }

    fn directory(&self) -> String {
        fileutils::parent(&self.cur().path)
    }

    fn mcad_hint(&self, local: &str) -> Result<(), HardWarning> {
        if Path::new(local).components().next().is_some_and(|c| c.as_os_str() == "MCAD") {
            let m = cat!(
                "The MCAD library is no longer bundled with OpenSCAD. Download ",
                "<a href=\"https://github.com/openscad/MCAD/releases/download/2026.11/MCAD.zip\">MCAD.zip</a> ",
                "from <a href=\"https://github.com/openscad/MCAD/releases/tag/2026.11\">",
                "https://github.com/openscad/MCAD/releases/tag/2026.11</a> ",
                "and unzip it in your library folder '",
                fileutils::user_library_path(),
                "' (<b>File &rarr; Show Library Folder</b>).",
            );
            diag::log_plain(Group::HtmlLink, m)?;
        }
        Ok(())
    }

    /// Reads the file name of an `include` and switches to it. Returns false
    /// when the closing `>` is missing.
    fn include(&mut self) -> Result<bool, HardWarning> {
        let mut dir = String::new();
        let mut name = String::new();
        loop {
            let text = self.cur().text.clone();
            let s = &text[self.cur().pos..];
            match s.first() {
                None => return Ok(false),
                Some(b'>') => {
                    self.eat(1);
                    break;
                }
                Some(b'\n' | b'\r') => {
                    self.eat(1);
                    self.new_line();
                    let m = "new lines in 'include<>'-statement is not defined - behavior may change in the future";
                    diag::log(Group::Warning, &self.here(), "", cat!(m))?;
                }
                Some(b'\t') => self.eat(1),
                Some(_) => {
                    let run = s.iter().take_while(|c| !b"\t\r\n>".contains(c)).count();
                    match s[..run].iter().rposition(|c| *c == b'/') {
                        Some(slash) => {
                            dir = String::from_utf8_lossy(&s[..=slash]).into_owned();
                            self.eat(slash + 1);
                        }
                        None => {
                            name = String::from_utf8_lossy(&s[..run]).into_owned();
                            self.eat(run);
                        }
                    }
                }
            }
        }
        let local = fileutils::join(&dir, &name);
        let Some(full) = fileutils::find_valid_path(&self.directory(), &local, &self.open_files()) else {
            self.includes.push((local.clone(), local.clone()));
            let m = cat!("Can't find include file '", local, "'.");
            diag::log(Group::Warning, &self.here(), "", m)?;
            self.mcad_hint(&local)?;
            return Ok(true);
        };
        self.includes.push((local.clone(), full.clone()));
        if self.in_main_file() {
            self.indicators.push(Indicator { loc: self.here(), path: full.clone() });
        }
        self.dependencies.push(full.clone());
        match std::fs::read(&full) {
            Ok(text) => self.stack.push(Input {
                text: Rc::from(text),
                pos: 0,
                path: Rc::from(full),
                span: Span::START,
                line: 1,
            }),
            Err(_) => {
                let mut loc = self.here();
                loc.path = Rc::from(full);
                diag::log(Group::Warning, &loc, "", cat!("Can't open include file '", local, "'."))?;
            }
        }
        Ok(true)
    }

    fn use_library(&mut self) -> Result<Tok, HardWarning> {
        let mut name = String::new();
        loop {
            let text = self.cur().text.clone();
            let s = &text[self.cur().pos..];
            match s.first() {
                None => return self.fail("Unterminated use statement"),
                Some(b'>') => {
                    self.eat(1);
                    break;
                }
                Some(b'\n' | b'\r') => {
                    self.eat(1);
                    self.new_line();
                    let m = "new lines 'use<>'-statement is not defined - behavior may change in the future";
                    diag::log(Group::Warning, &self.here(), "", cat!(m))?;
                }
                Some(b'\t') => self.eat(1),
                Some(_) => {
                    let run = s.iter().take_while(|c| !b"\t\r\n>".contains(c)).count();
                    name = String::from_utf8_lossy(&s[..run]).into_owned();
                    self.eat(run);
                }
            }
        }
        match fileutils::find_valid_path(&self.directory(), &name, &self.open_files()) {
            Some(full) => {
                self.dependencies.push(full.clone());
                Ok(Tok::Use(full))
            }
            None => {
                let m = cat!("Can't open library '", name, "'.");
                diag::log(Group::Warning, &self.here(), "", m)?;
                self.mcad_hint(&name)?;
                Ok(Tok::Use(name))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex(s: &str) -> Vec<Tok> {
        let mut l = Lexer::new(Rc::from(s.as_bytes()), Rc::from(""));
        let mut out = Vec::new();
        loop {
            match l.next().unwrap().0 {
                Tok::Eof => return out,
                t => out.push(t),
            }
        }
    }

    #[test]
    fn numbers_and_digit_names() {
        assert_eq!(lex("1.5 .5 5. 1e3 0x1F"), [1.5, 0.5, 5.0, 1000.0, 31.0].map(Tok::Num));
        assert_eq!(lex("2D"), [Tok::Id(Rc::from("2D"))]);
        assert_eq!(lex("1e5x"), [Tok::Id(Rc::from("1e5x"))]);
        assert_eq!(lex("."), [Tok::Ch(b'.')]);
    }

    #[test]
    fn strings() {
        assert_eq!(lex(r#""a\n\x41\u00e9\U01F600""#), [Tok::Str(Rc::from("a\nA\u{e9}\u{1f600}".as_bytes()))]);
        assert_eq!(lex("\"open"), [Tok::Error]);
    }

    #[test]
    fn positions() {
        let mut l = Lexer::new(Rc::from(&b"a\n  bc"[..]), Rc::from(""));
        l.next().unwrap();
        let (_, s) = l.next().unwrap();
        assert_eq!((s.first_line, s.first_col, s.last_col), (2, 3, 5));
    }
}
