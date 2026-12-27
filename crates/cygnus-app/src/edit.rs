//! What the editor does with text, apart from showing it.
//! Positions count UTF-16 units, like those of a text view.

use crate::engine::Control;
use crate::highlight::{line_starts, Style, Token};
use cygnus_core::json;
use cygnus_core::numfmt::stream;
use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;

fn ascii(c: Option<&u16>) -> u8 {
    c.and_then(|c| u8::try_from(*c).ok()).filter(u8::is_ascii).unwrap_or(0)
}

fn is_word(c: u16) -> bool {
    c >= 0x80 || (c as u8).is_ascii_alphanumeric() || c == b'_' as u16 || c == b'$' as u16
}

/// Adds to the digit in front of the caret. Gives the part to replace, the
/// new number, and where the caret goes.
pub fn change_number(text: &[u16], caret: usize, up: bool, step: i64) -> Option<(Range<usize>, String, usize)> {
    let digit = |i: usize| ascii(text.get(i)).is_ascii_digit();
    let mut start = caret;
    let mut dot = false;
    while start > 0 && (digit(start - 1) || !dot && ascii(text.get(start - 1)) == b'.') {
        start -= 1;
        dot |= !digit(start);
    }
    if start > 0 && matches!(ascii(text.get(start - 1)), b'+' | b'-') {
        start -= 1;
    }
    if start > 0 && (ascii(text.get(start - 1)).is_ascii_alphabetic() || text[start - 1] == b'_' as u16) {
        return None;
    }
    let mut end = caret;
    while digit(end) || ascii(text.get(end)) == b'.' {
        end += 1;
    }
    let whole = String::from_utf16(&text[start..end]).ok()?;
    let number = whole.trim_end_matches('.');
    let signed = number.starts_with(['+', '-']);
    let digits = number.trim_start_matches(['+', '-']);
    let (before, after) = digits.split_once('.').unwrap_or((digits, ""));
    let at = caret - start;
    if after.contains('.') || !digits.ends_with(|c: char| c.is_ascii_digit()) || at <= signed as usize {
        return None;
    }
    let tail = number.len().checked_sub(at)?;
    let after_dot = number.find('.').is_some_and(|d| d >= at);
    let exponent = tail - after_dot as usize;
    let value: i64 = format!("{before}{after}").parse().ok()?;
    let value = if number.starts_with('-') { -value } else { value };
    let step = step.checked_mul(10i64.checked_pow(exponent as u32)?)?;
    let value = if up { value.checked_add(step)? } else { value.checked_sub(step)? };
    let mut new = format!("{:0>1$}", value.unsigned_abs(), after.len() + 1);
    if !after.is_empty() {
        new.insert(new.len() - after.len(), '.');
    }
    let mut new = format!("{new:0>tail$}");
    if value < 0 {
        new.insert(0, '-');
    } else if signed {
        new.insert(0, '+');
    }
    let caret = start + new.len() - tail;
    Some((start..end, new, caret))
}

/// Where the value of a parameter stands: after its name and `=`, up to the
/// `;`. If it has several, the last one counts.
pub fn value_of(text: &[u16], tokens: &[Token], name: &str) -> Option<Range<usize>> {
    let mut code: Vec<u8> = text.iter().map(|c| u8::try_from(*c).ok().filter(u8::is_ascii).unwrap_or(b'_')).collect();
    for t in tokens {
        let blank = match t.style {
            Style::Comment => b' ',
            Style::String => b'"',
            _ => continue,
        };
        code[t.range.clone()].fill(blank);
    }
    let name: Vec<u16> = name.encode_utf16().collect();
    let space = |i: usize| code.get(i).is_some_and(u8::is_ascii_whitespace);
    let word = |i: usize| text.get(i).is_some_and(|c| is_word(*c)) && code[i] != b'"' && code[i] != b' ';
    let (mut depth, mut at, mut found) = (0i32, 0, None);
    while at < code.len() {
        match code[at] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            _ if depth == 0 && word(at) => {
                let start = at;
                while word(at) {
                    at += 1;
                }
                let mut next = at;
                while space(next) {
                    next += 1;
                }
                if text[start..at] == name[..] && code.get(next) == Some(&b'=') && code.get(next + 1) != Some(&b'=') {
                    let end = (next..code.len()).find(|i| code[*i] == b';')?;
                    let first = (next + 1..end).find(|i| !space(*i))?;
                    let last = (first..end).rev().find(|i| !space(*i))?;
                    found = Some(first..last + 1);
                    at = end;
                }
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    found
}

/// How a new value of a parameter is written in place of `old`. None if what
/// stands there is not a plain value of the same kind.
pub fn written(old: &str, control: &Control, value: &str) -> Option<String> {
    let quoted = |v: &str| {
        let v = v.replace('\\', "\\\\").replace('"', "\\\"").replace('\n', "\\n").replace('\t', "\\t").replace('\r', "\\r");
        format!("\"{v}\"")
    };
    let is_text = |o: &str| o.len() > 1 && o.starts_with('"') && o.ends_with('"');
    let number = |v: &str| v.trim().parse::<f64>().ok();
    match control {
        Control::Check => matches!(old, "true" | "false").then(|| value.to_string()),
        Control::Text { .. } => is_text(old).then(|| quoted(value)),
        Control::Choice(items) => {
            let text = items.iter().find(|i| i.1 == value)?.2;
            (is_text(old) || number(old).is_some()).then(|| if text { quoted(value) } else { value.to_string() })
        }
        Control::Numbers { vector: false, .. } => number(old).map(|_| value.to_string()),
        Control::Numbers { .. } => {
            let new = value.trim().strip_prefix('[')?.strip_suffix(']')?;
            let inner = old.strip_prefix('[')?.strip_suffix(']')?;
            let (parts, new): (Vec<&str>, Vec<&str>) = (inner.split(',').collect(), new.split(',').collect());
            if parts.len() != new.len() {
                return None;
            }
            let mut out = Vec::new();
            for (part, new) in parts.iter().zip(new) {
                // The others keep all their digits, of which controls show only some.
                let same = number(part)? == number(new)? || stream(number(part)?) == stream(number(new)?);
                let space = &part[..part.len() - part.trim_start().len()];
                out.push(if same { part.to_string() } else { format!("{space}{}", new.trim()) });
            }
            Some(format!("[{}]", out.join(",")))
        }
    }
}

/// The position in a text of a line and column, both from 1. Columns count bytes.
pub fn position(text: &[u16], [line, column]: [usize; 2]) -> usize {
    let starts = line_starts(text);
    let Some(start) = starts.get(line.max(1) - 1).copied() else { return text.len() };
    let (mut at, mut bytes) = (start, 1);
    while bytes < column && text.get(at).is_some_and(|c| *c != b'\n' as u16) {
        bytes += match text[at] {
            0..=0x7f => 1,
            0x80..=0x7ff => 2,
            0xd800..=0xdfff => 2,
            _ => 3,
        };
        at += 1;
    }
    at
}

/// The position in UTF-16 of a byte in the same text.
pub fn from_byte(text: &str, byte: usize) -> usize {
    text.char_indices().take_while(|(i, _)| *i < byte).map(|(_, c)| c.len_utf16()).sum()
}

/// The functions and modules that are built in, with how to call them.
pub fn builtins() -> BTreeMap<&'static str, Vec<&'static str>> {
    let lines = include_str!("../data/builtins.txt").lines();
    lines
        .filter_map(|l| {
            let mut parts = l.split('\t');
            Some((parts.next()?, parts.collect()))
        })
        .collect()
}

pub struct Completion {
    /// How much of the text before the caret is replaced.
    pub typed: usize,
    pub words: Vec<String>,
}

/// What may follow the text before the caret.
pub fn complete(text: &[u16], caret: usize, tokens: &[Token], names: &[String], folders: &[String]) -> Option<Completion> {
    let line = text[..caret].iter().rposition(|c| *c == b'\n' as u16).map_or(0, |i| i + 1);
    let before = String::from_utf16_lossy(&text[line..caret]);
    if let Some(path) = path_after_use(&before) {
        let (folder, start) = path.rsplit_once('/').map_or(("", path), |(f, s)| (f, s));
        let mut words = Vec::new();
        for f in folders {
            let entries = std::fs::read_dir(Path::new(f).join(folder)).into_iter().flatten().flatten();
            let mut found: Vec<(bool, String)> = entries
                .map(|e| (!e.path().is_dir(), e.file_name().to_string_lossy().into_owned()))
                .filter(|(file, n)| n.starts_with(start) && !n.starts_with('.') && (!file || n.to_lowercase().ends_with(".scad")))
                .collect();
            found.sort();
            for (_, n) in found {
                if !words.contains(&n) {
                    words.push(n);
                }
            }
        }
        return Some(Completion { typed: start.encode_utf16().count(), words });
    }
    let inside = |t: &&Token| t.range.start < caret && caret <= t.range.end;
    if tokens.iter().find(inside).is_some_and(|t| matches!(t.style, Style::String | Style::Comment)) {
        return None;
    }
    let typed = text[line..caret].iter().rev().take_while(|c| is_word(**c)).count();
    let word = String::from_utf16_lossy(&text[caret - typed..caret]);
    if word.is_empty() || word.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let mut words: Vec<String> = builtins().keys().filter(|k| k.starts_with(&word)).map(|k| k.to_string()).collect();
    if words.is_empty() {
        words = names.iter().filter(|n| n.contains(&word)).cloned().collect();
        words.sort();
        words.dedup();
    }
    Some(Completion { typed, words })
}

/// A colour or a font that is being written.
#[derive(Debug, PartialEq)]
pub struct Wanted {
    pub color: bool,
    /// What to replace, with the quotes.
    pub range: Range<usize>,
    pub typed: String,
}

/// Whether the caret is where `color(` or `font=` wants a name.
pub fn wanted(text: &[u16], caret: usize, tokens: &[Token]) -> Option<Wanted> {
    let line = text[..caret].iter().rposition(|c| *c == b'\n' as u16).map_or(0, |i| i + 1);
    let before = String::from_utf16_lossy(&text[line..caret]);
    // What was typed of the name begins after the last quote.
    let quoted = before.matches('"').count() % 2 == 1;
    let (head, typed) = if quoted { before.rsplit_once('"')? } else { (before.as_str(), "") };
    let head = head.trim_end();
    let ends = |word: &str, sign: char| {
        let rest = head.strip_suffix(sign).map(str::trim_end).and_then(|h| h.strip_suffix(word));
        rest.is_some_and(|r| !r.ends_with(|c: char| c.is_alphanumeric() || c == '_' || c == '$'))
    };
    let color = ends("color", '(');
    if !color && !ends("font", '=') {
        return None;
    }
    let start = caret - typed.encode_utf16().count() - quoted as usize;
    if tokens.iter().any(|t| t.style == Style::Comment && t.range.start < start && start <= t.range.end) {
        return None;
    }
    let after = text.get(caret).copied();
    // There is a name already, or something else.
    if after.is_some_and(is_word) || !quoted && after == Some(b'"' as u16) {
        return None;
    }
    let end = caret + (quoted && after == Some(b'"' as u16)) as usize;
    Some(Wanted { color, range: start..end, typed: typed.into() })
}

/// The unfinished path after `use <` or `include <`.
fn path_after_use(line: &str) -> Option<&str> {
    let (start, path) = line.rsplit_once('<')?;
    let word = start.trim();
    (matches!(word, "use" | "include") && !path.contains('>')).then(|| path.trim_start())
}

/// How to call the function whose arguments the caret is in.
pub fn call_tip(text: &[u16], caret: usize) -> Option<String> {
    let mut depth = 0;
    let open = text[..caret].iter().rposition(|c| match u8::try_from(*c).unwrap_or(0) {
        b')' => {
            depth += 1;
            false
        }
        b'(' if depth == 0 => true,
        b'(' => {
            depth -= 1;
            false
        }
        _ => false,
    })?;
    let length = text[..open].iter().rev().take_while(|c| is_word(**c)).count();
    let name = String::from_utf16_lossy(&text[open - length..open]);
    builtins().get(name.as_str()).filter(|t| !t.is_empty()).map(|t| t.join("\n"))
}

pub struct Template {
    pub name: String,
    content: String,
}

impl Template {
    pub fn all(folders: &[String]) -> Vec<Template> {
        let mut out: Vec<Template> = Vec::new();
        for folder in folders {
            for e in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let file = std::fs::read(e.path()).ok().and_then(|t| json::parse(&t).ok());
                let part = |key: &str| match file.as_ref()?.get(key)? {
                    json::Json::String(s) => Some(String::from_utf8_lossy(s).into_owned()),
                    _ => None,
                };
                if let (Some(name), Some(content)) = (part("key"), part("content")) {
                    out.retain(|t| t.name != name);
                    out.push(Template { name, content });
                }
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    /// The text for a place `column` characters into a line, and where the caret goes in it.
    pub fn text(&self, column: usize, indent: &str) -> (String, usize) {
        let line = format!("\n{}", " ".repeat(column));
        let text = self.content.replace('\t', indent).replace('\n', &line);
        let caret = text.find("^~^").unwrap_or(text.len());
        let units = text[..caret].encode_utf16().count();
        (text.replacen("^~^", "", 1), units)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::highlight::tokens;

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    /// `|` marks the caret.
    fn changed(s: &str, up: bool) -> Option<String> {
        let caret = s.find('|').unwrap();
        let text = s.replace('|', "");
        let (range, new, at) = change_number(&units(&text), caret, up, 1)?;
        let mut out = format!("{}{new}{}", &text[..range.start], &text[range.end..]);
        out.insert(at, '|');
        Some(out)
    }

    #[test]
    fn values_of_parameters() {
        let find = |text: &str, name: &str| {
            let u = units(text);
            value_of(&u, &tokens(&u), name).map(|r| String::from_utf16_lossy(&u[r]))
        };
        let text = "include <a.scad>\n// w = 1;\nw = 40; // [1:50]\nmodule m(w = 3) { w = 4; }\nname = \"é; w = 9;\" ;\nv=[1, 2];";
        assert_eq!(find(text, "w").as_deref(), Some("40"));
        assert_eq!(find(text, "name").as_deref(), Some("\"é; w = 9;\""));
        assert_eq!(find(text, "v").as_deref(), Some("[1, 2]"));
        assert_eq!(find(text, "m"), None);
        assert_eq!(find("a = 1;\na = 2;", "a").as_deref(), Some("2"));
        assert_eq!(find("$fn = 1", "$fn"), None);
        assert_eq!(find("$fn = /* x */ 5 ;", "$fn").as_deref(), Some("5"));
    }

    #[test]
    fn values_are_written_like_the_old_ones() {
        let numbers = |vector| Control::Numbers { min: None, max: None, step: None, vector };
        assert_eq!(written("40", &numbers(false), "41.5").as_deref(), Some("41.5"));
        assert_eq!(written("a + 1", &numbers(false), "41.5"), None);
        assert_eq!(written("[1234.56789,  2, 3]", &numbers(true), "[1234.57, 5, 3]").as_deref(), Some("[1234.56789,  5, 3]"));
        assert_eq!(written("\"a\"", &Control::Text { longest: None }, "b\"\\c").as_deref(), Some(r#""b\"\\c""#));
        assert_eq!(written("true", &Control::Check, "false").as_deref(), Some("false"));
        let list = Control::Choice(vec![("One".into(), "1".into(), false), ("Two".into(), "2".into(), true)]);
        assert_eq!(written("1", &list, "2").as_deref(), Some("\"2\""));
        assert_eq!(written("\"2\"", &list, "1").as_deref(), Some("1"));
    }

    #[test]
    fn numbers_change_at_the_caret() {
        assert_eq!(changed("cube(9|)", true).as_deref(), Some("cube(10|)"));
        assert_eq!(changed("x = 1|5;", true).as_deref(), Some("x = 2|5;"));
        assert_eq!(changed("x = 0.0|5;", false).as_deref(), Some("x = -0.0|5;"));
        assert_eq!(changed("x = 0|.5;", true).as_deref(), Some("x = 1|.5;"));
        assert_eq!(changed("x = 1.29|;", true).as_deref(), Some("x = 1.30|;"));
        assert_eq!(changed("x = -1|;", true).as_deref(), Some("x = +0|;"));
        assert_eq!(changed("a1|", true), None);
        assert_eq!(changed("x = |5", true), None);
        assert_eq!(changed("|", true), None);
        assert_eq!(changed("x = -|5", true), None);
    }

    #[test]
    fn positions() {
        let u = units("aé\n€b😀c");
        assert_eq!(position(&u, [1, 1]), 0);
        assert_eq!(position(&u, [2, 4]), 4);
        assert_eq!(position(&u, [2, 9]), 7);
        assert_eq!(position(&u, [9, 1]), u.len());
        assert_eq!(from_byte("é€b", 5), 2);
    }

    #[test]
    fn completion() {
        let with = |s: &str| {
            let u = units(s);
            complete(&u, u.len(), &tokens(&u), &["my_circle".into()], &[]).map(|c| (c.typed, c.words))
        };
        assert_eq!(with("x = 1;\n circ"), Some((4, vec!["circle".into()])));
        assert_eq!(with("cle"), Some((3, vec!["my_circle".into()])));
        assert_eq!(with("// circ"), None);
        assert_eq!(with("x = 12"), None);
        let folder = format!("{}/../../examples", env!("CARGO_MANIFEST_DIR"));
        let u = units("use <Basics/CS");
        let c = complete(&u, u.len(), &tokens(&u), &[], &[folder]).unwrap();
        assert!(c.typed == 2 && c.words.contains(&"CSG.scad".to_string()), "{:?}", c.words);
    }

    #[test]
    fn colors_and_fonts_are_wanted() {
        let with = |s: &str| {
            let (before, after) = s.split_once('|').unwrap();
            let u = units(&format!("{before}{after}"));
            wanted(&u, before.len(), &tokens(&u)).map(|w| (w.color, w.range, w.typed))
        };
        assert_eq!(with("color(|"), Some((true, 6..6, "".into())));
        assert_eq!(with("color(|) cube();"), Some((true, 6..6, "".into())));
        assert_eq!(with("color( \"re|\")"), Some((true, 7..11, "re".into())));
        assert_eq!(with("text(\"a\", font = \"Arial B|"), Some((false, 17..25, "Arial B".into())));
        for none in ["color(\"red\"|)", "color(|\"red\")", "mycolor(|", "color([|", "// color(|", "color(|c)", "\"color(|\"", "$font=|"] {
            assert_eq!(with(none), None, "{none}");
        }
    }

    #[test]
    fn tips() {
        let tip = |s: &str| call_tip(&units(s), s.len());
        assert!(tip("cube(max(1, 2), ").unwrap().starts_with("cube(size)"));
        assert_eq!(tip("cube(1)"), None);
    }

    #[test]
    fn templates() {
        let folder = format!("{}/../../templates", env!("CARGO_MANIFEST_DIR"));
        let all = Template::all(&[folder]);
        assert_eq!(all.len(), 7);
        let module = all.iter().find(|t| t.name == "module").unwrap();
        assert_eq!(module.text(2, "  "), ("module () {\n    \n  }".into(), 7));
    }
}
