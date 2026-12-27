//! Parameters of `text()` and the text metrics functions.

use crate::builtins::Env;
use crate::cat;
use crate::context::Stop;
use crate::curve::Discretizer;
use crate::diag::{self, Group, HardWarning};
use crate::location::Location;
use crate::params::{Args, Params};
use crate::value::{Object, Value};
use cygnus_fonts::{Direction, Face, Glyph, NotFound, Text};
use std::rc::Rc;
use unicode_script::{Script, UnicodeScript};

#[derive(Clone, Debug)]
pub struct TextParams {
    pub text: Vec<u8>,
    pub size: f64,
    pub spacing: f64,
    pub font: Vec<u8>,
    pub direction: Vec<u8>,
    pub language: Vec<u8>,
    /// ISO 15924 code, or whatever was given if the text has no script.
    pub script: Vec<u8>,
    pub halign: Vec<u8>,
    pub valign: Vec<u8>,
    pub curve: Discretizer,
    /// For messages.
    loc: Location,
    doc_path: String,
}

pub const REQUIRED: &[&str] = &["text", "size", "font"];
pub const OPTIONAL: &[&str] = &["direction", "language", "script", "halign", "valign", "spacing", "em"];

/// Reads an ISO 15924 code from the first four letters, as HarfBuzz does.
fn script_code(name: &[u8]) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    let mut code: Vec<u8> = name.iter().copied().take(4).collect();
    code.resize(4, b' ');
    code.make_ascii_lowercase();
    code[0].make_ascii_uppercase();
    Some(match code.as_slice() {
        b"Qaai" => "Zinh",
        b"Qaac" => "Copt",
        b"Aran" => "Arab",
        b"Cyrs" => "Cyrl",
        b"Geok" => "Geor",
        b"Hans" | b"Hant" => "Hani",
        b"Jamo" => "Hang",
        b"Latf" | b"Latg" => "Latn",
        b"Syre" | b"Syrj" | b"Syrn" => "Syrc",
        c if c.iter().all(u8::is_ascii_alphabetic) => return String::from_utf8(code).ok(),
        _ => "Zzzz",
    }.into())
}

/// The one script used by the text, if it is only one.
fn detect_script(text: &str) -> Option<&'static str> {
    let mut found = None;
    for c in text.chars() {
        let s = c.script();
        if matches!(s, Script::Common | Script::Inherited | Script::Unknown) || found == Some(s) {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(s);
    }
    found.map(|s| s.short_name())
}

fn is_right_to_left(script: &str) -> bool {
    const SCRIPTS: &[&str] = &[
        "Adlm", "Arab", "Armi", "Avst", "Chrs", "Cprt", "Elym", "Gara", "Hatr", "Hebr", "Khar", "Lydi", "Mand",
        "Mani", "Mend", "Merc", "Mero", "Narb", "Nbat", "Nkoo", "Orkh", "Ougr", "Palm", "Phli", "Phlp", "Phnx",
        "Prti", "Rohg", "Samr", "Sarb", "Sogd", "Sogo", "Syrc", "Thaa", "Yezi",
    ];
    SCRIPTS.contains(&script)
}

impl TextParams {
    pub fn new(p: &Params) -> Result<Self, Stop> {
        const TYPES: &[(&str, &str)] = &[
            ("size", "number"),
            ("em", "number"),
            ("text", "string"),
            ("spacing", "number"),
            ("font", "string"),
            ("direction", "string"),
            ("language", "string"),
            ("script", "string"),
            ("halign", "string"),
            ("valign", "string"),
        ];
        for (name, expected) in TYPES {
            p.check_type(name, expected)?;
        }
        let em = p.get("em");
        let size = if em.is_undef() {
            p.number("size", 10.0)
        } else {
            if !p.get("size").is_undef() {
                p.warn(cat!(p.caller, ": \"size\" ignored when \"em\" is set"))?;
            }
            em.to_f64() * 72.0 / 100.0
        };
        let mut t = TextParams {
            text: p.string("text", ""),
            size,
            spacing: p.number("spacing", 1.0),
            font: p.string("font", ""),
            direction: p.string("direction", ""),
            language: p.string("language", "en"),
            script: p.string("script", ""),
            halign: p.string("halign", "default"),
            valign: p.string("valign", "default"),
            curve: Discretizer::silent(p),
            loc: p.loc.clone(),
            doc_path: p.session.doc_root.to_string(),
        };
        let text = String::from_utf8_lossy(&t.text).into_owned();
        let script = script_code(&t.script).or_else(|| detect_script(&text).map(String::from));
        let script = script.filter(|s| !matches!(s.as_str(), "Zyyy" | "Zinh" | "Zzzz"));
        if let Some(s) = &script {
            t.script = s.clone().into_bytes();
        }
        t.direction = match t.direction.first().map(u8::to_ascii_lowercase) {
            Some(b'l') => "ltr",
            Some(b'r') => "rtl",
            Some(b't') => "ttb",
            Some(b'b') => "btt",
            _ if script.as_deref().is_some_and(is_right_to_left) => "rtl",
            _ => "ltr",
        }.into();
        Ok(t)
    }
}

/// The glyphs of a text. All lengths are for a text size of one.
#[derive(Default)]
pub struct Layout {
    pub glyphs: Vec<Glyph>,
    /// Moves the text as `halign` and `valign` say.
    pub offset: [f64; 2],
    pub advance: [f64; 2],
    /// The lowest and highest corner before that move.
    pub bounds: [[f64; 2]; 2],
    pub ascent: f64,
    pub descent: f64,
}

impl TextParams {
    fn warn(&self, msg: Vec<u8>) -> Result<(), HardWarning> {
        diag::log(Group::Warning, &self.loc, &self.doc_path, msg)
    }

    /// `None` after telling why.
    fn face(&self) -> Result<Option<Rc<Face>>, HardWarning> {
        let name = String::from_utf8_lossy(&self.font);
        let problem = match cygnus_fonts::find(&name) {
            Ok(face) => return Ok(Some(face)),
            Err(problem) => problem,
        };
        if problem == NotFound::BadName {
            diag::log_plain(Group::FontWarning, cat!("Could not parse font '", name.trim(), "'"))?;
        }
        self.warn(cat!("Can't get font ", self.font))?;
        Ok(None)
    }

    /// `None` if there is no font, after a warning.
    pub fn layout(&self) -> Result<Option<Layout>, HardWarning> {
        let Some(face) = self.face()? else { return Ok(None) };
        // Text ends at the first zero, if it has one.
        let end = self.text.iter().position(|b| *b == 0).unwrap_or(self.text.len());
        let mut text = String::from_utf8_lossy(&self.text[..end]);
        if face.is_symbol() && std::str::from_utf8(&self.text[..end]).is_err() {
            self.warn(cat!("Ignoring text with invalid UTF-8 encoding: \"", self.text, "\""))?;
            text = "".into();
        }
        let direction = match self.direction.as_slice() {
            b"rtl" => Direction::RightToLeft,
            b"ttb" => Direction::TopToBottom,
            b"btt" => Direction::BottomToTop,
            _ => Direction::LeftToRight,
        };
        let (script, language) = (String::from_utf8_lossy(&self.script), String::from_utf8_lossy(&self.language));
        let glyphs = face.shape(&Text { text: &text, direction, script: &script, language: &language });

        let mut l = Layout { ascent: f64::MIN, descent: f64::MAX, ..Default::default() };
        let mut visible: Option<[[f64; 2]; 2]> = None;
        for g in &glyphs {
            if let Some([low, high]) = g.bounds {
                l.ascent = l.ascent.max(high[1]);
                l.descent = l.descent.min(low[1]);
                let [all_low, all_high] = visible.get_or_insert([[f64::MAX; 2], [f64::MIN; 2]]);
                for i in 0..2 {
                    let at = l.advance[i] + g.offset[i];
                    all_low[i] = all_low[i].min(at + low[i]);
                    all_high[i] = all_high[i].max(at + high[i]);
                }
            }
            for i in 0..2 {
                l.advance[i] += g.advance[i] * self.spacing;
            }
        }
        match visible {
            Some(bounds) => {
                l.bounds = bounds;
                let vertical = matches!(direction, Direction::TopToBottom | Direction::BottomToTop);
                l.offset = if vertical { self.align_vertical(&l)? } else { self.align_horizontal(&l)? };
            }
            None => (l.ascent, l.descent) = (0.0, 0.0),
        }
        l.glyphs = glyphs;
        Ok(Some(l))
    }

    fn unknown_halign(&self) -> Result<f64, HardWarning> {
        self.warn(cat!(
            "Unknown value for the halign parameter (use \"left\", \"right\" or \"center\"): '", self.halign, "'"
        ))?;
        Ok(0.0)
    }

    fn unknown_valign(&self) -> Result<f64, HardWarning> {
        self.warn(cat!(
            "Unknown value for the valign parameter (use \"baseline\", \"bottom\", \"top\" or \"center\"): '",
            self.valign, "'"
        ))?;
        Ok(0.0)
    }

    fn align_horizontal(&self, l: &Layout) -> Result<[f64; 2], HardWarning> {
        let x = match self.halign.as_slice() {
            b"right" => -l.advance[0],
            b"center" => -l.advance[0] / 2.0,
            b"left" | b"default" => 0.0,
            _ => self.unknown_halign()?,
        };
        let y = match self.valign.as_slice() {
            b"top" => -l.ascent,
            b"center" => -(l.ascent - l.descent) / 2.0 - l.descent,
            b"bottom" => -l.descent,
            b"baseline" | b"default" => 0.0,
            _ => self.unknown_valign()?,
        };
        Ok([x, y])
    }

    fn align_vertical(&self, l: &Layout) -> Result<[f64; 2], HardWarning> {
        let x = match self.halign.as_slice() {
            b"right" => -l.bounds[1][0],
            b"left" => -l.bounds[0][0],
            b"center" | b"default" => 0.0,
            _ => self.unknown_halign()?,
        };
        let y = match self.valign.as_slice() {
            b"baseline" => {
                self.warn(cat!("Don't use valign=\"baseline\" with vertical layouts"))?;
                0.0
            }
            b"center" => -l.advance[1] / 2.0,
            b"bottom" => -l.advance[1],
            // The glyphs are below the origin already.
            b"top" | b"default" => 0.0,
            _ => self.unknown_valign()?,
        };
        Ok([x, y])
    }

    /// In how many steps each curve of a glyph is drawn. They are short, so
    /// they get only a part of what a circle would have.
    pub fn curve_steps(&self) -> i32 {
        (self.curve.circle(self.size) / 8 + 1).max(2)
    }
}

fn object(entries: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let mut o = Object::default();
    entries.into_iter().for_each(|(k, v)| o.set(k.as_bytes(), v));
    Value::Object(Rc::new(o))
}

pub fn textmetrics(env: &Env, args: Args) -> Result<Value, Stop> {
    let mut p = env.session.parameters(args, env.loc, REQUIRED, OPTIONAL)?;
    p.caller = env.name;
    let t = TextParams::new(&p)?;
    let Some(l) = t.layout()? else { return Ok(Value::UNDEF) };
    let [low, high] = l.bounds;
    let pair = |p: [f64; 2]| Value::numbers(&p.map(|x| x * t.size));
    Ok(object([
        ("position", pair([l.offset[0] + low[0], l.offset[1] + low[1]])),
        ("size", pair([high[0] - low[0], high[1] - low[1]])),
        ("ascent", Value::Number(l.ascent * t.size)),
        ("descent", Value::Number(l.descent * t.size)),
        ("offset", pair(l.offset)),
        ("advance", pair(l.advance)),
    ]))
}

pub fn fontmetrics(env: &Env, args: Args) -> Result<Value, Stop> {
    let mut p = env.session.parameters(args, env.loc, &["size", "font", "em"], &[])?;
    p.caller = env.name;
    let t = TextParams::new(&p)?;
    let Some(face) = t.face()? else { return Ok(Value::UNDEF) };
    let m = face.metrics();
    let line = |ascent: f64, descent: f64| {
        object([("ascent", Value::Number(ascent * t.size)), ("descent", Value::Number(descent * t.size))])
    };
    Ok(object([
        ("nominal", line(m.ascent, m.descent)),
        ("max", line(m.max_ascent, m.max_descent)),
        ("interline", Value::Number(m.interline * t.size)),
        ("font", object([("family", Value::str(&m.family)), ("style", Value::str(&m.style))])),
    ]))
}
