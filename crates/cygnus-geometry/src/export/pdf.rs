//! PDF files with one page. Everything is in points.

use super::Info;
use crate::Geometry;
use cygnus_core::color::{self, Color};
use cygnus_core::diag::{log_plain, Group, HardWarning};
use cygnus_core::{cat, fileutils};
use cygnus_fonts::{Direction, Segment, Text};
use std::fmt::Write;

const PER_MM: f64 = 72.0 / 25.4;
const MARGIN: f64 = 30.0;
const TICK: f64 = 5.0 * PER_MM;

fn paper(name: &str) -> [f64; 2] {
    match name {
        "a6" => [298.0, 420.0],
        "a5" => [420.0, 595.0],
        "a3" => [842.0, 1190.0],
        "letter" => [612.0, 792.0],
        "legal" => [612.0, 1008.0],
        "tabloid" => [792.0, 1224.0],
        _ => [595.0, 842.0],
    }
}

/// Text for the document's properties, which can have any character.
fn property(text: &str) -> String {
    let units = text.encode_utf16().map(|u| format!("{u:04X}")).collect::<String>();
    format!("<FEFF{units}>")
}

/// Text on the page, if the standard fonts have all of its characters.
fn plain(text: &str) -> Option<String> {
    let mut out = String::from("(");
    for c in text.chars() {
        match c {
            '(' | ')' | '\\' => out.extend(['\\', c]),
            ' '..='~' => out.push(c),
            '\u{a0}'..='\u{ff}' => out += &format!("\\{:03o}", c as u32),
            _ => return None,
        }
    }
    Some(out + ")")
}

/// The visible part of the plane, with the origin where the design has it.
struct Page {
    left: f64,
    right: f64,
    bottom: f64,
    top: f64,
    content: String,
}

impl Page {
    fn line(&mut self, a: [f64; 2], b: [f64; 2]) {
        let _ = writeln!(self.content, "{:.3} {:.3} m {:.3} {:.3} l S", a[0], a[1], b[0], b[1]);
    }

    fn text(&mut self, at: [f64; 2], size: f64, text: &str) {
        if let Some(text) = plain(text) {
            let _ = writeln!(self.content, "BT /F {size} Tf {:.3} {:.3} Td {text} Tj ET", at[0], at[1]);
        } else {
            self.shapes(at, size, text);
        }
    }

    /// Text as filled outlines, for any character that an installed font has.
    fn shapes(&mut self, at: [f64; 2], size: f64, text: &str) {
        let Ok(face) = cygnus_fonts::find("Liberation Sans") else { return };
        // The size of `text()` is not that of the letters' square, but 0.72 of it.
        let size = size * 0.72;
        let mut pen = at;
        for glyph in face.shape(&Text { text, direction: Direction::LeftToRight, script: "", language: "en" }) {
            let place = |p: [f64; 2]| [0, 1].map(|i| pen[i] + size * (p[i] + glyph.offset[i]));
            let mut last = [0.0; 2];
            for s in &glyph.outline {
                let _ = match *s {
                    Segment::Move(to) => {
                        let to = place(to);
                        writeln!(self.content, "{:.3} {:.3} m", to[0], to[1])
                    }
                    Segment::Line(to) => {
                        let to = place(to);
                        writeln!(self.content, "{:.3} {:.3} l", to[0], to[1])
                    }
                    Segment::Quadratic(c, to) => {
                        // The same curve with two control points.
                        let near = |end: [f64; 2]| place([0, 1].map(|i| end[i] + (c[i] - end[i]) * 2.0 / 3.0));
                        let (a, b, to) = (near(last), near(to), place(to));
                        writeln!(self.content, "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c", a[0], a[1], b[0], b[1], to[0], to[1])
                    }
                    Segment::Cubic(a, b, to) => {
                        let (a, b, to) = (place(a), place(b), place(to));
                        writeln!(self.content, "{:.3} {:.3} {:.3} {:.3} {:.3} {:.3} c", a[0], a[1], b[0], b[1], to[0], to[1])
                    }
                };
                let (Segment::Move(to) | Segment::Line(to) | Segment::Quadratic(_, to) | Segment::Cubic(_, _, to)) = *s;
                last = to;
            }
            if !glyph.outline.is_empty() {
                self.content += "f\n";
            }
            (0..2).for_each(|i| pen[i] += size * glyph.advance[i]);
        }
    }

    /// Multiples of a step in millimetres that are on the page.
    fn steps(from: f64, to: f64, step: f64) -> std::ops::RangeInclusive<i32> {
        (from / PER_MM / step).ceil() as i32..=(to / PER_MM / step).floor() as i32
    }

    fn axes(&mut self) {
        self.content += "/A60 gs 0 G 0 g 0.36 w\n";
        let (left, right, bottom, top) = (self.left, self.right, self.bottom, self.top);
        self.line([left, top], [left, bottom]);
        self.line([left, bottom], [right, bottom]);
        for i in Page::steps(left, right, 10.0) {
            let x = i as f64 * 10.0 * PER_MM;
            self.line([x, bottom], [x, bottom - TICK]);
            if i % 2 == 0 {
                self.text([x + 1.0, bottom - TICK + 2.0], 6.0, &(i * 10).to_string());
            }
        }
        for i in Page::steps(bottom, top, 10.0) {
            let y = i as f64 * 10.0 * PER_MM;
            self.line([left, y], [left - TICK, y]);
            if i % 2 == 0 {
                self.text([left - TICK, y + 3.0], 6.0, &(i * 10).to_string());
            }
        }
    }

    fn grid(&mut self, size: f64) {
        let size = if size < 1.0 { 2.0 } else { size };
        let major = if size > 10.0 { size as i32 } else { (10.0 / size) as i32 };
        let (left, right, bottom, top) = (self.left, self.right, self.bottom, self.top);
        let style = |page: &mut Page, i: i32| {
            page.content += if i % major == 0 { "/A60 gs 0.36 w\n" } else { "/A48 gs 0.24 w\n" };
        };
        for i in Page::steps(left, right, size) {
            style(self, i);
            let x = i as f64 * size * PER_MM;
            self.line([x, top], [x, bottom]);
        }
        for i in Page::steps(bottom, top, size) {
            style(self, i);
            let y = i as f64 * size * PER_MM;
            self.line([left, y], [right, y]);
        }
    }
}

fn outlines(g: &Geometry, out: &mut String) {
    match g {
        Geometry::List(l) => l.iter().for_each(|g| outlines(g, out)),
        Geometry::Polygon(p) => {
            for o in p.outlines.iter().filter(|o| !o.points.is_empty()) {
                for (i, p) in o.points.iter().enumerate() {
                    let command = if i == 0 { "m" } else { "l" };
                    let _ = writeln!(out, "{:.4} {:.4} {command}", p[0] * PER_MM, p[1] * PER_MM);
                }
                *out += "h\n";
            }
        }
        _ => {}
    }
}

pub fn write(g: &Geometry, info: &Info) -> Result<Vec<u8>, HardWarning> {
    let b = g.bounds();
    let (min, max) = ([b.min[0].floor(), b.min[1].ceil()], [b.max[0].ceil(), b.max[1].floor()]);
    let span = [0, 1].map(|i| ((max[i] - min[i]) * PER_MM).trunc());
    let center = [0, 1].map(|i| (min[i] * PER_MM + span[i] / 2.0).trunc());
    let mut size = paper(info.text("export-pdf/paper-size", "a4"));
    match info.text("export-pdf/orientation", "portrait") {
        "landscape" => size.reverse(),
        "auto" if span[0] > span[1] => size.reverse(),
        _ => {}
    }
    if (0..2).any(|i| span[i] > size[i] - MARGIN) {
        log_plain(Group::ExportWarning, cat!("Geometry is too large to fit into selected size."))?;
    }

    let mut page = Page {
        left: center[0] - size[0] / 2.0 + MARGIN,
        right: center[0] + size[0] / 2.0 - MARGIN,
        bottom: center[1] - size[1] / 2.0 + MARGIN,
        top: center[1] + size[1] / 2.0 - MARGIN,
        content: format!("1 0 0 1 {:.3} {:.3} cm\n", size[0] / 2.0 - center[0], size[1] / 2.0 - center[1]),
    };
    let ink = |key: &str| -> Color { color::parse(info.text(key, "black").as_bytes()).unwrap_or([0.0, 0.0, 0.0, 1.0]) };
    let (fill, stroke) = (ink("export-pdf/fill-color"), ink("export-pdf/stroke-color"));
    let paint = match (info.flag("export-pdf/fill", false), info.flag("export-pdf/stroke", true)) {
        (true, true) => "B*",
        (true, false) => "f*",
        (false, true) => "S",
        (false, false) => "n",
    };
    let width = info.number("export-pdf/stroke-width", 0.35) * PER_MM;
    let _ = writeln!(
        page.content, "q /Ink gs {} {} {} rg {} {} {} RG {width:.4} w",
        fill[0], fill[1], fill[2], stroke[0], stroke[1], stroke[2]
    );
    outlines(g, &mut page.content);
    let _ = writeln!(page.content, "{paint} Q");

    page.content += "/A48 gs\n";
    if info.flag("export-pdf/show-filename", false) {
        page.text([page.left, page.top], 10.0, info.path);
    }
    if info.flag("export-pdf/show-scale", true) {
        page.axes();
        page.content += "/A60 gs\n";
        if info.flag("export-pdf/show-scale-message", true) {
            page.text([page.left + 1.0, page.bottom + 1.0], 5.0,
                "Scale is to calibrate actual printed dimension. Check both X and Y. Measure between tick 0 and last tick");
        }
        if info.flag("export-pdf/show-grid", false) {
            page.grid(info.number("export-pdf/grid-size", 10.0));
        }
    }

    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {} {}] /Contents 4 0 R /Resources << /Font << /F 5 0 R >> \
             /ExtGState << /A48 << /CA 0.48 /ca 0.48 >> /A60 << /CA 0.6 /ca 0.6 >> /Ink << /CA {} /ca {} >> >> >> >>",
            size[0], size[1], stroke[3], fill[3]
        ),
        format!("<< /Length {} >>\nstream\n{}endstream", page.content.len(), page.content),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>".to_string(),
    ];
    let described = info.flag("export-pdf/add-meta-data", true);
    if described {
        let date: String = super::threemf::now().chars().filter(char::is_ascii_digit).collect();
        let title = fileutils::file_name(info.title);
        let mut text = format!("<< /Creator {} /CreationDate (D:{date}Z)", property(super::CREATOR));
        for (name, key, default) in [
            ("Title", "export-pdf/meta-data-title", title.as_str()),
            ("Author", "export-pdf/meta-data-author", ""),
            ("Subject", "export-pdf/meta-data-subject", ""),
            ("Keywords", "export-pdf/meta-data-keywords", ""),
        ] {
            let value = info.text(key, "");
            let value = if value.is_empty() { default } else { value };
            if !value.is_empty() {
                let _ = write!(text, " /{name} {}", property(value));
            }
        }
        objects.push(text + " >>");
    }

    let mut out = String::from("%PDF-1.4\n");
    let mut places = Vec::new();
    for (i, o) in objects.iter().enumerate() {
        places.push(out.len());
        let _ = writeln!(out, "{} 0 obj\n{o}\nendobj", i + 1);
    }
    let table = out.len();
    let _ = writeln!(out, "xref\n0 {}\n0000000000 65535 f ", places.len() + 1);
    places.iter().for_each(|p| out += &format!("{p:010} 00000 n \n"));
    let about = if described { format!(" /Info {} 0 R", places.len()) } else { String::new() };
    let _ = writeln!(out, "trailer\n<< /Size {} /Root 1 0 R{about} >>\nstartxref\n{table}\n%%EOF", places.len() + 1);
    Ok(out.into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use cygnus_core::camera::Camera;
    use std::collections::HashMap;

    fn page(title: &str, settings: &[(&str, &str)]) -> String {
        let settings: HashMap<_, _> = settings.iter().map(|(k, v)| (format!("export-pdf/{k}"), v.to_string())).collect();
        let info = Info { title, path: title, camera: &Camera::default(), settings: &settings };
        let square = crate::shapes::square([60.0, 40.0], false);
        String::from_utf8(write(&square.into(), &info).ok().unwrap()).unwrap()
    }

    #[test]
    fn follows_the_options() {
        assert!(page("a.scad", &[]).contains("/MediaBox [0 0 595 842]"));
        assert!(page("a.scad", &[("paper-size", "a6"), ("orientation", "auto")]).contains("/MediaBox [0 0 420 298]"));
        assert!(page("a.scad", &[("fill", "true"), ("fill-color", "red")]).contains("q /Ink gs 1 0 0 rg"));
        assert!(!page("a.scad", &[("show-scale", "0")]).contains("Scale is to calibrate"));
        assert!(!page("a.scad", &[]).contains("(a.scad)"));
        assert!(page("a.scad", &[("show-filename", "true")]).contains("(a.scad)"));
        assert!(page("a.scad", &[("meta-data-author", "A")]).contains("/Author <FEFF0041>"));
        assert!(!page("a.scad", &[("add-meta-data", "false")]).contains("/Creator"));
    }
}
