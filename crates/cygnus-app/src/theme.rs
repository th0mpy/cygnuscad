//! Colours of the editor, from the same files the original uses.

use crate::highlight::Style;
use crate::{look, resources, settings, ui};
use objc2::rc::Retained;
use objc2_app_kit::NSColor;
use cygnus_core::json::{self, Json};
use std::path::Path;

pub struct Theme {
    pub name: String,
    index: f64,
    file: Json,
}

impl Theme {
    /// All that there are, in the order for lists.
    pub fn all(folders: &[String]) -> Vec<Theme> {
        let mut out: Vec<Theme> = Vec::new();
        for folder in folders {
            for e in std::fs::read_dir(Path::new(folder).join("color-schemes/editor")).into_iter().flatten().flatten() {
                let Some(file) = std::fs::read(e.path()).ok().and_then(|t| json::parse(&t).ok()) else { continue };
                out.extend(Self::of(file));
            }
        }
        out.sort_by(|a, b| a.index.total_cmp(&b.index));
        out
    }

    pub fn parse(text: &str) -> Option<Theme> {
        Self::of(json::parse(text.as_bytes()).ok()?)
    }

    fn of(file: Json) -> Option<Theme> {
        let Some(Json::String(name)) = file.get("name") else { return None };
        let index = if let Some(Json::Number(n, _)) = file.get("index") { *n } else { 0.0 };
        Some(Theme { name: String::from_utf8_lossy(name).into_owned(), index, file })
    }

    /// The one that is chosen in the preferences.
    pub fn chosen() -> Theme {
        let name = settings::text("editor/syntaxhighlight");
        if name == Self::off().name {
            return Self::off();
        }
        let found = Self::all(&resources::folders()).into_iter().find(|t| t.name == name);
        found.unwrap_or_else(|| look::theme(look::dark()))
    }

    /// Plain black on white.
    pub fn off() -> Theme {
        Theme { name: "Off".into(), index: 0.0, file: Json::Null }
    }

    fn at(&self, path: &[&str]) -> Option<Retained<NSColor>> {
        let found = path.iter().try_fold(&self.file, |j, k| j.get(k))?;
        let Json::String(s) = found else { return None };
        ui::color(&String::from_utf8_lossy(s))
    }

    pub fn paper(&self) -> Retained<NSColor> {
        self.at(&["paper"]).unwrap_or_else(NSColor::whiteColor)
    }

    /// Whether it has the ground of the panels, so that nothing has to be drawn behind the text.
    pub fn is_automatic(&self) -> bool {
        self.name == look::AUTOMATIC
    }

    pub fn text(&self) -> Retained<NSColor> {
        self.at(&["text"]).unwrap_or_else(NSColor::blackColor)
    }

    pub fn caret(&self) -> Retained<NSColor> {
        self.at(&["caret", "foreground"]).unwrap_or_else(|| self.text())
    }

    pub fn line(&self) -> Option<Retained<NSColor>> {
        self.at(&["caret", "line-background"])
    }

    /// One of the entries under `colors`.
    pub fn color(&self, name: &str) -> Option<Retained<NSColor>> {
        self.at(&["colors", name])
    }

    pub fn style(&self, style: Style) -> Option<Retained<NSColor>> {
        let name = match style {
            Style::Text => return None,
            Style::Keyword => "keywords",
            Style::Transformation => "transformations",
            Style::Boolean => "booleans",
            Style::Function => "functions",
            Style::Model => "models",
            Style::Operator => "operator",
            Style::String => "string",
            Style::Number => "number",
            Style::Variable => "variables",
            Style::Special => "special-variables",
            Style::Comment => "comment",
        };
        self.color(name)
    }
}
