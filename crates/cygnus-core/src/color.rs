//! Colour names and hex notation.

use crate::color_tables::{WEB, XKCD};

/// Red, green, blue and alpha. Negative components mean "not set".
pub type Color = [f32; 4];

pub const UNSET: Color = [-1.0; 4];

/// The colours of a list, `web` or else XKCD, with their names.
pub fn list(web: bool) -> impl Iterator<Item = (&'static str, [u8; 4])> {
    (if web { WEB } else { XKCD }).iter().copied()
}

fn named(name: &str) -> Option<Color> {
    let find = |table: &[(&str, [u8; 4])], n: &str| {
        let i = table.binary_search_by(|e| e.0.cmp(n)).ok()?;
        Some(table[i].1.map(|c| c as f32 / 255.0))
    };
    name.strip_prefix("xkcd:").and_then(|n| find(XKCD, n)).or_else(|| find(WEB, name))
}

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa`.
fn hex(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#')?.as_bytes();
    let values: Option<Vec<u32>> = digits.iter().map(|d| (*d as char).to_digit(16)).collect();
    let values = values?;
    let mut c = [0.0, 0.0, 0.0, 1.0];
    match values.len() {
        3 | 4 => values.iter().zip(&mut c).for_each(|(v, c)| *c = *v as f32 / 15.0),
        6 | 8 => values.chunks(2).zip(&mut c).for_each(|(v, c)| *c = (v[0] * 16 + v[1]) as f32 / 255.0),
        _ => return None,
    }
    Some(c)
}

pub fn parse(text: &[u8]) -> Option<Color> {
    let text = std::str::from_utf8(text).ok()?.to_ascii_lowercase();
    named(&text).or_else(|| hex(&text))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notations() {
        assert_eq!(parse(b"Red"), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(parse(b"#f00"), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(parse(b"#FF000000"), Some([1.0, 0.0, 0.0, 0.0]));
        assert!(parse(b"xkcd:cloudy blue").is_some());
        assert_eq!(parse(b"#ff00"), Some([1.0, 1.0, 0.0, 0.0]));
        assert_eq!(parse(b"#ff000"), None);
        assert_eq!(parse(b"nonsense"), None);
    }
}
