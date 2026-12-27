//! Validation and normalisation of identifiers containing non-ASCII characters.

use crate::ident_tables::{ID_CONTINUE, ID_START};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, PartialEq, Eq)]
pub enum IdentError {
    InvalidEncoding,
    InvalidStart(u32),
    InvalidContinue(u32),
}

impl IdentError {
    pub fn message(&self) -> String {
        match self {
            IdentError::InvalidEncoding => "Malformed UTF-8 sequence in identifier".into(),
            IdentError::InvalidStart(c) => format!("Identifier cannot start with U+{c:04X}"),
            IdentError::InvalidContinue(c) => format!("Identifier cannot contain U+{c:04X}"),
        }
    }
}

fn contains(table: &[(u32, u32)], c: u32) -> bool {
    let above = table.partition_point(|r| r.0 <= c);
    above > 0 && c <= table[above - 1].1
}

// Normalisation can turn a non-ASCII character into an ASCII one, so ASCII has
// to be checked here as well as in the lexer.
fn is_start(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphabetic() || c == '_' || c == '$'
    } else {
        contains(ID_START, c as u32)
    }
}

fn is_continue(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || c == '_'
    } else {
        contains(ID_CONTINUE, c as u32)
    }
}

pub fn normalize(text: &[u8]) -> Result<String, IdentError> {
    let text = std::str::from_utf8(text).map_err(|_| IdentError::InvalidEncoding)?;
    let normalized: String = text.nfc().collect();
    for (i, c) in normalized.chars().enumerate() {
        if i == 0 && !is_start(c) {
            return Err(IdentError::InvalidStart(c as u32));
        }
        if i > 0 && !is_continue(c) {
            return Err(IdentError::InvalidContinue(c as u32));
        }
    }
    Ok(normalized)
}

/// NFC form of a name that reaches OpenSCAD other than through the lexer.
pub fn nfc(text: &str) -> String {
    text.nfc().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn composes_and_checks() {
        assert_eq!(normalize("u\u{308}x".as_bytes()).unwrap(), "\u{fc}x");
        assert_eq!(normalize("\u{212a}".as_bytes()).unwrap(), "K");
        assert_eq!(normalize("\u{2192}".as_bytes()), Err(IdentError::InvalidStart(0x2192)));
        assert_eq!(normalize(b"\xff"), Err(IdentError::InvalidEncoding));
        assert_eq!(IdentError::InvalidStart(0xdf).message(), "Identifier cannot start with U+00DF");
    }
}
