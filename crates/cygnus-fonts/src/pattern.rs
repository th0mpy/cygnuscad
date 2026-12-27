//! Font names such as `Liberation Sans,Arial:style=Bold:weight=200`.

use std::ops::RangeInclusive;

#[derive(Debug, Default)]
pub struct Pattern {
    pub families: Vec<String>,
    pub styles: Vec<String>,
    pub weights: Vec<f64>,
    pub slants: Vec<f64>,
    pub widths: Vec<f64>,
    pub charsets: Vec<Vec<RangeInclusive<u32>>>,
    /// Separated by semicolons.
    pub features: Option<String>,
}

/// Named values: the property, the name and the number.
const CONSTANTS: &[(&str, &[(&str, f64)])] = &[
    ("weight", &[
        ("thin", 0.0),
        ("extralight", 40.0),
        ("ultralight", 40.0),
        ("demilight", 55.0),
        ("semilight", 55.0),
        ("light", 50.0),
        ("book", 75.0),
        ("regular", 80.0),
        ("medium", 100.0),
        ("demibold", 180.0),
        ("semibold", 180.0),
        ("bold", 200.0),
        ("extrabold", 205.0),
        ("ultrabold", 205.0),
        ("black", 210.0),
        ("heavy", 210.0),
        ("extrablack", 215.0),
        ("ultrablack", 215.0),
    ]),
    ("slant", &[("roman", 0.0), ("italic", 100.0), ("oblique", 110.0)]),
    ("width", &[
        ("ultracondensed", 50.0),
        ("extracondensed", 63.0),
        ("condensed", 75.0),
        ("semicondensed", 87.0),
        ("normal", 100.0),
        ("semiexpanded", 113.0),
        ("expanded", 125.0),
        ("extraexpanded", 150.0),
        ("ultraexpanded", 200.0),
    ]),
];

fn constant(name: &str) -> Option<(&'static str, f64)> {
    CONSTANTS.iter().find_map(|(property, names)| {
        names.iter().find(|n| n.0.eq_ignore_ascii_case(name)).map(|n| (*property, n.1))
    })
}

/// Reads up to one of the delimiters, which is also returned. A backslash
/// takes the next character as it is.
fn part(text: &mut &str, delimiters: &str) -> (String, Option<char>) {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if delimiters.contains(c) {
            *text = chars.as_str();
            return (out, Some(c));
        }
        out.extend(if c == '\\' { chars.next() } else { Some(c) });
    }
    *text = "";
    (out, None)
}

fn charset(text: &str) -> Option<Vec<RangeInclusive<u32>>> {
    let code = |t: &str| u32::from_str_radix(t.trim_start_matches("0x"), 16).ok();
    let range = |t: &str| match t.split_once('-') {
        Some((a, b)) => Some(code(a)?..=code(b)?),
        None => code(t).map(|c| c..=c),
    };
    text.split_whitespace().map(range).collect()
}

impl Pattern {
    /// `None` if a value makes no sense.
    pub fn parse(name: &str) -> Option<Self> {
        let mut p = Pattern::default();
        let mut rest = name;
        let mut end = Some(',');
        while end == Some(',') {
            let family;
            (family, end) = part(&mut rest, "-,:");
            p.families.extend(Some(family).filter(|f| !f.is_empty()));
        }
        // The size makes no difference to outlines.
        if end == Some('-') {
            end = Some(',');
            while end == Some(',') {
                end = part(&mut rest, "-,:").1;
            }
        }
        while end == Some(':') {
            let property;
            (property, end) = part(&mut rest, "=_:");
            if matches!(end, Some('=' | '_')) {
                end = Some(',');
                while end == Some(',') {
                    let value;
                    (value, end) = part(&mut rest, ":,");
                    p.add(&property, value)?;
                }
            } else if let Some((property, value)) = constant(&property) {
                p.numbers(property).extend(Some(value));
            }
        }
        Some(p)
    }

    fn numbers(&mut self, property: &str) -> &mut Vec<f64> {
        match property {
            "weight" => &mut self.weights,
            "slant" => &mut self.slants,
            _ => &mut self.widths,
        }
    }

    fn add(&mut self, property: &str, value: String) -> Option<()> {
        match property {
            "family" => self.families.push(value),
            "style" => self.styles.push(value),
            "weight" | "slant" | "width" => {
                let number = constant(&value).map(|c| c.1).or_else(|| value.trim().parse().ok())?;
                self.numbers(property).push(number);
            }
            "charset" => self.charsets.push(charset(&value)?),
            "fontfeatures" => {
                self.features.get_or_insert(value);
            }
            _ => {}
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        let p = Pattern::parse("DejaVu Sans,Foo\\-Bar-12:style=Bold Italic:slant=italic:charset=76,78").unwrap();
        assert_eq!(p.families, ["DejaVu Sans", "Foo-Bar"]);
        assert_eq!(p.styles, ["Bold Italic"]);
        assert_eq!(p.slants, [100.0]);
        assert_eq!(p.charsets, [[0x76..=0x76], [0x78..=0x78]]);
        assert_eq!(Pattern::parse("x:bold").unwrap().weights, [200.0]);
        assert_eq!(Pattern::parse("x:fontfeatures=-liga;smcp").unwrap().features.unwrap(), "-liga;smcp");
        assert!(Pattern::parse(":charset=xxx").is_none());
    }
}
