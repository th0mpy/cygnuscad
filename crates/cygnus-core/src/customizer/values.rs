//! The parameters a design offers, and saved sets of values for them.

use crate::ast::{Assignment, Expr, ExprKind, ExprRef, Literal, SourceFile};
use crate::diag::{self, Group, HardWarning};
use crate::json::{self, Json};
use crate::location::Location;
use crate::numfmt::stream;
use crate::{cat, fileutils, ident, Bytes, Name};
use std::rc::Rc;

/// A value of a drop-down list.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    Number(f64),
    Text(Bytes),
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Limits {
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
}

impl Limits {
    fn clamp(&self, v: f64) -> f64 {
        let v = self.min.filter(|m| v < *m).unwrap_or(v);
        self.max.filter(|m| v > *m).unwrap_or(v)
    }
}

#[derive(Clone, Debug)]
pub enum Input {
    Bool { value: bool, default: bool },
    Text { value: Bytes, default: Bytes, max_length: Option<usize> },
    Number { value: f64, default: f64, limits: Limits },
    Vector { value: Vec<f64>, default: Vec<f64>, limits: Limits },
    /// Labels and values, and the positions of the current and default one.
    Choice { value: usize, default: usize, items: Vec<(Bytes, Item)> },
}

#[derive(Clone, Debug)]
pub struct Parameter {
    pub name: Name,
    pub description: Bytes,
    pub group: Bytes,
    pub input: Input,
}

fn literal(e: &Expr) -> Option<&Literal> {
    if let ExprKind::Literal(l) = &e.kind { Some(l) } else { None }
}

fn number(e: &Expr) -> Option<f64> {
    if let Some(Literal::Number(n)) = literal(e) { Some(*n) } else { None }
}

fn string(e: &Expr) -> Option<&Bytes> {
    if let Some(Literal::String(s)) = literal(e) { Some(s) } else { None }
}

fn item(e: &Expr) -> Option<Item> {
    number(e).map(Item::Number).or_else(|| string(e).cloned().map(Item::Text))
}

impl Item {
    fn label(&self) -> Bytes {
        match self {
            Item::Number(n) => stream(*n).as_bytes().into(),
            Item::Text(s) => s.clone(),
        }
    }
}

/// Reads the drop-down list described by `[a, b]` or `[value:label, …]`.
fn choices(annotation: &Expr, default: &Item) -> Option<Input> {
    let ExprKind::Vector(elements) = &annotation.kind else { return None };
    let mut items = Vec::new();
    for e in elements {
        items.push(match &e.kind {
            ExprKind::Vector(pair) => {
                let [value, label] = pair.as_slice() else { return None };
                (item(label)?.label(), item(value)?)
            }
            _ => {
                let v = item(e)?;
                // One number alone is a maximum.
                if elements.len() == 1 && matches!(v, Item::Number(_)) {
                    return None;
                }
                (v.label(), v)
            }
        });
    }
    if items.is_empty() {
        return None;
    }
    let default = items.iter().position(|i| i.1 == *default).unwrap_or_else(|| {
        items.insert(0, (default.label(), default.clone()));
        0
    });
    Some(Input::Choice { value: default, default, items })
}

fn limits(annotation: &Expr, a: &Assignment, doc_path: &str, values: &[f64]) -> Result<Limits, HardWarning> {
    let mut out = Limits::default();
    match &annotation.kind {
        ExprKind::Literal(_) => out.step = number(annotation),
        ExprKind::Vector(v) if v.len() == 1 => out.max = number(&v[0]),
        ExprKind::Range { begin, step, end } => {
            if let (Some(min), Some(max)) = (number(begin), number(end)) {
                out = Limits { min: Some(min), max: Some(max), step: step.as_ref().and_then(|s| number(s)) };
            }
        }
        _ => {}
    }
    let declared = out;
    let warn = |v: f64, side: &str, limit: f64| {
        let (v, limit) = (stream(v), stream(limit));
        diag::log(Group::Warning, &a.loc, doc_path, cat!(
            "Parameter \"", a.name, "\": value ", v, " is ", side, " the declared ",
            if side == "below" { "minimum " } else { "maximum " }, limit, ", adjusting ",
            if side == "below" { "minimum" } else { "maximum" }, " value"
        ))
    };
    for v in values {
        if let Some(min) = declared.min.filter(|m| v < m) {
            warn(*v, "below", min)?;
            out.min = out.min.map(|m| m.min(*v));
        }
        if let Some(max) = declared.max.filter(|m| v > m) {
            warn(*v, "above", max)?;
            out.max = out.max.map(|m| m.max(*v));
        }
    }
    Ok(out)
}

impl Parameter {
    fn new(a: &Assignment, doc_path: &str) -> Result<Option<Parameter>, HardWarning> {
        let Some(annotation) = &a.annotations.parameter else { return Ok(None) };
        let description = a.annotations.description.as_ref().and_then(|d| string(d));
        let group = match a.annotations.group.as_ref().and_then(|g| string(g)) {
            Some(g) => g.trim_ascii().into(),
            None => Bytes::from(&b"Parameters"[..]),
        };
        let Some(value) = a.expr.as_ref().filter(|_| *group != *b"Hidden") else { return Ok(None) };
        let input = match &value.kind {
            ExprKind::Literal(Literal::Bool(b)) => Input::Bool { value: *b, default: *b },
            ExprKind::Literal(_) => {
                let Some(v) = item(value) else { return Ok(None) };
                match (choices(annotation, &v), v) {
                    (Some(c), _) => c,
                    (None, Item::Number(n)) => {
                        Input::Number { value: n, default: n, limits: limits(annotation, a, doc_path, &[n])? }
                    }
                    (None, Item::Text(s)) => {
                        let max_length = number(annotation).map(|n| (n as usize).max(s.len()));
                        Input::Text { value: s.clone(), default: s, max_length }
                    }
                }
            }
            ExprKind::Vector(items) if (1..=4).contains(&items.len()) => {
                let numbers: Option<Vec<f64>> = items.iter().map(|i| number(i)).collect();
                let Some(v) = numbers else { return Ok(None) };
                let limits = limits(annotation, a, doc_path, &v)?;
                Input::Vector { value: v.clone(), default: v, limits }
            }
            _ => return Ok(None),
        };
        let description = description.cloned().unwrap_or_else(|| Bytes::from(&b""[..]));
        Ok(Some(Parameter { name: a.name.clone(), description, group, input }))
    }

    pub fn reset(&mut self) {
        match &mut self.input {
            Input::Bool { value, default } => *value = *default,
            Input::Text { value, default, .. } => *value = default.clone(),
            Input::Number { value, default, .. } => *value = *default,
            Input::Vector { value, default, .. } => value.clone_from(default),
            Input::Choice { value, default, .. } => *value = *default,
        }
    }

    /// Takes a saved value. One that does not fit is ignored.
    pub fn import(&mut self, text: &[u8]) {
        let as_number = |t: &[u8]| std::str::from_utf8(t).ok()?.trim().parse::<f64>().ok().filter(|n| n.is_finite());
        match &mut self.input {
            Input::Bool { value, .. } => match text.trim_ascii() {
                b"true" | b"1" => *value = true,
                b"false" | b"0" => *value = false,
                _ => {}
            },
            Input::Text { value, max_length, .. } => {
                *value = text[..text.len().min(max_length.unwrap_or(usize::MAX))].into();
            }
            Input::Number { value, limits, .. } => *value = as_number(text).map_or(*value, |n| limits.clamp(n)),
            Input::Vector { value, limits, .. } => {
                let text: Vec<u8> = text.iter().copied().filter(|c| *c != b' ').collect();
                let inner = text.strip_prefix(b"[").and_then(|t| t.strip_suffix(b"]"));
                let numbers: Option<Vec<f64>> = inner.and_then(|t| t.split(|c| *c == b',').map(as_number).collect());
                if let Some(n) = numbers.filter(|n| n.len() == value.len()) {
                    *value = n.into_iter().map(|v| limits.clamp(v)).collect();
                }
            }
            Input::Choice { value, items, .. } => {
                let n = as_number(text);
                let found = items.iter().position(|(_, i)| match i {
                    Item::Number(i) => Some(*i) == n,
                    Item::Text(s) => **s == *text,
                });
                *value = found.unwrap_or(*value);
            }
        }
    }

    /// The current value as an expression.
    fn expr(&self) -> ExprRef {
        let lit = |l| Expr::new(ExprKind::Literal(l), Location::none());
        match &self.input {
            Input::Bool { value, .. } => lit(Literal::Bool(*value)),
            Input::Text { value, .. } => lit(Literal::String(value.clone())),
            Input::Number { value, .. } => lit(Literal::Number(*value)),
            Input::Vector { value, .. } => {
                let items = value.iter().map(|n| lit(Literal::Number(*n))).collect();
                Expr::new(ExprKind::Vector(items), Location::none())
            }
            Input::Choice { value, items, .. } => match &items[*value].1 {
                Item::Number(n) => lit(Literal::Number(*n)),
                Item::Text(s) => lit(Literal::String(s.clone())),
            },
        }
    }

    fn to_json(&self) -> Json {
        let text = |s: &str| Json::string(s.as_bytes());
        let value = |i: &Item| match i {
            Item::Number(n) => Json::number(*n),
            Item::Text(s) => Json::String(s.clone()),
        };
        let mut out = vec![("name", text(&self.name))];
        if !self.description.is_empty() {
            out.push(("caption", Json::String(self.description.clone())));
        }
        if !self.group.is_empty() {
            out.push(("group", Json::String(self.group.clone())));
        }
        let range = |out: &mut Vec<_>, l: &Limits| {
            if let Some(max) = l.max {
                out.push(("max", Json::number(max)));
                out.push(("min", Json::number(l.min.unwrap_or(0.0))));
            }
        };
        let step = |l: &Limits| ("step", Json::number(l.step.unwrap_or(1.0)));
        let kind = match &self.input {
            Input::Bool { default, .. } => {
                out.push(("initial", Json::Bool(*default)));
                "boolean"
            }
            Input::Text { default, max_length, .. } => {
                out.push(("initial", Json::String(default.clone())));
                if let Some(n) = max_length {
                    out.push(("maxLength", Json::Number(*n as f64, n.to_string())));
                }
                "string"
            }
            Input::Number { default, limits, .. } => {
                out.push(("initial", Json::number(*default)));
                range(&mut out, limits);
                out.push(step(limits));
                "number"
            }
            Input::Vector { default, limits, .. } => {
                out.push(("initial", Json::Array(default.iter().map(|n| Json::number(*n)).collect())));
                range(&mut out, limits);
                if limits.max.is_some() {
                    out.push(step(limits));
                }
                "number"
            }
            Input::Choice { default, items, .. } => {
                out.push(("initial", value(&items[*default].1)));
                let options = items.iter().map(|(label, v)| {
                    object(vec![("name", Json::String(label.clone())), ("value", value(v))])
                });
                out.push(("options", Json::Array(options.collect())));
                if matches!(items[*default].1, Item::Number(_)) { "number" } else { "string" }
            }
        };
        out.push(("type", text(kind)));
        object(out)
    }
}

/// An object with its keys sorted, as the original writes them.
fn object(mut items: Vec<(&str, Json)>) -> Json {
    items.sort_by_key(|i| i.0);
    Json::Object(items.into_iter().map(|(k, v)| (k.as_bytes().into(), v)).collect())
}

/// All parameters of a design, in source order.
pub fn parameters(file: &SourceFile) -> Result<Vec<Parameter>, HardWarning> {
    let doc_path = fileutils::parent(&file.full_path());
    let mut out = Vec::new();
    for a in &file.scope.assignments {
        out.extend(Parameter::new(a, &doc_path)?);
    }
    Ok(out)
}

/// Puts the current values into the design.
pub fn apply(parameters: &[Parameter], file: &mut SourceFile) {
    for a in &mut file.scope.assignments {
        if let Some(p) = parameters.iter().rev().find(|p| p.name == a.name) {
            a.expr = Some(p.expr());
        }
    }
}

/// The `param` export. `path` is only used for the title.
pub fn export(parameters: &[Parameter], path: &str) -> Vec<u8> {
    let name = fileutils::file_name(path);
    let stem = std::path::Path::new(&name).file_stem().map(|s| s.to_string_lossy().into_owned());
    let mut root = vec![("title", Json::string(stem.as_deref().unwrap_or("Unnamed").as_bytes()))];
    if !parameters.is_empty() {
        root.push(("parameters", Json::Array(parameters.iter().map(Parameter::to_json).collect())));
    }
    let mut out = Vec::new();
    object(root).write(&mut out, 0);
    out
}

/// Saved values by parameter name.
#[derive(Clone, Debug, Default)]
pub struct ParameterSet {
    pub name: Bytes,
    pub values: Vec<(Name, Bytes)>,
}

fn plain_text(j: &Json) -> Bytes {
    match j {
        Json::Null => Rc::from(&b"null"[..]),
        Json::Bool(b) => b.to_string().as_bytes().into(),
        Json::Number(_, t) => t.as_bytes().into(),
        Json::String(s) => s.clone(),
        Json::Array(_) | Json::Object(_) => Rc::from(&b""[..]),
    }
}

/// Reads a file of parameter sets. The reason for a failure has been logged.
pub fn read_sets(path: &str) -> Option<Vec<ParameterSet>> {
    // Errors never stop the run by themselves.
    let fail = |m| {
        let _ = diag::log_plain(Group::Error, m);
        None
    };
    let Ok(text) = std::fs::read(path) else {
        return fail(cat!("Cannot open Parameter Set '", path, "' for reading"));
    };
    let root = match json::parse(&text) {
        Ok(r) => r,
        Err(e) => return fail(cat!("Cannot open Parameter Set '", path, "': ", e)),
    };
    let Some(sets) = root.get("parameterSets") else {
        return fail(cat!("Parameter Set '", path, "' is not valid: no 'parameterSets' entry"));
    };
    let entries = |j: &Json| if let Json::Object(o) = j { o.clone() } else { Vec::new() };
    let read = |(name, set): (Bytes, Json)| ParameterSet {
        name: normalized(&name),
        values: entries(&set).iter().map(|(k, v)| (Name::from(&*String::from_utf8_lossy(&normalized(k))), plain_text(v))).collect(),
    };
    Some(entries(sets).into_iter().map(read).collect())
}

/// The file that `read_sets` reads.
pub fn write_sets(sets: &[ParameterSet]) -> Vec<u8> {
    let set = |s: &ParameterSet| {
        let values = s.values.iter().map(|(n, v)| (Bytes::from(n.as_bytes()), Json::String(v.clone())));
        (s.name.clone(), Json::Object(values.collect()))
    };
    let root = [
        ("parameterSets", Json::Object(sets.iter().map(set).collect())),
        ("fileFormatVersion", Json::string(b"1")),
    ];
    let mut out = Vec::new();
    object(root.into()).write(&mut out, 4);
    out
}

fn normalized(name: &[u8]) -> Bytes {
    match std::str::from_utf8(name) {
        Ok(s) => ident::nfc(s).as_bytes().into(),
        Err(_) => name.into(),
    }
}

/// Sets all parameters from a saved set; those it lacks get their defaults.
pub fn import(parameters: &mut [Parameter], set: &ParameterSet) {
    for p in parameters {
        match set.values.iter().rev().find(|v| v.0 == p.name) {
            Some((_, v)) => p.import(v),
            None => p.reset(),
        }
    }
}

pub fn find_set<'a>(sets: &'a [ParameterSet], name: &str) -> Option<&'a ParameterSet> {
    let name = normalized(name.as_bytes());
    sets.iter().find(|s| s.name == name)
}
