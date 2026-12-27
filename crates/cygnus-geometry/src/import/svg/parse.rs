//! Numbers, lengths and transformations in SVG attributes.

use crate::polygon::Matrix2;
use cygnus_core::math::{cos, sin, tan};

/// Zero for anything that is not a plain number.
pub fn number(text: &str) -> f64 {
    text.parse().unwrap_or(0.0)
}

/// Splits off a number at the start, after any spaces.
fn leading_number(text: &str) -> Option<(f64, &str)> {
    let text = text.trim_start();
    let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
    let mut end = usize::from(text.starts_with(['+', '-']));
    let whole = digits(&text[end..]);
    end += whole;
    let mut fraction = 0;
    if text[end..].starts_with('.') {
        fraction = digits(&text[end + 1..]);
        end += 1 + fraction;
    }
    if whole + fraction == 0 {
        return None;
    }
    if text[end..].starts_with(['e', 'E']) {
        let sign = usize::from(text[end + 1..].starts_with(['+', '-']));
        let exponent = digits(&text[end + 1 + sign..]);
        if exponent > 0 {
            end += 1 + sign + exponent;
        }
    }
    Some((text[..end].parse().ok()?, &text[end..]))
}

#[derive(Clone, Copy, PartialEq)]
pub enum Unit {
    Undefined,
    None,
    Font,
    Px,
    In,
    Cm,
    Mm,
    Pt,
    Pc,
    Percent,
}

#[derive(Clone, Copy)]
pub struct Length {
    pub number: f64,
    pub unit: Unit,
}

pub fn length(text: &str) -> Length {
    let undefined = Length { number: 0.0, unit: Unit::Undefined };
    let Some((number, unit)) = leading_number(text) else { return undefined };
    let unit = match unit.trim() {
        "" => Unit::None,
        "em" | "ex" => Unit::Font,
        "px" => Unit::Px,
        "in" => Unit::In,
        "cm" => Unit::Cm,
        "mm" => Unit::Mm,
        "pt" => Unit::Pt,
        "pc" => Unit::Pc,
        "%" => Unit::Percent,
        _ => return undefined,
    };
    Length { number, unit }
}

/// Position and size.
pub fn view_box(text: &str) -> Option<[f64; 4]> {
    let mut result = [0.0; 4];
    let mut rest = text;
    for (i, x) in result.iter_mut().enumerate() {
        if i > 0 {
            rest = rest.trim_start();
            rest = rest.strip_prefix(',').unwrap_or(rest);
        }
        (*x, rest) = leading_number(rest)?;
    }
    (rest.trim_start().is_empty() && result[2] >= 0.0 && result[3] >= 0.0).then_some(result)
}

/// How a drawing is placed on a page of another shape.
#[derive(Clone, Copy)]
pub struct Alignment {
    /// The part of the spare room that comes before the drawing, in x and y.
    /// Without it, the drawing is stretched to fill the page.
    pub place: Option<[f64; 2]>,
    /// Shows all of the drawing rather than filling the page.
    pub meet: bool,
}

pub fn alignment(text: &str) -> Alignment {
    let default = Alignment { place: Some([0.5; 2]), meet: true };
    let mut rest = text.trim_start();
    rest = rest.strip_prefix("defer").unwrap_or(rest).trim_start();
    let place = if let Some(r) = rest.strip_prefix("none") {
        rest = r;
        None
    } else {
        let mut place = [0.0; 2];
        for (axis, x) in ["x", "Y"].iter().zip(&mut place) {
            let named = [("Min", 0.0), ("Mid", 0.5), ("Max", 1.0)];
            let Some(r) = rest.strip_prefix(axis) else { return default };
            let Some((name, part)) = named.iter().find(|n| r.starts_with(n.0)) else { return default };
            (*x, rest) = (*part, &r[name.len()..]);
        }
        Some(place)
    };
    match rest.trim() {
        "" | "meet" => Alignment { place, meet: true },
        "slice" => Alignment { place, meet: false },
        _ => default,
    }
}

/// Splits at spaces and commas. Every character in `commands` stands alone.
pub fn tokens<'a>(text: &'a str, separators: &str, commands: &str) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (i, c) in text.char_indices() {
        let command = commands.contains(c);
        if command || separators.contains(c) {
            if start < i {
                out.push(&text[start..i]);
            }
            start = i + c.len_utf8();
            if command {
                out.push(&text[i..start]);
            }
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// The matrices of a `transform` attribute. The last one is applied first.
pub fn transform(text: &str) -> Vec<Matrix2> {
    const COMMANDS: &str = "mtsrxy";
    let mut short = text.to_string();
    for (name, command) in
        [("matrix", "m"), ("translate", "t"), ("scale", "s"), ("rotate", "r"), ("skewX", "x"), ("skewY", "y")]
    {
        short = short.replace(name, command);
    }
    let mut out = Vec::new();
    let mut operation: Option<(&str, Vec<f64>)> = None;
    for token in tokens(&short, " ,()", COMMANDS) {
        if token.len() == 1 && COMMANDS.contains(token) {
            if let Some((name, args)) = operation.replace((token, Vec::new())) {
                out.extend(matrices(name, &args));
            }
        } else if let Some((_, args)) = &mut operation {
            args.push(number(token));
        }
    }
    if let Some((name, args)) = operation {
        out.extend(matrices(name, &args));
    }
    out
}

/// Nothing if the number of arguments is wrong.
fn matrices(name: &str, args: &[f64]) -> Vec<Matrix2> {
    let shift = |x: f64, y: f64| [[1.0, 0.0, x], [0.0, 1.0, y]];
    let turn = |a: f64| [[cos(a), -sin(a), 0.0], [sin(a), cos(a), 0.0]];
    match (name, args) {
        ("m", [a, b, c, d, e, f]) => vec![[[*a, *c, *e], [*b, *d, *f]]],
        ("t", [x]) => vec![shift(*x, 0.0)],
        ("t", [x, y]) => vec![shift(*x, *y)],
        ("s", [x]) => vec![[[*x, 0.0, 0.0], [0.0, *x, 0.0]]],
        ("s", [x, y]) => vec![[[*x, 0.0, 0.0], [0.0, *y, 0.0]]],
        ("r", [a]) => vec![turn(*a)],
        ("r", [a, x, y]) => vec![shift(*x, *y), turn(*a), shift(-x, -y)],
        ("x", [a]) => vec![[[1.0, tan(*a), 0.0], [0.0, 1.0, 0.0]]],
        ("y", [a]) => vec![[[1.0, 0.0, 0.0], [tan(*a), 1.0, 0.0]]],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lengths() {
        let is = |text, number, unit| {
            let l = length(text);
            assert!(l.number == number && l.unit == unit, "{text}");
        };
        is("10em", 10.0, Unit::Font);
        is(" 1.5e1 mm ", 15.0, Unit::Mm);
        is("50%", 50.0, Unit::Percent);
        is("7", 7.0, Unit::None);
        is("7 miles", 0.0, Unit::Undefined);
        is("", 0.0, Unit::Undefined);
    }

    #[test]
    fn boxes_and_alignment() {
        assert_eq!(view_box("0 -1, 20,3e1"), Some([0.0, -1.0, 20.0, 30.0]));
        assert_eq!(view_box("0 0 20"), None);
        assert_eq!(view_box("0 0 -1 20"), None);
        let a = alignment("defer xMaxYMin slice");
        assert_eq!((a.place, a.meet), (Some([1.0, 0.0]), false));
        assert_eq!(alignment("none").place, None);
        assert_eq!(alignment("xMinYTop").place, Some([0.5; 2]));
    }
}
