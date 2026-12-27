//! SVG drawings.

mod parse;
mod path;
mod xml;

use crate::clip::{self, ClipType, JoinType};
use crate::polygon::{apply, Matrix2, Outline, Polygon};
use crate::vector::{Bounds, V2};
use crate::Logged;
use clipper2_rust::EndType;
use cygnus_core::cat;
use cygnus_core::curve::Discretizer;
use cygnus_core::diag::{log, log_plain, Group, HardWarning};
use cygnus_core::location::Location;
use cygnus_core::math::{cos, sin};
use cygnus_core::node::Import;
use cygnus_core::numfmt::stream;
use parse::{number, tokens, Alignment, Length, Unit};
use std::collections::HashMap;
use std::rc::Rc;
use xml::{Attributes, Tag};

type Points = Vec<V2>;

/// What all `<use>` elements together may add.
const CLONE_LIMIT: usize = 100_000;

const INCH: f64 = 25.4;

#[derive(Clone)]
struct Page {
    size: [Length; 2],
    view_box: Option<[f64; 4]>,
    alignment: Alignment,
}

/// Turns user units into millimetres.
#[derive(Clone, Copy)]
struct Mapping {
    height: f64,
    scale: V2,
    align: V2,
    origin: V2,
}

impl Mapping {
    /// Without the final move.
    fn apply(&self, p: V2) -> V2 {
        [self.scale[0] * (p[0] - self.origin[0]), self.scale[1] * (-self.origin[1] - p[1])]
    }
}

impl Page {
    fn new(a: &Attributes) -> Self {
        let get = |name| a.get(name).map_or("", String::as_str);
        Page {
            size: [parse::length(get("width")), parse::length(get("height"))],
            view_box: parse::view_box(get("viewBox")),
            alignment: parse::alignment(get("preserveAspectRatio")),
        }
    }

    fn mapping(&self, dpi: f64) -> Mapping {
        let millimetres = |axis: usize| {
            let Length { number, unit } = self.size[axis];
            let viewed = self.view_box.map(|v| v[axis + 2]);
            match unit {
                Unit::None => INCH * number / dpi,
                Unit::Px => INCH * number / 96.0,
                Unit::Pt => INCH * number / 72.0,
                Unit::Pc => INCH * number / 6.0,
                Unit::In => INCH * number,
                Unit::Cm => 10.0 * number,
                Unit::Mm => number,
                Unit::Percent => viewed.map_or(0.0, |v| INCH * number / 100.0 * v / dpi),
                Unit::Undefined => viewed.map_or(0.0, |v| INCH * v / dpi),
                Unit::Font => viewed.unwrap_or(0.0),
            }
        };
        let size = [millimetres(0), millimetres(1)];
        let mut m = Mapping { height: size[1], scale: [1.0; 2], align: [0.0; 2], origin: [0.0; 2] };
        let Some(view) = self.view_box else { return m };
        for axis in 0..2 {
            let Length { number, unit } = self.size[axis];
            let part = if unit == Unit::Percent { number / 100.0 } else { 1.0 };
            m.origin[axis] = part * view[axis];
            m.scale[axis] = size[axis] / view[axis + 2];
        }
        if let Some(place) = self.alignment.place {
            let [x, y] = m.scale;
            let first = if self.alignment.meet { x < y } else { x > y };
            let scale = if first { x } else { y };
            m.scale = [scale; 2];
            m.align = [0, 1].map(|i| (size[i] - scale * view[i + 2]) * place[i]);
        }
        m
    }
}

/// How the shape being read is drawn.
struct Pen {
    quality: Discretizer,
    /// The size of a user unit in the result.
    scale: f64,
    width: f64,
    cap: EndType,
    join: JoinType,
}

impl Pen {
    fn new(style: &Style, quality: Discretizer, scale: f64) -> Self {
        let width = number(&style.get("stroke-width"));
        let cap = match style.get("stroke-linecap").as_str() {
            "round" => EndType::Round,
            "square" => EndType::Square,
            _ => EndType::Butt,
        };
        let join = match style.get("stroke-linejoin").as_str() {
            "bevel" => JoinType::Square,
            "round" => JoinType::Round,
            _ => JoinType::Miter,
        };
        Pen { quality, scale, width: if width < 0.01 { 1.0 } else { width }, cap, join }
    }

    /// Curves then have the same number of segments as in OpenSCAD 2021.01.
    fn is_default(&self) -> bool {
        self.quality == Discretizer { fn_: 0.0, fs: 2.0, fa: 12.0, fe: 0.0 }
    }

    fn stroke(&self, path: &[V2]) -> Vec<Points> {
        let mut outlines = clip::stroke(path, self.width, self.join, self.cap);
        outlines.iter_mut().for_each(|o| o.extend(o.first().copied()));
        outlines
    }

    fn ellipse(&self, center: V2, r: V2) -> Points {
        let n = if self.is_default() { 40 } else { self.quality.circle(r[0].max(r[1]) * self.scale) };
        let angle = |i: i32| i as f64 * 360.0 / n as f64;
        (1..=n).map(|i| [r[0] * sin(angle(i)) + center[0], r[1] * cos(angle(i)) + center[1]]).collect()
    }
}

/// Attributes that may also be part of `style`.
struct Style<'a>(&'a Attributes);

impl Style<'_> {
    /// The attribute, or else the style.
    fn get(&self, name: &str) -> String {
        match self.0.get(name) {
            Some(v) if !v.is_empty() => v.clone(),
            _ => self.inner(name),
        }
    }

    fn inner(&self, name: &str) -> String {
        let style = self.0.get("style").map_or("", String::as_str);
        let entries = style.split(';').filter_map(|s| s.split_once(':'));
        let mut found = entries.filter(|(n, v)| n.trim() == name && !v.contains(':'));
        found.next().map_or(String::new(), |(_, v)| v.trim().into())
    }
}

#[derive(Clone, Default)]
struct Shape {
    parent: Option<usize>,
    children: Vec<usize>,
    id: Option<String>,
    layer: Option<String>,
    transform: Vec<Matrix2>,
    /// Not displayed.
    hidden: bool,
    /// Asked for by `id` or `layer`.
    selected: bool,
    page: Option<Page>,
    paths: Vec<Points>,
}

struct Drawing<'a> {
    import: &'a Import,
    shapes: Vec<Shape>,
    /// The shapes that are drawn, in order.
    shown: Vec<usize>,
    /// What `<use>` can refer to.
    named: HashMap<String, usize>,
    open: Vec<usize>,
    in_defs: bool,
    clones: usize,
    unit: f64,
    matched: bool,
}

enum Stop {
    HardWarning,
    /// Ends the import with a message.
    Failed(String),
}

impl From<HardWarning> for Stop {
    fn from(_: HardWarning) -> Self {
        Stop::HardWarning
    }
}

fn multiply(a: &Matrix2, b: &Matrix2) -> Matrix2 {
    let mut m = a.map(|r| [0, 1, 2].map(|i| r[0] * b[0][i] + r[1] * b[1][i]));
    m[0][2] += a[0][2];
    m[1][2] += a[1][2];
    m
}

/// The largest factor by which a matrix makes things longer.
fn largest_scale(m: &Matrix2) -> f64 {
    let [[a, b, _], [c, d, _]] = *m;
    ((a + d).hypot(b - c) + (a - d).hypot(b + c)) / 2.0
}

impl Drawing<'_> {
    /// Leaves out the outermost shape, whose transformation has no effect.
    fn ancestors(&self, shape: usize) -> impl Iterator<Item = &Shape> {
        let first = Some(&self.shapes[shape]);
        std::iter::successors(first, |s| s.parent.map(|p| &self.shapes[p])).filter(|s| s.parent.is_some())
    }

    fn matrix(&self, shape: usize) -> Matrix2 {
        let transforms = self.ancestors(shape).flat_map(|s| s.transform.iter().rev());
        transforms.fold([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], |m, t| multiply(t, &m))
    }

    fn is_wanted(&self, shape: usize) -> bool {
        let s = &self.shapes[shape];
        let (id, layer) = (self.import.id.as_deref(), self.import.layer.as_deref());
        let is_layer = |s: &Shape| s.layer.as_deref().map(str::as_bytes) == layer;
        match (id, layer) {
            (None, None) => s.parent.is_none(),
            (None, Some(_)) => is_layer(s),
            (Some(id), _) => {
                s.id.as_deref().map(str::as_bytes) == Some(id)
                    && (layer.is_none() || self.ancestors(shape).any(is_layer))
            }
        }
    }

    /// Whether the shape or something around it was selected, with nothing
    /// hidden in between.
    fn is_visible(&self, shape: usize) -> bool {
        let mut next = Some(shape);
        while let Some(s) = next.map(|i| &self.shapes[i]) {
            if s.selected || s.hidden {
                return s.selected;
            }
            next = s.parent;
        }
        false
    }

    fn add(&mut self, shape: Shape) -> usize {
        let i = self.shapes.len();
        if let Some(p) = shape.parent {
            self.shapes[p].children.push(i);
        }
        self.shapes.push(shape);
        i
    }

    fn start(&mut self, name: &str, a: &Attributes) -> Result<(), Stop> {
        if name == "defs" {
            self.in_defs = true;
        }
        let known = [
            "circle", "ellipse", "line", "text", "tspan", "data", "polygon", "polyline", "rect", "svg", "path", "g",
            "use",
        ];
        if !known.contains(&name) {
            return Ok(());
        }
        let get = |name| a.get(name).map_or("", String::as_str);
        let value = |name| number(get(name));
        let parent = self.open.last().copied();
        let mut shape = Shape { parent, ..Default::default() };
        let mut pen = None;
        if name == "svg" {
            let page = Page::new(a);
            if parent.is_none() {
                let [x, y] = page.mapping(self.import.dpi).scale;
                self.unit = x.abs().max(y.abs());
            }
            shape.page = Some(page);
        } else {
            let style = Style(a);
            let display = style.inner("display");
            shape.id = a.get("id").cloned();
            shape.hidden = if display.is_empty() { get("display") == "none" } else { display == "none" };
            if get("inkscape:groupmode") == "layer" {
                shape.layer = a.get("inkscape:label").cloned();
            }
            shape.transform = parse::transform(get("transform"));
            pen = Some(Pen::new(&style, self.import.curve, 1.0));
        }
        let i = self.add(shape);
        if self.is_wanted(i) {
            self.shapes[i].selected = true;
            self.matched = true;
        }
        if let Some(mut pen) = pen {
            pen.scale = self.unit * largest_scale(&self.matrix(i));
            self.shapes[i].paths = draw(name, a, &pen);
        }
        if ["svg", "g", "text", "tspan"].contains(&name) {
            self.open.push(i);
        }
        if name == "use" {
            // Rounded, as the original writes it into the attribute.
            let shift = format!("translate({},{})", stream(value("x")), stream(value("y")));
            self.shapes[i].transform.extend(parse::transform(&shift));
            let href = if get("href").is_empty() { get("xlink:href") } else { get("href") };
            if let Some(original) = href.strip_prefix('#').and_then(|id| self.named.get(id)).copied() {
                self.clones += self.count(original);
                if self.clones > CLONE_LIMIT {
                    return Err(Stop::Failed(format!(
                        "<use> elements generated too many shapes ({}, limit {CLONE_LIMIT}); aborting the SVG import.",
                        self.clones
                    )));
                }
                self.copy(original, i);
            }
        }
        if !self.in_defs {
            self.shown.push(i);
        } else if let Some(id) = self.shapes[i].id.clone().filter(|id| !id.is_empty()) {
            self.named.entry(id).or_insert(i);
        }
        Ok(())
    }

    fn end(&mut self, name: &str) {
        match name {
            "defs" => self.in_defs = false,
            "g" | "svg" | "tspan" | "text" => {
                self.open.pop();
            }
            _ => {}
        }
    }

    /// The shape and everything in it.
    fn count(&self, shape: usize) -> usize {
        1 + self.shapes[shape].children.iter().map(|c| self.count(*c)).sum::<usize>()
    }

    fn copy(&mut self, original: usize, parent: usize) {
        let mut shape = self.shapes[original].clone();
        shape.parent = Some(parent);
        let children = std::mem::take(&mut shape.children);
        let i = self.add(shape);
        if !self.in_defs {
            self.shown.push(i);
        }
        children.iter().for_each(|c| self.copy(*c, i));
    }

    fn outlines(&self) -> Polygon {
        let mut m = Mapping { height: 0.0, scale: [1.0; 2], align: [0.0; 2], origin: [0.0; 2] };
        let mut bounds = Bounds::of([]);
        let mut shown = Vec::new();
        for i in &self.shown {
            let shape = &self.shapes[*i];
            if let Some(page) = &shape.page {
                m = page.mapping(self.import.dpi);
            }
            if shape.paths.is_empty() || !self.is_visible(*i) {
                continue;
            }
            let matrix = self.matrix(*i);
            let moved = |path: &Points| path.iter().map(|p| apply(&matrix, *p)).collect::<Points>();
            let paths: Vec<Points> = shape.paths.iter().filter(|p| !p.is_empty()).map(moved).collect();
            for p in paths.iter().flatten() {
                let [x, y] = m.apply(*p);
                bounds.add([x, y, 0.0]);
            }
            shown.push(paths);
        }
        let offset = if self.import.center {
            let c = bounds.center();
            [-c[0], -c[1]]
        } else {
            [m.align[0], m.height - m.align[1]]
        };
        let place = |p: V2| {
            let [x, y] = m.apply(p);
            [x + offset[0], y + offset[1]]
        };
        let polygon = |paths: Vec<Points>| {
            let outline = |p: Points| Outline { points: p.into_iter().map(place).collect(), positive: true };
            Some(Rc::new(Polygon { outlines: paths.into_iter().map(outline).collect(), ..Default::default() }))
        };
        let polygons: Vec<_> = shown.into_iter().map(polygon).collect();
        clip::combine(&polygons, ClipType::Union)
    }
}

/// The outlines of a single shape, in its own units.
fn draw(name: &str, a: &Attributes, pen: &Pen) -> Vec<Points> {
    let get = |name| a.get(name).map_or("", String::as_str);
    let value = |name| number(get(name));
    let points = || {
        let numbers: Vec<f64> = tokens(get("points"), " ,", "").into_iter().map(number).collect();
        numbers.chunks_exact(2).map(|c| [c[0], c[1]]).collect::<Points>()
    };
    match name {
        "circle" => vec![pen.ellipse([value("cx"), value("cy")], [value("r"); 2])],
        "ellipse" => vec![pen.ellipse([value("cx"), value("cy")], [value("rx"), value("ry")])],
        "line" => pen.stroke(&[[value("x1"), value("y1")], [value("x2"), value("y2")]]),
        "polyline" => pen.stroke(&points()),
        "polygon" => {
            let mut points = points();
            points.extend(points.first().copied());
            vec![points]
        }
        "rect" => {
            let [x, y, w, h] = ["x", "y", "width", "height"].map(value);
            let [mut rx, mut ry] = ["rx", "ry"].map(value);
            let given = |r: f64| r.abs() >= 1e-8;
            if !given(rx) && !given(ry) {
                return vec![vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h], [x, y]]];
            }
            if !given(rx) {
                rx = ry;
            } else if !given(ry) {
                ry = rx;
            }
            rx = rx.min(w / 2.0);
            ry = ry.min(h / 2.0);
            // Rounded to six digits, as in the original.
            let [left, right, top, bottom] = [x + rx, x + w - rx, y + ry, y + h - ry].map(stream);
            let arc = format!("A {},{} 0 0,1", stream(rx), stream(ry));
            let [x0, y0, x1, y1] = [x, y, x + w, y + h].map(stream);
            let path = format!(
                "M {left},{y0} H {right} {arc} {x1},{top} V {bottom} {arc} {right},{y1} \
                 H {left} {arc} {x0},{bottom} V {top} {arc} {left},{y0} z"
            );
            path::draw(&path, pen)
        }
        "path" => path::draw(get("d"), pen),
        _ => Vec::new(),
    }
}

fn read(import: &Import, loc: &Location) -> Result<Polygon, Stop> {
    let file = &import.file;
    let data = std::fs::read(file).map_err(|_| Stop::Failed(format!("Can't open file '{file}'")))?;
    let mut d = Drawing {
        import,
        shapes: Vec::new(),
        shown: Vec::new(),
        named: HashMap::new(),
        open: Vec::new(),
        in_defs: false,
        clones: 0,
        unit: 1.0,
        matched: false,
    };
    let valid = xml::read(&data, |tag| match tag {
        Tag::Start(name, attributes) => d.start(name, &attributes),
        Tag::End(name) => {
            d.end(name);
            Ok(())
        }
    })?;
    if !valid {
        return Err(Stop::Failed(format!("Error parsing file '{file}'")));
    }
    let filters = [("id", &import.id), ("layer", &import.layer)];
    let given = filters.iter().filter_map(|(name, v)| v.as_ref().map(|v| cat!(*name, " = \"", v, "\"")));
    let given: Vec<Vec<u8>> = given.collect();
    if !given.is_empty() && !d.matched {
        log(Group::Warning, loc, "", cat!("import() filter ", given.join(&b", "[..]), " did not match anything"))?;
    }
    Ok(d.outlines())
}

pub fn import(import: &Import, loc: &Location) -> Logged<Polygon> {
    match read(import, loc) {
        Ok(p) => Ok(Polygon { convexity: import.convexity, ..p }),
        Err(Stop::HardWarning) => Err(HardWarning),
        Err(Stop::Failed(why)) => {
            log_plain(Group::Error, cat!(why, ", import() at line ", loc.first_line))?;
            Ok(Polygon::default())
        }
    }
}
