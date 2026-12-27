//! Splits the text of a design for colouring, folding and matching brackets.
//! Works on UTF-16 because that is what positions in a text view count.

use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    Text,
    Keyword,
    Transformation,
    Boolean,
    Function,
    Model,
    Operator,
    String,
    Number,
    Variable,
    Special,
    Comment,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub range: Range<usize>,
    pub style: Style,
}

const WORDS: [(Style, &str); 6] = [
    (Style::Keyword, "module function echo import projection render return if else let for each assert use include"),
    (
        Style::Transformation,
        "translate rotate scale linear_extrude rotate_extrude resize mirror multmatrix color offset hull minkowski children",
    ),
    (Style::Boolean, "union difference intersection intersection_for"),
    (
        Style::Function,
        "abs sign rands min max sin cos asin acos tan atan atan2 round ceil floor pow sqrt exp len log ln str chr ord \
         concat lookup search version version_num norm cross parent_module dxf_dim dxf_cross is_undef is_list is_num \
         is_bool is_string is_function is_object",
    ),
    (Style::Model, "sphere cube cylinder polyhedron square polygon text circle surface roof"),
    (Style::Number, "true false undef PI"),
];

fn is_word(c: u16) -> bool {
    c >= 0x80 || (c as u8).is_ascii_alphanumeric() || c == b'_' as u16
}

fn word_style(word: &[u16]) -> Style {
    let word = String::from_utf16_lossy(word);
    WORDS.iter().find(|w| w.1.split_whitespace().any(|k| k == word)).map_or(Style::Variable, |w| w.0)
}

/// Whether a word is a function that is built in.
pub fn is_function(word: &str) -> bool {
    // The rest are written in other colours.
    WORDS[3].1.split_whitespace().any(|w| w == word) || matches!(word, "textmetrics" | "fontmetrics" | "object" | "has_key")
}

/// The length of the number at the start, with its sign, or 0.
fn number(text: &[u16]) -> usize {
    let at = |i: usize| text.get(i).map_or(0, |c| if *c < 0x80 { *c as u8 } else { 0 });
    let digits = |mut i: usize| {
        while at(i).is_ascii_digit() {
            i += 1;
        }
        i
    };
    let start = matches!(at(0), b'+' | b'-') as usize;
    let whole = digits(start);
    let mut end = whole;
    if at(whole) == b'.' {
        let fraction = digits(whole + 1);
        if whole > start || fraction > whole + 1 {
            end = fraction;
        }
    }
    if end == start {
        return 0;
    }
    if matches!(at(end), b'e' | b'E') {
        let exponent = end + 1 + matches!(at(end + 1), b'+' | b'-') as usize;
        if digits(exponent) > exponent {
            end = digits(exponent);
        }
    }
    end
}

/// The parts of a text that are not plain, in order.
pub fn tokens(text: &[u16]) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let ch = |i: usize| text.get(i).map_or(0, |c| if *c < 0x80 { *c as u8 } else { 0 });
    let until = |mut i: usize, stop: &dyn Fn(usize) -> bool| {
        while i < text.len() && !stop(i) {
            i += 1;
        }
        i
    };
    let mut i = 0;
    while i < text.len() {
        let start = i;
        let style = match ch(i) {
            b'/' if ch(i + 1) == b'/' => {
                i = until(i, &|i| ch(i) == b'\n');
                Style::Comment
            }
            b'/' if ch(i + 1) == b'*' => {
                i = until(i + 2, &|i| ch(i) == b'*' && ch(i + 1) == b'/');
                i = (i + 2).min(text.len());
                Style::Comment
            }
            b'"' => {
                i += 1;
                while i < text.len() && ch(i) != b'"' {
                    i += if ch(i) == b'\\' { 2 } else { 1 };
                }
                i = (i + 1).min(text.len());
                Style::String
            }
            c => {
                let (n, w) = (number(&text[i..]), until(i, &|i| !is_word(text[i])) - i);
                if n > 0 && n >= w {
                    i += n;
                    Style::Number
                } else if w > 0 {
                    i += w;
                    let style = word_style(&text[start..i]);
                    let name = String::from_utf16_lossy(&text[start..i]);
                    let path = until(i, &|i| !ch(i).is_ascii_whitespace());
                    if matches!(name.as_str(), "use" | "include") {
                        let close = until(path, &|i| ch(i) == b'>');
                        if ch(path) != b'<' || close == text.len() {
                            // Also allowed as the name of a variable.
                            Style::Variable
                        } else {
                            out.push(Token { range: start..i, style });
                            i = close + 1;
                            out.push(Token { range: path..i, style: Style::String });
                            continue;
                        }
                    } else {
                        style
                    }
                } else if c == b'$' && text.get(i + 1).is_some_and(|c| is_word(*c)) {
                    i = until(i + 1, &|i| !is_word(text[i]));
                    Style::Special
                } else {
                    i += 1;
                    if b"+-*/%^<>=!&|#".contains(&c) && c != 0 { Style::Operator } else { Style::Text }
                }
            }
        };
        if style != Style::Text {
            out.push(Token { range: start..i, style });
        }
    }
    out
}

/// Where each line starts.
pub fn line_starts(text: &[u16]) -> Vec<usize> {
    let after = text.iter().enumerate().filter(|(_, c)| **c == b'\n' as u16).map(|(i, _)| i + 1);
    std::iter::once(0).chain(after).collect()
}

/// Brackets outside of strings and comments.
fn brackets<'a>(text: &'a [u16], tokens: &'a [Token]) -> impl Iterator<Item = (usize, u8)> + 'a {
    let mut next = 0;
    text.iter().enumerate().filter_map(move |(i, c)| {
        while tokens.get(next).is_some_and(|t| t.range.end <= i) {
            next += 1;
        }
        let inside = tokens.get(next).is_some_and(|t| t.range.contains(&i));
        let c = u8::try_from(*c).ok()?;
        (!inside && b"()[]{}".contains(&c)).then_some((i, c))
    })
}

/// The first and last line of each part that can be folded away.
pub fn folds(text: &[u16], tokens: &[Token], starts: &[usize]) -> Vec<(usize, usize)> {
    let line = |at: usize| starts.partition_point(|s| *s <= at) - 1;
    let mut open = Vec::new();
    let mut out: Vec<(usize, usize)> = Vec::new();
    for (i, c) in brackets(text, tokens) {
        match c {
            b'{' | b'[' => open.push(line(i)),
            b'}' | b']' => out.extend(open.pop().map(|first| (first, line(i)))),
            _ => {}
        }
    }
    let comments = tokens.iter().filter(|t| t.style == Style::Comment);
    out.extend(comments.map(|t| (line(t.range.start), line(t.range.end.max(1) - 1))));
    out.retain(|f| f.0 < f.1);
    // The largest one that starts on a line.
    out.sort_by_key(|f| (f.0, std::cmp::Reverse(f.1)));
    out.dedup_by_key(|f| f.0);
    out
}

/// The bracket at a place and the one that belongs to it, if there is one.
pub fn matching(text: &[u16], tokens: &[Token], at: usize) -> Option<(usize, Option<usize>)> {
    let all: Vec<(usize, u8)> = brackets(text, tokens).collect();
    let here = all.iter().position(|b| b.0 == at)?;
    let kind = b"()[]{}".iter().position(|c| *c == all[here].1)?;
    let (open, close) = (b"()[]{}"[kind & !1], b"()[]{}"[kind | 1]);
    let mut depth = 0;
    let mut find = |rest: &mut dyn Iterator<Item = &(usize, u8)>, opening: u8| {
        rest.filter(|b| b.1 == open || b.1 == close).find_map(|b| {
            depth += if b.1 == opening { 1 } else { -1 };
            (depth == 0).then_some(b.0)
        })
    };
    let other = if kind % 2 == 0 {
        find(&mut all[here..].iter(), open)
    } else {
        find(&mut all[..=here].iter().rev(), close)
    };
    Some((at, other))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn units(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    fn styles(s: &str) -> Vec<(String, Style)> {
        let u = units(s);
        tokens(&u).into_iter().map(|t| (String::from_utf16_lossy(&u[t.range]), t.style)).collect()
    }

    #[test]
    fn words_and_numbers() {
        let found = styles("cube(3d, $fn=-1.5e3); // x\nuse <a/b.scad>\n\"a\\\"b\" höhe use=1");
        let expected = [
            ("cube", Style::Model),
            ("3d", Style::Variable),
            ("$fn", Style::Special),
            ("=", Style::Operator),
            ("-1.5e3", Style::Number),
            ("// x", Style::Comment),
            ("use", Style::Keyword),
            ("<a/b.scad>", Style::String),
            ("\"a\\\"b\"", Style::String),
            ("höhe", Style::Variable),
            ("use", Style::Variable),
            ("=", Style::Operator),
            ("1", Style::Number),
        ];
        assert_eq!(found, expected.map(|(a, b)| (a.to_string(), b)));
    }

    #[test]
    fn unfinished_text_is_fine() {
        for s in ["/* a", "\"abc", "\"abc\\", "use <", "$", "", "/*"] {
            tokens(&units(s));
        }
    }

    #[test]
    fn folding_and_brackets() {
        let u = units("module a() {\n  x([\n1]);\n}\n/* b\n*/ c({)");
        let t = tokens(&u);
        assert_eq!(folds(&u, &t, &line_starts(&u)), [(0, 3), (1, 2), (4, 5)]);
        assert_eq!(matching(&u, &t, 8), Some((8, Some(9))));
        assert_eq!(matching(&u, &t, 9), Some((9, Some(8))));
        let last = u.len() - 2;
        assert_eq!(matching(&u, &t, last), Some((last, None)));
        assert_eq!(matching(&u, &t, 0), None);
    }
}
