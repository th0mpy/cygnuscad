//! The settings for exporting that `-O section/key=value` can give.

use crate::{say, Outcome};
use cygnus_core::version;
use cygnus_core::cat;
use cygnus_core::diag::{log_plain, Group};
use std::collections::HashMap;

enum Kind {
    Flag,
    Text,
    Whole(i32, i32),
    Number(f64, f64),
    /// The default is also one of the names.
    Choice(&'static [&'static str]),
}
use Kind::*;

/// Name, kind and default.
type Setting = (&'static str, Kind, &'static str);

const PDF: &[Setting] = &[
    ("paper-size", Choice(&["a6", "a5", "a4", "a3", "letter", "legal", "tabloid"]), "a4"),
    ("orientation", Choice(&["portrait", "landscape", "auto"]), "portrait"),
    ("show-filename", Flag, "false"),
    ("show-scale", Flag, "true"),
    ("show-scale-message", Flag, "true"),
    ("show-grid", Flag, "false"),
    ("grid-size", Number(1.0, 100.0), "10"),
    ("add-meta-data", Flag, "true"),
    ("meta-data-title", Text, ""),
    ("meta-data-author", Text, ""),
    ("meta-data-subject", Text, ""),
    ("meta-data-keywords", Text, ""),
    ("fill", Flag, "false"),
    ("fill-color", Text, "black"),
    ("stroke", Flag, "true"),
    ("stroke-color", Text, "black"),
    ("stroke-width", Number(0.0, 999.0), "0.35"),
];

const THREE_MF: &[Setting] = &[
    ("color-mode", Choice(&["model", "none", "selected-only"]), "model"),
    ("unit", Choice(&["micron", "millimeter", "centimeter", "meter", "inch", "foot"]), "millimeter"),
    ("color", Text, "#f9d72c"),
    ("material-type", Choice(&["color", "basematerial"]), "basematerial"),
    ("decimal-precision", Whole(1, 16), "6"),
    ("add-meta-data", Flag, "true"),
    ("meta-data-title", Text, ""),
    ("meta-data-designer", Text, ""),
    ("meta-data-description", Text, ""),
    ("meta-data-copyright", Text, ""),
    ("meta-data-license-terms", Text, ""),
    ("meta-data-rating", Text, ""),
];

const SVG: &[Setting] = &[
    ("fill", Flag, "false"),
    ("fill-color", Text, "white"),
    ("stroke", Flag, "true"),
    ("stroke-color", Text, "black"),
    ("stroke-width", Number(0.0, 999.0), "0.35"),
];

const SECTIONS: [(&str, &[Setting]); 3] = [("export-pdf", PDF), ("export-3mf", THREE_MF), ("export-svg", SVG)];

fn is_valid(kind: &Kind, value: &str) -> bool {
    let trimmed = value.trim();
    match kind {
        Flag => matches!(trimmed, "true" | "false" | "0" | "1"),
        Text => true,
        Whole(low, high) => trimmed.parse().is_ok_and(|v| (*low..=*high).contains(&v)),
        Number(low, high) => trimmed.parse().is_ok_and(|v: f64| (*low..=*high).contains(&v)),
        Choice(names) => names.contains(&value),
    }
}

/// The type and the possible values, with the default marked.
fn describe((_, kind, default): &Setting) -> (&'static str, String) {
    let number = || default.parse().unwrap_or(0.0);
    match kind {
        Flag => ("bool", if *default == "true" { "<true>/false" } else { "true/<false>" }.into()),
        Text => ("string", format!("\"{default}\"")),
        Whole(low, high) => ("int", format!("{low} : <{default}> : {high}")),
        Number(low, high) => ("double", format!("{low:.6} : <{:.6}> : {high:.6}", number())),
        Choice(names) => {
            let mark = |n: &&str| if n == default { format!("<{n}>") } else { n.to_string() };
            ("enum", format!("[{}]", names.iter().map(mark).collect::<Vec<_>>().join(",")))
        }
    }
}

/// Ignores what is not valid, with a warning.
pub fn parse<'a>(options: impl Iterator<Item = &'a str>) -> Outcome<HashMap<String, String>> {
    const HINT: &str = ". Use --help-export to list all available settings.";
    let mut result = HashMap::new();
    for option in options {
        let (key, value) = option.split_once('=').unwrap_or((option, ""));
        let (section, name) = key.split_once('/').unwrap_or((key, ""));
        let ignore = |why: Vec<u8>| log_plain(Group::Warning, cat!("Ignoring export option '", option, "'", why));
        if section.is_empty() || name.is_empty() {
            ignore(cat!(", expected the format <section>/<key>=value."))?;
            continue;
        }
        let Some((_, settings)) = SECTIONS.iter().find(|s| s.0 == section) else {
            ignore(cat!(": unknown section '", section, "'", HINT))?;
            continue;
        };
        let Some(setting) = settings.iter().find(|s| s.0 == name) else {
            ignore(cat!(": unknown setting '", name, "' in section '", section, "'", HINT))?;
            continue;
        };
        if !is_valid(&setting.1, value) {
            let (kind, values) = describe(setting);
            ignore(cat!(": invalid value '", value, "', expected ", kind, " ", values, "."))?;
            continue;
        }
        result.insert(key.to_string(), value.to_string());
    }
    Ok(result)
}

pub fn help() -> Outcome<()> {
    say(cat!("OpenSCAD version ", version(), "\n"))?;
    say(cat!("List of settings that can be given using the -O option using the"))?;
    say(cat!("format '<section>/<key>=value', e.g.:"))?;
    say(cat!("openscad -O export-pdf/paper-size=a6 -O export-pdf/show-grid=false\n"))?;
    for (section, settings) in SECTIONS {
        say(cat!("Section '", section, "':"))?;
        for setting in settings {
            let (kind, values) = describe(setting);
            say(cat!("  - ", setting.0, " (", kind, "): ", values))?;
        }
    }
    Ok(())
}
