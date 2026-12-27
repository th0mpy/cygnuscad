//! What is wrong with a design, said on the lines it is about.

use crate::edit;
use crate::engine::Line;
use crate::highlight::{self, line_starts, Style, Token};
use crate::i18n::tr;
use cygnus_core::diag::Group;
use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    /// From 0.
    pub line: usize,
    /// The word it is about, counted from the start of the line.
    pub word: Option<Range<usize>>,
    pub error: bool,
    pub text: String,
    /// What was probably meant instead of the word.
    pub fix: Option<String>,
}

/// More would hide the design instead of explaining it.
const MOST: usize = 50;

/// How far a word may be from the line of its message, in statements over several lines.
const NEAR: usize = 20;

pub fn is_error(group: Group) -> bool {
    matches!(group, Group::Error | Group::ParserError | Group::UiError | Group::ExportError)
}

pub fn is_warning(group: Group) -> bool {
    use Group as G;
    matches!(group, G::Warning | G::UiWarning | G::FontWarning | G::ExportWarning | G::Deprecated)
}

/// The number of different warnings and errors.
pub fn count(lines: &[Line]) -> usize {
    let mut seen: Vec<(&str, usize, &str)> = Vec::new();
    for l in lines.iter().filter(|l| is_error(l.group) || is_warning(l.group)) {
        let this = (l.file.as_str(), l.line, l.message.as_str());
        // This one only repeats that there was another.
        if l.message != "Compilation failed!" && !seen.contains(&this) {
            seen.push(this);
        }
    }
    seen.len()
}

/// The kinds of names, in the order the engine gives them.
const KINDS: [&str; 3] = ["variable", "module", "function"];

/// The kind and the name in messages such as `Ignoring unknown module 'spere'`.
fn unknown(message: &str) -> Option<(usize, &str)> {
    let rest = message.strip_prefix("Ignoring unknown ")?;
    let (kind, name) = rest.split_once(' ')?;
    let kind = KINDS.iter().position(|k| *k == kind)?;
    Some((kind, name.trim_matches(['"', '\''])))
}

fn is_word(c: u16) -> bool {
    c >= 0x80 || (c as u8).is_ascii_alphanumeric() || c == b'_' as u16 || c == b'$' as u16
}

/// All words outside of comments and strings.
fn words(text: &[u16], tokens: &[Token]) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let mut quiet = tokens.iter().filter(|t| matches!(t.style, Style::Comment | Style::String)).peekable();
    let mut at = 0;
    while at < text.len() {
        while quiet.next_if(|t| t.range.end <= at).is_some() {}
        if let Some(t) = quiet.peek().filter(|t| t.range.start <= at) {
            at = t.range.end;
        } else if is_word(text[at]) {
            let end = text[at..].iter().position(|c| !is_word(*c)).map_or(text.len(), |n| at + n);
            out.push((at..end, String::from_utf16_lossy(&text[at..end])));
            at = end;
        } else {
            at += 1;
        }
    }
    out
}

/// Names that get a value somewhere in the text, also as parameters.
fn assigned(text: &[u16], words: &[(Range<usize>, String)]) -> Vec<String> {
    let after = |i: usize| text[i..].iter().find(|c| **c > 32).copied().unwrap_or(0);
    let mut parameters = 0..0;
    let mut out = Vec::new();
    for (i, (r, w)) in words.iter().enumerate() {
        if matches!(w.as_str(), "module" | "function") {
            let start = words.get(i + 1).map_or(r.end, |n| n.0.end);
            let start = if after(r.end) == b'(' as u16 { r.end } else { start };
            let mut depth = 0;
            let end = text[start..].iter().position(|c| {
                depth += (*c == b'(' as u16) as i32 - (*c == b')' as u16) as i32;
                *c == b')' as u16 && depth <= 0
            });
            parameters = start..end.map_or(start, |e| start + e);
            continue;
        }
        let next = text[r.end..].iter().position(|c| *c > 32).map(|n| r.end + n);
        let equals = next.is_some_and(|n| text[n] == b'=' as u16 && text.get(n + 1) != Some(&(b'=' as u16)));
        let digit = w.starts_with(|c: char| c.is_ascii_digit());
        if (equals || parameters.contains(&r.start)) && !digit && !out.contains(w) {
            out.push(w.clone());
        }
    }
    out
}

/// Letters to change, add, leave out or swap to get from one word to another.
fn distance(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut rows = vec![(0..=b.len()).collect::<Vec<usize>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let changed = rows[i - 1][j - 1] + (a[i - 1] != b[j - 1]) as usize;
            let mut best = changed.min(rows[i - 1][j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            row.push(best);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}

/// The one name that is close enough to be what was meant.
fn closest(word: &str, names: impl IntoIterator<Item = String>) -> Option<String> {
    let most = match word.chars().count() {
        0..=2 => 0,
        3..=5 => 1,
        _ => 2,
    };
    let mut best: Option<(usize, String)> = None;
    let mut tied = false;
    for n in names.into_iter().filter(|n| n != word) {
        // Only capitals that differ are the smallest mistake.
        let d = if n.to_lowercase() == word.to_lowercase() { 0 } else { distance(word, &n) };
        if d > most {
            continue;
        }
        match &best {
            Some((b, old)) if d == *b => tied |= *old != n,
            Some((b, _)) if d > *b => {}
            _ => (best, tied) = (Some((d, n)), false),
        }
    }
    best.filter(|_| !tied).map(|b| b.1)
}

/// All the names of a kind that a design can use.
fn known(kind: usize, own: &[Vec<String>; 3], text: &[u16], words: &[(Range<usize>, String)]) -> Vec<String> {
    let mut out = own[kind].clone();
    if kind == 0 {
        out.extend(assigned(text, words));
        out.extend(["$fn", "$fa", "$fs", "$t", "$children", "$preview", "$vpr", "$vpt", "$vpd", "$vpf", "PI"].map(String::from));
    } else {
        // Both are in the same list.
        let wanted = |n: &&str| highlight::is_function(n) == (kind == 2);
        out.extend(edit::builtins().into_keys().filter(wanted).map(String::from));
    }
    out
}

/// The notes for a text that is in the file `path`.
pub fn notes(lines: &[Line], path: &str, text: &str, own: &[Vec<String>; 3]) -> Vec<Note> {
    let text: Vec<u16> = text.encode_utf16().collect();
    let starts = line_starts(&text);
    let words = words(&text, &highlight::tokens(&text));
    let end = |line: usize| starts.get(line + 1).map_or(text.len(), |s| s - 1);
    let blank = |line: usize| text[starts[line]..end(line)].iter().all(|c| *c <= 32);
    let mut out: Vec<Note> = Vec::new();
    for l in lines.iter().filter(|l| l.line > 0 && l.file == path) {
        let error = is_error(l.group);
        if out.len() == MOST || !error && !is_warning(l.group) || text.is_empty() {
            continue;
        }
        let mut note = Note { line: (l.line - 1).min(starts.len() - 1), word: None, error, text: l.message.clone(), fix: None };
        if let Some((kind, name)) = unknown(&l.message) {
            let near = starts[note.line]..end((note.line + NEAR).min(starts.len() - 1)) + 1;
            if let Some((r, _)) = words.iter().find(|w| w.1 == name && near.contains(&w.0.start)) {
                note.line = starts.partition_point(|s| *s <= r.start) - 1;
                let start = starts[note.line];
                note.word = Some(r.start - start..r.end - start);
                note.fix = closest(name, known(kind, own, &text, &words));
            }
            let kind = ["There is no variable “%1”.", "There is no module “%1”.", "There is no function “%1”."][kind];
            note.text = tr(kind).replace("%1", name);
        } else if l.message == "Parser error: syntax error" {
            note.text = tr("This cannot be read. Look for a missing ; or bracket here or just before.");
            // At the end of the text there is nothing to see.
            while note.line > 0 && blank(note.line) {
                note.line -= 1;
            }
        }
        if !out.contains(&note) {
            out.push(note);
        }
    }
    out.sort_by_key(|n| n.line);
    out
}

/// The notes that still hold after lines were changed: `gone` line ends were
/// replaced by `more` of them in line `at`.
pub fn keep(notes: &[Note], at: usize, gone: usize, more: usize) -> Vec<Note> {
    let stays = |n: &&Note| n.line < at || n.line > at + gone;
    let moved = |n: &Note| Note { line: if n.line > at { n.line + more - gone } else { n.line }, ..n.clone() };
    notes.iter().filter(stays).map(moved).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(group: Group, line: usize, message: &str) -> Line {
        Line { group, text: message.into(), message: message.into(), file: "/a.scad".into(), line }
    }

    fn all(text: &str, lines: &[Line]) -> Vec<Note> {
        let own = [vec!["hole".into(), "width".into()], vec!["rounded_box".into()], vec!["half".into()]];
        notes(lines, "/a.scad", text, &own)
    }

    #[test]
    fn suggests_names() {
        let text = "// hoel\nhole = 5;\ncube([1,\n  hoel, 3]);\nspere(2); cyl();\nx = haf(2);";
        let n = all(text, &[
            line(Group::Warning, 3, "Ignoring unknown variable \"hoel\""),
            line(Group::Warning, 5, "Ignoring unknown module 'spere'"),
            line(Group::Warning, 5, "Ignoring unknown module 'spere'"),
            line(Group::Warning, 5, "Ignoring unknown module 'cyl'"),
            line(Group::Warning, 6, "Ignoring unknown function 'haf'"),
        ]);
        let short: Vec<_> = n.iter().map(|n| (n.line, n.word.clone(), n.fix.as_deref())).collect();
        assert_eq!(short, [
            (3, Some(2..6), Some("hole")),
            (4, Some(0..5), Some("sphere")),
            (4, Some(10..13), None),
            (5, Some(4..7), Some("half")),
        ]);
        assert_eq!(n[0].text, "There is no variable “hoel”.");
        assert_eq!(count(&[line(Group::Warning, 1, "a"), line(Group::Warning, 1, "a"), line(Group::Error, 0, "Compilation failed!")]), 1);
    }

    #[test]
    fn parameters_are_names() {
        let text = "module m(size, wall = 2) { cube(sise); }\nm(1);";
        assert_eq!(all(text, &[line(Group::Warning, 1, "Ignoring unknown variable \"sise\"")])[0].fix.as_deref(), Some("size"));
    }

    #[test]
    fn no_guess_between_two() {
        assert_eq!(closest("hoe", ["hole".into(), "home".into()]), None);
        assert_eq!(closest("Width", ["width".into(), "widths".into()]).as_deref(), Some("width"));
        assert_eq!(closest("a", ["b".into()]), None);
        assert_eq!(distance("hoel", "hole"), 1);
    }

    #[test]
    fn errors_at_the_end_go_to_the_last_text() {
        let n = all("cube(10)\n\n", &[line(Group::ParserError, 3, "Parser error: syntax error")]);
        assert_eq!((n[0].line, n[0].error), (0, true));
        assert_eq!(all("", &[line(Group::ParserError, 1, "Parser error: syntax error")]), []);
    }

    #[test]
    fn other_files_are_left_out() {
        let mut l = line(Group::Warning, 1, "x");
        l.file = "/b.scad".into();
        assert_eq!(all("cube();", &[l, line(Group::Echo, 1, "x")]), []);
    }

    #[test]
    fn move_with_their_lines() {
        let at = |line| Note { line, word: None, error: false, text: String::new(), fix: None };
        let lines = |n: Vec<Note>| n.iter().map(|n| n.line).collect::<Vec<_>>();
        let n = [at(1), at(3), at(6)];
        assert_eq!(lines(keep(&n, 3, 0, 0)), [1, 6]);
        assert_eq!(lines(keep(&n, 2, 0, 2)), [1, 5, 8]);
        assert_eq!(lines(keep(&n, 2, 1, 0)), [1, 5]);
    }
}
