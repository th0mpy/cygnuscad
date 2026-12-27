//! Reads the elements of an SVG file.
//!
//! Nothing outside the file is ever loaded, so entities that refer to other
//! files stay empty.

use quick_xml::events::Event;
use quick_xml::{Reader, XmlVersion};
use std::collections::HashMap;

pub type Attributes = HashMap<String, String>;

pub enum Tag<'a> {
    Start(&'a str, Attributes),
    End(&'a str),
}

/// Entities within entities, at most.
const DEPTH: usize = 40;
/// Elements within elements, at most.
const NESTING: usize = 256;

/// What a file says about its entities.
#[derive(Default)]
struct Entities {
    known: HashMap<String, String>,
    /// More of them may be declared somewhere else.
    incomplete: bool,
}

impl Entities {
    fn get(&self, name: &str) -> Option<&str> {
        let builtin = quick_xml::escape::resolve_predefined_entity(name);
        builtin.or_else(|| self.known.get(name).map(String::as_str)).or(self.incomplete.then_some(""))
    }

    /// Reads what follows `<!DOCTYPE`.
    fn read(doctype: &str) -> Entities {
        let mut e = Entities::default();
        let (head, mut rest) = doctype.split_once('[').unwrap_or((doctype, ""));
        e.incomplete = head.contains("SYSTEM") || head.contains("PUBLIC");
        while let Some(start) = rest.find(['<', '%']) {
            rest = &rest[start..];
            if let Some(comment) = rest.strip_prefix("<!--") {
                rest = comment.split_once("-->").map_or("", |c| c.1);
            } else if let Some(declaration) = rest.strip_prefix("<!ENTITY") {
                rest = e.declare(declaration);
            } else {
                e.incomplete |= rest.starts_with('%');
                rest = &rest[1..];
            }
        }
        e
    }

    /// Returns what comes after the declaration.
    fn declare<'a>(&mut self, text: &'a str) -> &'a str {
        let text = text.trim_start();
        let (name, value) = text.split_once(|c: char| c.is_whitespace()).unwrap_or((text, ""));
        let value = value.trim_start();
        if let Some(quote) = value.chars().next().filter(|c| matches!(c, '"' | '\'')) {
            let (value, rest) = value[1..].split_once(quote).unwrap_or((&value[1..], ""));
            // The first declaration counts.
            self.known.entry(name.into()).or_insert(value.into());
            return rest;
        }
        if name != "%" {
            self.known.entry(name.into()).or_default();
        }
        value.split_once('>').map_or("", |v| v.1)
    }
}

fn decode(data: &[u8]) -> Option<String> {
    let wide = |order: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = data[2..].as_chunks().0.iter().map(|b| order(*b)).collect();
        String::from_utf16(&units).ok()
    };
    match data {
        [0xff, 0xfe, ..] => return wide(u16::from_le_bytes),
        [0xfe, 0xff, ..] => return wide(u16::from_be_bytes),
        _ => {}
    }
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    if let Ok(text) = std::str::from_utf8(data) {
        return Some(text.into());
    }
    let head = String::from_utf8_lossy(&data[..data.len().min(200)]).to_ascii_lowercase();
    let declaration = head.split_once("?>")?.0;
    let latin = ["iso-8859-1", "windows-1252", "latin1"].iter().any(|n| declaration.contains(n));
    latin.then(|| data.iter().map(|b| *b as char).collect())
}

/// Visits all tags in order. `Ok(false)` if the file is not valid.
pub fn read<E>(data: &[u8], mut visit: impl FnMut(Tag) -> Result<(), E>) -> Result<bool, E> {
    let Some(text) = decode(data) else { return Ok(false) };
    let mut reader = Reader::from_str(&text);
    let mut entities = Entities::default();
    let mut open = 0;
    let mut has_root = false;
    loop {
        let Ok(event) = reader.read_event() else { return Ok(false) };
        let empty = matches!(event, Event::Empty(_));
        match event {
            Event::Start(tag) | Event::Empty(tag) => {
                if open == 0 && std::mem::replace(&mut has_root, true) {
                    return Ok(false);
                }
                let mut attributes = Attributes::new();
                for a in tag.attributes() {
                    let Ok(a) = a else { return Ok(false) };
                    let resolve = |name: &str| entities.get(name);
                    let Ok(value) = a.normalized_value_with(XmlVersion::Explicit1_0, DEPTH, resolve) else {
                        return Ok(false);
                    };
                    attributes.insert(a.key.as_ref().to_string(), value.into_owned());
                }
                let name = tag.name();
                visit(Tag::Start(name.as_ref(), attributes))?;
                if empty {
                    visit(Tag::End(name.as_ref()))?;
                } else {
                    open += 1;
                    if open > NESTING {
                        return Ok(false);
                    }
                }
            }
            Event::End(tag) => {
                open -= 1;
                visit(Tag::End(tag.name().as_ref()))?;
            }
            Event::DocType(text) => entities = Entities::read(&text),
            Event::GeneralRef(name) => {
                if open == 0 || (!name.starts_with('#') && entities.get(&name).is_none()) {
                    return Ok(false);
                }
            }
            Event::Text(text) if open == 0 && !text.trim().is_empty() => return Ok(false),
            Event::Eof => return Ok(open == 0 && has_root),
            _ => {}
        }
    }
}
