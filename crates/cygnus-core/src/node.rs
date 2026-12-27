//! The tree of objects a design evaluates to, and its text form.

use crate::ast::{put_quoted, Instantiation};
use crate::color::Color;
use crate::curve::Discretizer;
use crate::diag::Put;
use crate::location::Location;
use crate::math::Matrix4;
use crate::numfmt::stream;
use crate::text::TextParams;
use crate::{cat, fileutils};
use std::rc::Rc;

pub type NodeRef = Rc<Node>;

#[derive(Debug)]
pub struct Node {
    pub kind: Kind,
    /// Where it was created; none for the root.
    pub inst: Option<Rc<Instantiation>>,
    /// The name of the user module that made a group.
    pub module: Option<crate::Name>,
    pub children: Vec<NodeRef>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImportType {
    Unknown,
    Stl,
    Off,
    Dxf,
    Nef3,
    ThreeMf,
    Svg,
    Obj,
}

#[derive(Clone, Debug)]
pub struct Import {
    pub format: ImportType,
    pub file: String,
    pub id: Option<Vec<u8>>,
    pub layer: Option<Vec<u8>>,
    pub origin: [f64; 2],
    pub dpi: f64,
    pub scale: f64,
    pub center: bool,
    pub convexity: i32,
    /// Accepted but unused, as in the original.
    pub width: f64,
    pub height: f64,
    pub curve: Discretizer,
}

#[derive(Clone, Debug)]
pub struct LinearExtrude {
    pub height: [f64; 3],
    pub scale: [f64; 2],
    pub center: bool,
    pub twist: f64,
    pub slices: Option<u32>,
    pub segments: Option<u32>,
    pub convexity: u32,
    pub curve: Discretizer,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Join {
    Round,
    Miter,
    Square,
}

#[derive(Clone, Debug)]
pub enum Kind {
    Root,
    Group,
    /// A group whose children count as its parent's.
    List,
    Union,
    Difference,
    Intersection,
    Transform(&'static str, Matrix4),
    Color(Color),
    Cube { size: [f64; 3], center: bool },
    Sphere { curve: Discretizer, r: f64, octa: bool },
    Cylinder { curve: Discretizer, h: f64, r1: f64, r2: f64, center: bool },
    Polyhedron { points: Vec<[f64; 3]>, faces: Vec<Vec<usize>>, convexity: i32 },
    Square { size: [f64; 2], center: bool },
    Circle { curve: Discretizer, r: f64 },
    Polygon { points: Vec<[f64; 2]>, paths: Vec<Vec<usize>>, convexity: i32 },
    Text(Box<TextParams>),
    Import(Box<Import>),
    Surface { file: String, center: bool, invert: bool, convexity: i32 },
    LinearExtrude(Box<LinearExtrude>),
    RotateExtrude { angle: f64, start: f64, convexity: i32, curve: Discretizer },
    Offset { delta: f64, join: Join, curve: Discretizer },
    Projection { cut: bool, convexity: i32 },
    Render { convexity: i32 },
    Minkowski { convexity: i32 },
    Hull,
    Fill,
    Resize { size: [f64; 3], auto: [bool; 3], convexity: i32 },
    Roof { straight: bool, curve: Discretizer, convexity: i32 },
}

/// `[a, b, c]`, or whatever the separator is.
fn list<T>(items: impl IntoIterator<Item = T>, separator: &str, show: impl Fn(T) -> String) -> String {
    let items: Vec<String> = items.into_iter().map(show).collect();
    format!("[{}]", items.join(separator))
}

fn numbers(v: &[f64]) -> String {
    list(v, ", ", |x| stream(*x))
}

fn indices(v: &[Vec<usize>]) -> String {
    list(v, ", ", |p| list(p, ", ", |i| i.to_string()))
}

/// Text in quotes, with special characters escaped.
pub struct Quoted<'a>(pub &'a [u8]);

impl Put for Quoted<'_> {
    fn put(&self, out: &mut Vec<u8>) {
        put_quoted(out, self.0);
    }
}

fn file(path: &str) -> String {
    fileutils::uncomplete(path, "")
}

/// Seconds since 1970, or zero if there is no such file.
fn timestamp(path: &str) -> u64 {
    let modified = std::fs::metadata(path).and_then(|m| m.modified()).ok();
    modified.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs())
}

impl Put for LinearExtrude {
    fn put(&self, out: &mut Vec<u8>) {
        let mut add = |s: String| s.put(out);
        let h = self.height;
        let length = (h[0] * h[0] + h[1] * h[1] + h[2] * h[2]).sqrt();
        add(format!("linear_extrude(height = {}", stream(length)));
        if length > 0.0 && h[2] / length < 1.0 {
            let [x, y, z] = h.map(|x| stream(x / length));
            add(format!(", v = [ {x}, {y}, {z}]"));
        }
        if self.center {
            add(", center = true".into());
        }
        if self.twist != 0.0 {
            add(format!(", twist = {}", stream(self.twist)));
        }
        if let Some(n) = self.slices {
            add(format!(", slices = {n}"));
        }
        if let Some(n) = self.segments {
            add(format!(", segments = {n}"));
        }
        if self.scale[0] != self.scale[1] {
            add(format!(", scale = {}", numbers(&self.scale)));
        } else if self.scale[0] != 1.0 {
            add(format!(", scale = {}", stream(self.scale[0])));
        }
        if self.slices.is_none() || self.segments.is_none() {
            out.extend(cat!(", ", self.curve));
        }
        if self.convexity > 1 {
            out.extend(cat!(", convexity = ", self.convexity));
        }
        ")".put(out);
    }
}

impl Put for Import {
    fn put(&self, out: &mut Vec<u8>) {
        out.extend(cat!("import(file = ", Quoted(file(&self.file).as_bytes())));
        if let Some(id) = &self.id {
            out.extend(cat!(", id = ", Quoted(id)));
        }
        if let Some(l) = &self.layer {
            out.extend(cat!(", layer = ", Quoted(l)));
        }
        out.extend(cat!(", origin = ", numbers(&self.origin)));
        if self.format == ImportType::Svg {
            out.extend(cat!(", dpi = ", stream(self.dpi)));
        }
        out.extend(cat!(
            ", scale = ", stream(self.scale), ", center = ", self.center.to_string(), ", convexity = ",
            self.convexity, ", ", self.curve, ", timestamp = ", timestamp(&self.file), ")"
        ));
    }
}

impl Put for Kind {
    fn put(&self, out: &mut Vec<u8>) {
        let text = match self {
            Kind::Root => "root()".into(),
            Kind::Group => "group()".into(),
            Kind::List => "list()".into(),
            Kind::Union => "union()".into(),
            Kind::Difference => "difference()".into(),
            Kind::Intersection => "intersection()".into(),
            Kind::Hull => "hull()".into(),
            Kind::Fill => "fill()".into(),
            Kind::Transform(_, m) => cat!("multmatrix(", list(m, ", ", |r| numbers(r)), ")"),
            Kind::Color(c) => cat!("color(", numbers(&c.map(f64::from)), ")"),
            Kind::Cube { size, center } => cat!("cube(size = ", numbers(size), ", center = ", center.to_string(), ")"),
            Kind::Sphere { curve, r, octa } => {
                cat!("sphere(", curve, ", r = ", stream(*r), ", style = \"", if *octa { "octa" } else { "orig" }, "\")")
            }
            Kind::Cylinder { curve, h, r1, r2, center } => cat!(
                "cylinder(", curve, ", h = ", stream(*h), ", r1 = ", stream(*r1), ", r2 = ", stream(*r2),
                ", center = ", center.to_string(), ")"
            ),
            Kind::Polyhedron { points, faces, convexity } => cat!(
                "polyhedron(points = ", list(points, ", ", |p| numbers(p)), ", faces = ", indices(faces),
                ", convexity = ", *convexity, ")"
            ),
            Kind::Square { size, center } => {
                cat!("square(size = ", numbers(size), ", center = ", center.to_string(), ")")
            }
            Kind::Circle { curve, r } => cat!("circle(", curve, ", r = ", stream(*r), ")"),
            Kind::Polygon { points, paths, convexity } => cat!(
                "polygon(points = ", list(points, ", ", |p| numbers(p)), ", paths = ",
                if paths.is_empty() { "undef".to_string() } else { indices(paths) },
                ", convexity = ", *convexity, ")"
            ),
            Kind::Text(t) => {
                let q = |s| Quoted(s);
                let mut m = cat!(
                    "text(text = ", q(&t.text), ", size = ", stream(t.size), ", spacing = ", stream(t.spacing),
                    ", font = ", q(&t.font), ", direction = ", q(&t.direction), ", language = ", q(&t.language)
                );
                if !t.script.is_empty() {
                    m.extend(cat!(", script = ", q(&t.script)));
                }
                m.extend(cat!(", halign = ", q(&t.halign), ", valign = ", q(&t.valign), ", ", t.curve, ")"));
                m
            }
            Kind::Import(i) => return i.put(out),
            Kind::Surface { file: f, center, invert, .. } => cat!(
                "surface(file = ", Quoted(file(f).as_bytes()), ", center = ", center.to_string(), ", invert = ",
                invert.to_string(), ", timestamp = ", timestamp(f), ")"
            ),
            Kind::LinearExtrude(e) => return e.put(out),
            Kind::RotateExtrude { angle, start, convexity, curve } => cat!(
                "rotate_extrude(angle = ", stream(*angle), ", start = ", stream(*start), ", convexity = ",
                *convexity, ", ", curve, ")"
            ),
            Kind::Offset { delta, join, curve } => {
                let mut m = cat!("offset(", if *join == Join::Round { "r" } else { "delta" }, " = ", stream(*delta));
                if *join != Join::Round {
                    m.extend(cat!(", chamfer = ", (*join == Join::Square).to_string()));
                }
                m.extend(cat!(", ", curve, ")"));
                m
            }
            Kind::Projection { cut, convexity } => {
                cat!("projection(cut = ", cut.to_string(), ", convexity = ", *convexity, ")")
            }
            Kind::Render { convexity } => cat!("render(convexity = ", *convexity, ")"),
            Kind::Minkowski { convexity } => cat!("minkowski(convexity = ", *convexity, ")"),
            Kind::Resize { size, auto, convexity } => cat!(
                "resize(newsize = ", list(size, ",", |x| stream(*x)), ", auto = ",
                list(auto, ",", |b| (*b as u8).to_string()), ", convexity = ", *convexity, ")"
            ),
            Kind::Roof { straight, curve, convexity } => cat!(
                "roof(method = \"", if *straight { "straight" } else { "voronoi" }, "\", ", curve,
                ", convexity = ", *convexity, ")"
            ),
        };
        out.extend(text);
    }
}

impl Node {
    pub fn new(kind: Kind, inst: Option<Rc<Instantiation>>, children: Vec<NodeRef>) -> NodeRef {
        Rc::new(Node { kind, inst, module: None, children })
    }

    fn flag(&self, f: fn(&Instantiation) -> bool) -> bool {
        self.inst.as_deref().is_some_and(f)
    }

    /// The `.csg` form, itself a valid design.
    pub fn to_csg(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.write(&mut out, 0, false, false);
        out
    }

    fn write(&self, out: &mut Vec<u8>, level: usize, mut background: bool, mut highlight: bool) {
        if matches!(self.kind, Kind::Root | Kind::List) {
            background |= self.flag(|i| i.background);
            highlight |= self.flag(|i| i.highlight);
            for c in &self.children {
                c.write(out, level, background, highlight);
            }
            return;
        }
        if background || self.flag(|i| i.background) {
            out.push(b'%');
        }
        if highlight || self.flag(|i| i.highlight) {
            out.push(b'#');
        }
        let tabs = |out: &mut Vec<u8>| out.resize(out.len() + level, b'\t');
        tabs(out);
        self.kind.put(out);
        if self.children.is_empty() {
            ";\n".put(out);
            return;
        }
        " {\n".put(out);
        for c in &self.children {
            c.write(out, level + 1, background, highlight);
        }
        tabs(out);
        "}\n".put(out);
    }

    /// The first object marked with `!`, and where another one is.
    pub fn find_root_tag(self: &NodeRef) -> (Option<NodeRef>, Option<Location>) {
        fn search(node: &Node, tag: &mut Option<NodeRef>, other: &mut Option<Location>) {
            for c in &node.children {
                if let Some(inst) = c.inst.as_ref().filter(|i| i.root) {
                    match tag {
                        None => *tag = Some(c.clone()),
                        Some(t) if t.inst.as_ref().is_some_and(|i| !Rc::ptr_eq(i, inst)) => {
                            *other = Some(inst.loc.clone());
                            return;
                        }
                        Some(_) => {}
                    }
                }
                search(c, tag, other);
            }
        }
        let (mut tag, mut other) = (None, None);
        search(self, &mut tag, &mut other);
        (tag, other)
    }
}
