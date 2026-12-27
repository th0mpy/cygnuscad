//! `import()`.

mod nef;
mod obj;
mod off;
mod stl;
mod svg;
mod threemf;

use crate::mesh::Mesh;
use crate::polygon::{Outline, Polygon};
use crate::vector::translation;
use crate::{Geometry, Logged};
use cygnus_core::cat;
use cygnus_core::diag::{log, log_plain, Group};
use cygnus_core::dxf;
use cygnus_core::location::Location;
use cygnus_core::node::{Import, ImportType};

/// A file that is being read, for messages about it.
struct Source<'a> {
    kind: &'static str,
    path: &'a str,
    loc: &'a Location,
}

impl Source<'_> {
    /// `None` after telling why.
    fn read(&self) -> Logged<Option<Vec<u8>>> {
        if let Ok(data) = std::fs::read(self.path) {
            return Ok(Some(data));
        }
        let m = cat!("Can't open import file '", self.path, "', import() at line ", self.loc.first_line);
        log_plain(Group::Warning, m)?;
        Ok(None)
    }

    fn error(&self, number: usize, what: &str, line: &[u8]) -> Logged<()> {
        log(Group::Error, self.loc, "", cat!(
            self.kind, " line ", number, ", ", what, " line '", line, "' importing file '", self.path, "'"
        ))
    }
}

/// The lines of a file as `getline` sees them: a final line break is followed
/// by one more, empty line.
fn lines(data: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    let lines = data.split(|b| *b == b'\n').enumerate();
    lines.map(|(i, l)| (i + 1, trim(l)))
}

fn trim(line: &[u8]) -> &[u8] {
    let space = |b: &u8| b.is_ascii_whitespace() || *b == 0x0b;
    let start = line.iter().position(|b| !space(b)).unwrap_or(line.len());
    let end = line.iter().rposition(|b| !space(b)).map_or(start, |i| i + 1);
    &line[start..end]
}

fn words(line: &[u8]) -> Vec<&[u8]> {
    line.split(|b| b.is_ascii_whitespace() || *b == 0x0b).filter(|w| !w.is_empty()).collect()
}

fn number<T: std::str::FromStr>(word: &[u8]) -> Option<T> {
    std::str::from_utf8(word).ok()?.parse().ok()
}

fn point(words: &[&[u8]]) -> Option<[f64; 3]> {
    Some([number(words.first()?)?, number(words.get(1)?)?, number(words.get(2)?)?])
}

pub fn import(i: &Import, loc: &Location) -> Logged<Geometry> {
    let source = |kind| Source { kind, path: &i.file, loc };
    let mut mesh = match i.format {
        ImportType::Stl => stl::read(&source("STL"))?,
        ImportType::Off => off::read(&source("OFF File"))?,
        ImportType::Obj => obj::read(&source("OBJ File"))?,
        ImportType::ThreeMf => threemf::read(&source("3MF"))?,
        ImportType::Dxf => return drawing(i).map(Into::into),
        ImportType::Svg => return svg::import(i, loc).map(Into::into),
        ImportType::Nef3 => nef::read(&source("NEF"))?,
        ImportType::Unknown => {
            log_plain(Group::Error, cat!(
                "Unsupported file format while trying to import file '", i.file, "', import() at line ", loc.first_line
            ))?;
            Mesh::default()
        }
    };
    if i.center && i.format != ImportType::Nef3 && !mesh.vertices.is_empty() {
        mesh.transform(&translation(mesh.bounds().center().map(|x| -x)));
    }
    mesh.convexity = i.convexity;
    Ok(mesh.into())
}

fn drawing(i: &Import) -> Logged<Polygon> {
    let layer = i.layer.as_deref().unwrap_or_default();
    let drawing = dxf::read(&i.file, &dxf::Options { curve: i.curve, layer, origin: i.origin, scale: i.scale })?;
    let outline = |mut p: dxf::Path| {
        p.points.reverse();
        if p.closed {
            p.points.pop();
        }
        Outline { points: p.points, positive: true }
    };
    let outlines = drawing.paths.into_iter().map(outline).collect();
    let mut polygon = Polygon { outlines, sanitized: false, convexity: i.convexity };
    if i.center && !polygon.outlines.is_empty() {
        let c = polygon.bounds().center();
        polygon.transform(&[[1.0, 0.0, -c[0]], [0.0, 1.0, -c[1]]])?;
    }
    Ok(polygon)
}
