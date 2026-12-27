//! Reads groups, descriptions and value constraints from comments and attaches
//! them to the assignments they describe.

use crate::ast::{Expr, ExprKind, ExprRef, Literal, SourceFile};
use crate::location::Location;
use crate::numfmt;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Word(Vec<u8>),
    Ch(u8),
}

fn digits(s: &[u8]) -> usize {
    s.iter().take_while(|c| c.is_ascii_digit()).count()
}

fn number_len(s: &[u8]) -> usize {
    let sign = matches!(s.first(), Some(b'+' | b'-')) as usize;
    let whole = digits(&s[sign..]);
    let mut n = sign + whole;
    if s.get(n) == Some(&b'.') {
        let frac = digits(&s[n + 1..]);
        if whole + frac > 0 {
            n += 1 + frac;
        }
    } else if whole == 0 {
        return 0;
    }
    if n == sign {
        return 0;
    }
    if matches!(s.get(n), Some(b'e' | b'E')) {
        let esign = matches!(s.get(n + 1), Some(b'+' | b'-')) as usize;
        let e = digits(&s[n + 1 + esign..]);
        if e > 0 {
            n += 1 + esign + e;
        }
    }
    n
}

fn quoted(s: &[u8]) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        match (s[i], s.get(i + 1)) {
            (b'"', _) => return (out, i + 1),
            (b'\\', Some(e @ (b'n' | b't' | b'r' | b'\\' | b'"'))) => {
                out.push(match e {
                    b'n' => b'\n',
                    b't' => b'\t',
                    b'r' => b'\r',
                    other => *other,
                });
                i += 2;
            }
            // A stray backslash is dropped.
            (b'\\', _) => i += 1,
            (c, _) => {
                out.push(c);
                i += 1;
            }
        }
    }
    (out, i)
}

fn tokenize(s: &[u8]) -> Vec<Tok> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < s.len() {
        let rest = &s[i..];
        let word = rest.iter().take_while(|c| !b"([ ],\":)".contains(c)).count();
        let num = number_len(rest);
        if num > 0 && num >= word {
            let text = std::str::from_utf8(&rest[..num]).unwrap_or_default();
            out.push(Tok::Num(text.parse().unwrap_or(0.0)));
            i += num;
            continue;
        }
        match rest[0] {
            c @ (b'[' | b']' | b',' | b':') => {
                out.push(Tok::Ch(c));
                i += 1;
            }
            b'"' => {
                let (text, n) = quoted(&rest[1..]);
                out.push(Tok::Word(text));
                i += 1 + n;
            }
            b' ' | b'(' | b')' => i += 1,
            b'\t' if word == 1 => i += 1,
            _ => {
                out.push(Tok::Word(rest[..word].to_vec()));
                i += word;
            }
        }
    }
    out
}

fn literal(l: Literal) -> ExprRef {
    Expr::new(ExprKind::Literal(l), Location::none())
}

fn string(s: &[u8]) -> ExprRef {
    literal(Literal::String(Rc::from(s)))
}

fn vector(items: Vec<ExprRef>) -> ExprRef {
    Expr::new(ExprKind::Vector(items), Location::none())
}

/// A number, or words and numbers joined by spaces.
fn item(tokens: &mut &[Tok]) -> Option<ExprRef> {
    let n = tokens.iter().take_while(|t| !matches!(t, Tok::Ch(_))).count();
    let (run, rest) = tokens.split_at(n);
    *tokens = rest;
    if let [Tok::Num(v)] = run {
        return Some(literal(Literal::Number(*v)));
    }
    if !run.iter().any(|t| matches!(t, Tok::Word(_))) {
        return None;
    }
    let parts: Vec<Vec<u8>> = run
        .iter()
        .map(|t| match t {
            Tok::Num(v) => numfmt::stream(*v).into_bytes(),
            Tok::Word(w) => w.clone(),
            Tok::Ch(_) => unreachable!("the run ends before these"),
        })
        .collect();
    Some(string(&parts.join(&b' ')))
}

/// Parses a constraint such as `[1:10]`, `[a, b:Label]` or `5`.
pub fn parse_constraint(text: &[u8]) -> Option<ExprRef> {
    let tokens = tokenize(text);
    let num = |v: &f64| literal(Literal::Number(*v));
    let range = |begin, step, end| Expr::new(ExprKind::Range { begin, step, end }, Location::none());
    const COLON: Tok = Tok::Ch(b':');
    match &tokens[..] {
        [Tok::Ch(b'['), Tok::Num(a), c, Tok::Num(b), Tok::Ch(b']')] if *c == COLON => {
            return Some(range(num(a), None, num(b)));
        }
        [Tok::Ch(b'['), Tok::Num(a), c, Tok::Num(s), d, Tok::Num(b), Tok::Ch(b']')]
            if *c == COLON && *d == COLON =>
        {
            return Some(range(num(a), Some(num(s)), num(b)));
        }
        _ => {}
    }
    let mut rest = &tokens[..];
    if rest.first() != Some(&Tok::Ch(b'[')) {
        let e = item(&mut rest)?;
        return rest.is_empty().then_some(e);
    }
    rest = &rest[1..];
    let mut items = Vec::new();
    loop {
        let value = item(&mut rest)?;
        if rest.first() == Some(&COLON) {
            rest = &rest[1..];
            let label = item(&mut rest)?;
            items.push(vector(vec![value, label]));
        } else {
            items.push(value);
        }
        match rest.first()? {
            Tok::Ch(b',') => rest = &rest[1..],
            Tok::Ch(b']') if rest.len() == 1 => return Some(vector(items)),
            _ => return None,
        }
    }
}

fn is_escape(s: &[u8], i: usize) -> bool {
    s[i] == b'\\' && matches!(s.get(i + 1), Some(b'"' | b'\\'))
}

fn starts(s: &[u8], i: usize, what: &[u8]) -> bool {
    s.get(i..).is_some_and(|r| r.starts_with(what))
}

struct Group {
    name: Vec<u8>,
    line: i32,
}

fn group_name(comment: &[u8]) -> Option<Vec<u8>> {
    let mut names: Vec<&[u8]> = Vec::new();
    let mut rest = comment;
    while let Some(open) = rest.iter().position(|c| *c == b'[') {
        let Some(len) = rest[open + 1..].iter().position(|c| *c == b']') else { break };
        names.push(&rest[open + 1..open + 1 + len]);
        rest = &rest[open + len + 2..];
    }
    if names.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for n in names {
        if !out.is_empty() {
            out.push(b'-');
        }
        out.extend_from_slice(n);
    }
    Some(out)
}

/// Finds the group headers and the line of the first `{`, after which nothing
/// is a parameter.
fn scan(s: &[u8]) -> (Vec<Group>, i32) {
    let mut groups = Vec::new();
    let mut stop = None;
    let mut line = 1;
    let mut in_string = false;
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'\n' {
            line += 1;
        } else if in_string && is_escape(s, i) {
            i += 1;
        } else if s[i] == b'"' {
            in_string = !in_string;
        } else if !in_string && starts(s, i, b"//") {
            while i < s.len() && s[i] != b'\n' {
                i += 1;
            }
            line += 1;
        } else if !in_string && starts(s, i, b"/*") {
            i += 2;
            let start = i;
            let mut single_line = true;
            while i < s.len() && !starts(s, i, b"*/") {
                if s[i] == b'\n' {
                    line += 1;
                    single_line = false;
                }
                i += 1;
            }
            if single_line {
                if let Some(name) = group_name(&s[start..i]) {
                    groups.push(Group { name, line });
                }
            }
        } else if s[i] == b'{' {
            // Like the original, this does not make an exception for strings.
            stop.get_or_insert(line);
        }
        i += 1;
    }
    (groups, stop.unwrap_or(line))
}

/// The text of a line without its line ending.
fn line_text(s: &[u8], line: i32) -> &[u8] {
    if line < 1 {
        return b"";
    }
    let l = s.split(|c| *c == b'\n').nth(line as usize - 1).unwrap_or_default();
    l.strip_suffix(b"\r").unwrap_or(l)
}

/// The comment following an assignment, unless the line holds several.
fn trailing_comment(line: &[u8]) -> &[u8] {
    let mut in_string = false;
    let mut semicolons = 0;
    let mut i = 0;
    while i + 1 < line.len() {
        if in_string && is_escape(line, i) {
            i += 2;
            continue;
        }
        if line[i] == b'"' {
            in_string = !in_string;
        }
        if !in_string {
            if starts(line, i, b"//") {
                return &line[i + 2..];
            }
            if line[i] == b';' {
                if semicolons > 0 {
                    return b"";
                }
                semicolons += 1;
            }
        }
        i += 1;
    }
    b""
}

/// The text of a line consisting of a comment.
fn description(line: &[u8]) -> Vec<u8> {
    let Some(rest) = line.strip_prefix(b"//") else { return Vec::new() };
    let skip = rest.iter().take_while(|c| matches!(c, b' ' | b'\t')).count();
    let rest = &rest[skip..];
    let mut out = Vec::new();
    let mut i = 0;
    while i < rest.len() {
        if starts(rest, i, b"//") {
            out.push(b' ');
            i += 2;
        } else {
            out.push(rest[i]);
            i += 1;
        }
    }
    out
}

pub fn collect_parameters(text: &[u8], file: &mut SourceFile) {
    let (groups, stop) = scan(text);
    let full_path = file.full_path();
    for a in &mut file.scope.assignments {
        if !a.expr.as_ref().is_some_and(|e| e.is_literal()) {
            continue;
        }
        let loc = if a.overwritten_at.is_none() { &a.loc } else { &a.overwritten_at };
        let line = loc.first_line;
        let elsewhere = !loc.path.is_empty() && *loc.path != *file.filename && *loc.path != *full_path;
        if line >= stop || elsewhere {
            continue;
        }
        let comment = trailing_comment(line_text(text, line));
        let constraint = if comment.is_empty() { None } else { parse_constraint(comment) };
        a.annotations.parameter = Some(constraint.unwrap_or_else(|| string(b"")));
        let d = description(line_text(text, line - 1));
        if !d.is_empty() {
            a.annotations.description = Some(string(&d));
        }
        if let Some(g) = groups.iter().rev().find(|g| g.line < line) {
            a.annotations.group = Some(string(&g.name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cat;

    fn constraint(s: &str) -> String {
        parse_constraint(s.as_bytes()).map_or("-".into(), |e| String::from_utf8(cat!(e)).unwrap())
    }

    #[test]
    fn constraints() {
        assert_eq!(constraint(" [1:10]"), "[1 : 10]");
        assert_eq!(constraint("[1:0.5:10]"), "[1 : 0.5 : 10]");
        assert_eq!(constraint("[10]"), "[10]");
        assert_eq!(constraint("5"), "5");
        assert_eq!(constraint("[S:Small, 20:Big one]"), "[[\"S\", \"Small\"], [20, \"Big one\"]]");
        assert_eq!(constraint("5 mm wide"), "\"5 mm wide\"");
        assert_eq!(constraint("1 2"), "-");
        assert_eq!(constraint("[a, b"), "-");
        assert_eq!(constraint(""), "-");
    }

    #[test]
    fn groups_join_names() {
        assert_eq!(group_name(b" [A] x [B] ").unwrap(), b"A-B");
        assert_eq!(group_name(b" note "), None);
    }
}
