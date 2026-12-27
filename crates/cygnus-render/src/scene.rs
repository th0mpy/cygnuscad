//! Turns geometry into the triangles and steps that draw it.

use crate::scheme::Scheme;
use cygnus_core::color::{Color, UNSET};
use cygnus_core::math::{multiply, Matrix4, IDENTITY};
use cygnus_core::node::NodeRef;
use cygnus_geometry::csg::{Leaf, Object, Preview, Product};
use cygnus_geometry::mesh::Mesh;
use cygnus_geometry::polygon::Polygon;
use cygnus_geometry::vector::{apply, cross, dot, mirrors, normalized, sub, Bounds, V3};
use cygnus_geometry::{Geometry, Logged};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

const HIGHLIGHT: Color = [1.0, 81.0 / 255.0, 81.0 / 255.0, 128.0 / 255.0];
const BACKGROUND: Color = [180.0 / 255.0, 180.0 / 255.0, 180.0 / 255.0, 128.0 / 255.0];
/// For faces that are seen from the wrong side.
const REVERSED: Color = [1.0, 0.0, 1.0, 1.0];

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    pub color: [u8; 4],
    /// Zero for the corners on a side that is an edge of the face, and whether
    /// light has an effect.
    pub sides: [u8; 4],
}

/// Which faces are left out.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Cull {
    Nothing,
    Front,
    Back,
}

/// How the depth must compare with what is already there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Depth {
    Less,
    LessEqual,
    Equal,
}

/// How the cut faces are drawn. They are the back of what is taken away.
pub const CAP: Style = Style { cull: Cull::Front, depth: Depth::Equal, write: true };
/// Flat and unlike any part of the usual schemes.
pub const CUT: Color = [0.85, 0.39, 0.2, 1.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Style {
    pub cull: Cull,
    pub depth: Depth,
    pub write: bool,
}

#[derive(Clone, Debug)]
pub enum Step {
    Draw(Range<u32>, Style),
    /// Fills in the depth of a product. The first shapes are intersected, the
    /// rest subtracted.
    Product { shapes: Vec<Range<u32>>, positive: u32, bounds: Bounds },
    /// Shows where the product before it is cut open.
    Cap,
}

/// Takes away what is on one side of a plane, to look inside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    /// From 0
    pub axis: usize,
    pub at: f64,
    /// Whether the part with the larger numbers stays.
    pub upper: bool,
}

#[derive(Default)]
pub struct Scene {
    pub vertices: Vec<Vertex>,
    pub steps: Vec<Step>,
    /// Outlines drawn over everything else.
    pub outlines: Vec<[V3; 2]>,
    pub bounds: Bounds,
    /// All faces, if they belong together as those of finished geometry do.
    pub whole: Option<Range<u32>>,
    /// Which part of the vertices belongs to which of the `nodes`.
    pub owners: Vec<(Range<u32>, usize)>,
    /// Different for every scene.
    pub number: u64,
}

/// What to show.
pub enum Content<'a> {
    /// Finished geometry.
    Rendered(&'a Geometry),
    /// Products, with subtracted shapes cut out while drawing.
    Preview(&'a Preview),
    /// All shapes, with those to subtract in another colour.
    ThrownTogether(&'a Preview),
}

/// Fills in the parts of a colour that are not set.
fn complete(color: Color, default: Color) -> Color {
    let rgb = if color[..3].iter().all(|x| *x >= 0.0) { color } else { default };
    [rgb[0], rgb[1], rgb[2], if color[3] >= 0.0 { color[3] } else { default[3] }]
}

fn is_set(color: Color) -> bool {
    color.iter().all(|x| *x >= 0.0)
}

fn bytes(color: Color) -> [u8; 4] {
    color.map(|x| (x.clamp(0.0, 1.0) * 255.0).round() as u8)
}

impl Scene {
    pub fn new(content: &Content, scheme: &Scheme) -> Logged<Scene> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut s = Scene { number: NEXT.fetch_add(1, Ordering::Relaxed), ..Default::default() };
        match content {
            Content::Rendered(g) => {
                s.bounds = g.bounds();
                let mut parts = Vec::new();
                s.rendered(g, scheme, &mut parts)?;
                s.transparent(&parts, scheme);
                s.whole = (!parts.is_empty()).then_some(0..s.vertices.len() as u32);
            }
            Content::Preview(p) => {
                s.bounds = p.bounds(false);
                s.products(&p.products, scheme, None);
                s.products(&p.backgrounds, scheme, Some(BACKGROUND));
                s.products(&p.highlights, scheme, Some(HIGHLIGHT));
            }
            Content::ThrownTogether(p) => {
                s.bounds = p.bounds(true);
                s.shapes(&p.products, scheme, None);
                s.shapes(&p.backgrounds, scheme, Some(BACKGROUND));
                s.shapes(&p.highlights, scheme, Some(HIGHLIGHT));
            }
        }
        if let Content::Preview(p) | Content::ThrownTogether(p) = content {
            let nodes = Scene::nodes(p);
            let places: HashMap<_, _> = nodes.iter().enumerate().map(|(i, n)| (address(n), i)).collect();
            s.owners.iter_mut().for_each(|o| o.1 = places[&o.1]);
        }
        Ok(s)
    }

    /// The objects of a preview, in the order `owners` refers to.
    pub fn nodes(preview: &Preview) -> Vec<NodeRef> {
        let mut nodes: Vec<NodeRef> = Vec::new();
        let mut seen = HashSet::new();
        for p in [&preview.products, &preview.backgrounds, &preview.highlights].into_iter().flatten() {
            for o in p.intersections.iter().chain(&p.subtractions) {
                nodes.extend(o.leaf.node.clone().filter(|n| seen.insert(address(n))));
            }
        }
        nodes
    }

    /// Adds a leaf and remembers what it was made from.
    fn leaf(&mut self, leaf: &Leaf, m: &Matrix4, color: Color, force: bool) -> Range<u32> {
        let range = self.mesh(&leaf.mesh, m, color, force, |_| true);
        self.owners.extend(leaf.node.as_ref().map(|n| (range.clone(), address(n))));
        range
    }

    /// What to show, if there is anything.
    pub fn corners(&self) -> Option<[V3; 2]> {
        (!self.bounds.is_empty()).then_some([self.bounds.min, self.bounds.max])
    }

    /// The steps when a part is taken away. What was simply drawn becomes a
    /// product then.
    pub fn cut_steps(&self) -> Vec<Step> {
        let equal = |s: &Style| Style { depth: Depth::Equal, write: true, ..*s };
        let product = |range: &Range<u32>| Step::Product { shapes: vec![range.clone()], positive: 1, bounds: self.bounds };
        if let Some(whole) = &self.whole {
            let style = Style { cull: Cull::Nothing, depth: Depth::Equal, write: true };
            return vec![product(whole), Step::Cap, Step::Draw(whole.clone(), style)];
        }
        let mut out = Vec::new();
        for step in &self.steps {
            match step {
                // Flat shapes that are not lit have no inside.
                Step::Draw(r, s) if s.depth != Depth::Equal && self.vertices[r.start as usize].sides[3] != 0 => {
                    out.extend([product(r), Step::Cap, Step::Draw(r.clone(), equal(s))]);
                }
                Step::Product { .. } => out.extend([step.clone(), Step::Cap]),
                _ => out.push(step.clone()),
            }
        }
        out
    }

    /// The box that is taken away.
    pub fn cut_box(&self, cut: &Cut) -> Vec<Vertex> {
        let Some([mut min, mut max]) = self.corners() else { return Vec::new() };
        let more = (0..3).map(|i| max[i] - min[i]).fold(0.0, f64::max) * 0.01 + 0.01;
        for i in 0..3 {
            (min[i], max[i]) = (min[i] - more, max[i] + more);
        }
        // A hair into what is kept. Otherwise a side that lies exactly here would shine through.
        let hair = (more - 0.01) * 0.01;
        let at = (cut.at + if cut.upper { hair } else { -hair }).clamp(min[cut.axis], max[cut.axis]);
        if cut.upper { max[cut.axis] = at } else { min[cut.axis] = at }
        let mut s = Scene::default();
        for axis in 0..3 {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            for (end, outwards) in [(max, true), (min, false)] {
                let corner = |a: bool, b: bool| {
                    let mut p = [0.0; 3];
                    p[axis] = end[axis];
                    p[u] = if a { max[u] } else { min[u] };
                    p[v] = if b { max[v] } else { min[v] };
                    p
                };
                let [a, b, c, d] = [corner(false, false), corner(true, false), corner(true, true), corner(false, true)];
                s.triangle([a, b, c], CUT, [[1; 3]; 3], false, !outwards);
                s.triangle([a, c, d], CUT, [[1; 3]; 3], false, !outwards);
            }
        }
        s.vertices
    }

    /// Which object has the surface closest to a point.
    pub fn owner_at(&self, at: V3) -> Option<usize> {
        let distance = |t: &[Vertex]| to_triangle(at, [0, 1, 2].map(|i| t[i].position.map(f64::from)));
        let all = self.owners.iter().flat_map(|(range, owner)| {
            let part = &self.vertices[range.start as usize..range.end as usize];
            part.chunks_exact(3).map(move |t| (distance(t), *owner))
        });
        all.min_by(|a, b| a.0.total_cmp(&b.0)).map(|x| x.1)
    }

    fn triangle(&mut self, points: [V3; 3], color: Color, sides: [[u8; 3]; 3], lit: bool, mirrored: bool) {
        let [a, b, c] = points;
        let normal = normalized(cross(sub(b, a), sub(c, a))).map(|x| x as f32);
        for i in if mirrored { [0, 2, 1] } else { [0, 1, 2] } {
            let [x, y, z] = sides[i].map(|s| s * 255);
            self.vertices.push(Vertex {
                position: points[i].map(|x| x as f32),
                normal,
                color: bytes(color),
                sides: [x, y, z, lit as u8 * 255],
            });
        }
    }

    /// Adds the faces of a mesh whose colour is wanted. Faces without a colour
    /// of their own get `color`, or all of them if it is forced.
    fn mesh(&mut self, mesh: &Mesh, m: &Matrix4, color: Color, force: bool, want: fn(f32) -> bool) -> Range<u32> {
        let start = self.vertices.len() as u32;
        let mirrored = mirrors(m);
        for (i, face) in mesh.faces.iter().enumerate() {
            let own = mesh.color_of(i).filter(|c| !force && is_set(*c));
            let color = own.unwrap_or(color);
            if !want(color[3]) {
                continue;
            }
            let at = |i: usize| apply(m, mesh.vertices[face[i] as usize]);
            // A number is zero all along an edge, and one where there is none.
            let sides = |hidden: [u8; 3]| -> [[u8; 3]; 3] {
                std::array::from_fn(|corner| std::array::from_fn(|side| (corner == side) as u8 | hidden[side]))
            };
            match face.len() {
                0..=2 => {}
                3 => self.triangle([at(0), at(1), at(2)], color, sides([0, 0, 0]), true, mirrored),
                4 => {
                    self.triangle([at(0), at(1), at(3)], color, sides([1, 0, 0]), true, mirrored);
                    self.triangle([at(2), at(3), at(1)], color, sides([1, 0, 0]), true, mirrored);
                }
                n => {
                    let mut center = [0.0; 3];
                    for v in face {
                        (0..3).for_each(|j| center[j] += mesh.vertices[*v as usize][j] / n as f64);
                    }
                    let center = apply(m, center);
                    for i in 0..n {
                        self.triangle([center, at(i), at((i + 1) % n)], color, sides([0, 1, 1]), true, mirrored);
                    }
                }
            }
        }
        start..self.vertices.len() as u32
    }

    fn draw(&mut self, range: Range<u32>, cull: Cull, depth: Depth, write: bool) {
        if !range.is_empty() {
            self.steps.push(Step::Draw(range, Style { cull, depth, write }));
        }
    }

    fn rendered(&mut self, g: &Geometry, scheme: &Scheme, parts: &mut Vec<Rc<Mesh>>) -> Logged<()> {
        match g {
            Geometry::List(l) => l.iter().try_for_each(|g| self.rendered(g, scheme, parts))?,
            Geometry::Polygon(p) => self.polygon(p, scheme),
            Geometry::Mesh(_) | Geometry::Solid(_) => {
                let mesh = Rc::new(g.to_mesh().tessellated()?);
                let faces = self.mesh(&mesh, &IDENTITY, default_color(&mesh, scheme), false, |a| a >= 1.0);
                self.draw(faces, Cull::Nothing, Depth::Less, true);
                parts.push(mesh);
            }
        }
        Ok(())
    }

    fn polygon(&mut self, p: &Polygon, scheme: &Scheme) {
        let start = self.vertices.len() as u32;
        let points: Vec<V3> = p.points().map(|p| [p[0], p[1], 0.0]).collect();
        for t in p.triangulate() {
            self.triangle(t.map(|i| points[i as usize]), scheme.face_2d, [[1; 3]; 3], false, false);
        }
        self.draw(start..self.vertices.len() as u32, Cull::Nothing, Depth::Less, true);
        for o in &p.outlines {
            let at = |i: usize| [o.points[i][0], o.points[i][1], 0.0];
            self.outlines.extend((0..o.points.len()).map(|i| [at(i), at((i + 1) % o.points.len())]));
        }
    }

    /// Drawn last, what is behind before what is in front.
    fn transparent(&mut self, parts: &[Rc<Mesh>], scheme: &Scheme) {
        let start = self.vertices.len() as u32;
        for mesh in parts {
            self.mesh(mesh, &IDENTITY, default_color(mesh, scheme), false, |a| a > 0.0 && a < 1.0);
        }
        let faces = start..self.vertices.len() as u32;
        self.draw(faces.clone(), Cull::Front, Depth::Less, false);
        self.draw(faces, Cull::Back, Depth::Less, false);
    }

    fn products(&mut self, products: &[Product], scheme: &Scheme, mark: Option<Color>) {
        for p in products {
            let first = !self.steps.iter().any(|s| matches!(s, Step::Draw(..)));
            let mut depth = if first { Depth::Less } else { Depth::LessEqual };
            let marked = |leaf: &Leaf, default: Color| match mark {
                Some(HIGHLIGHT) => HIGHLIGHT,
                Some(mark) => complete(leaf.color, mark),
                None => complete(leaf.color, default),
            };
            let mut shapes = Vec::new();
            let mut colors = Vec::new();
            for Object { leaf, .. } in &p.intersections {
                let color = marked(leaf, scheme.face);
                let force = mark.is_some() || is_set(leaf.color);
                shapes.push(self.leaf(leaf, &leaf.matrix, color, force));
                colors.push(color);
            }
            for Object { leaf, .. } in &p.subtractions {
                let color = marked(leaf, scheme.cutout);
                shapes.push(self.leaf(leaf, &taller(leaf), color, true));
            }
            if shapes.len() > 1 {
                let positive = p.intersections.len() as u32;
                self.steps.push(Step::Product { shapes: shapes.clone(), positive, bounds: p.bounds(false) });
                depth = Depth::Equal;
            }
            for (i, faces) in shapes.into_iter().enumerate() {
                match colors.get(i) {
                    Some(c) if c[3] == 1.0 => self.draw(faces, Cull::Nothing, depth, true),
                    Some(_) => {
                        self.draw(faces.clone(), Cull::Front, depth, true);
                        self.draw(faces, Cull::Back, depth, true);
                    }
                    None => self.draw(faces, Cull::Front, depth, true),
                }
            }
        }
    }

    fn shapes(&mut self, products: &[Product], scheme: &Scheme, mark: Option<Color>) {
        let mut seen = HashSet::new();
        let all = products.iter().flat_map(|p| {
            let subtracted = p.subtractions.iter().map(|o| (o, true));
            p.intersections.iter().map(|o| (o, false)).chain(subtracted)
        });
        for (Object { leaf, highlight }, subtracted) in all {
            if !seen.insert(Rc::as_ptr(leaf)) {
                continue;
            }
            let highlight = *highlight || mark == Some(HIGHLIGHT);
            let default = if subtracted { scheme.cutout } else { scheme.face };
            let color = match mark {
                _ if highlight => HIGHLIGHT,
                Some(mark) => complete(leaf.color, mark),
                None => complete(leaf.color, default),
            };
            let force = mark.is_some() || subtracted || is_set(leaf.color);
            if mark.is_some() {
                let faces = self.leaf(leaf, &leaf.matrix, color, force);
                self.draw(faces, Cull::Nothing, Depth::LessEqual, true);
                continue;
            }
            let matrix = if subtracted { taller(leaf) } else { leaf.matrix };
            let faces = self.leaf(leaf, &matrix, color, force);
            self.draw(faces, Cull::Back, Depth::LessEqual, true);
            let mut reversed = REVERSED;
            reversed[3] = color[3];
            let color = complete(leaf.color, reversed);
            let faces = self.leaf(leaf, &leaf.matrix, color, true);
            self.draw(faces, Cull::Front, Depth::LessEqual, true);
        }
    }
}

/// Only compared with others, so a number is enough.
fn address(node: &NodeRef) -> usize {
    Rc::as_ptr(node) as usize
}

/// The square of the distance from a point.
fn to_triangle(p: V3, [a, b, c]: [V3; 3]) -> f64 {
    let normal = cross(sub(b, a), sub(c, a));
    let area = dot(normal, normal);
    let edge = |a: V3, b: V3| {
        let (d, v) = (sub(b, a), sub(p, a));
        let t = if dot(d, d) > 0.0 { (dot(v, d) / dot(d, d)).clamp(0.0, 1.0) } else { 0.0 };
        let away = sub(v, d.map(|x| x * t));
        dot(away, away)
    };
    let inside = |a: V3, b: V3| dot(cross(sub(b, a), sub(p, a)), normal) >= 0.0;
    if area > 0.0 && inside(a, b) && inside(b, c) && inside(c, a) {
        dot(sub(p, a), normal).powi(2) / area
    } else {
        edge(a, b).min(edge(b, c)).min(edge(c, a))
    }
}

fn default_color(mesh: &Mesh, scheme: &Scheme) -> Color {
    complete(mesh.colors.first().copied().unwrap_or(UNSET), scheme.face)
}

/// Flat shapes to subtract stick out a little, so that nothing remains on top.
fn taller(leaf: &Leaf) -> Matrix4 {
    if !leaf.flat {
        return leaf.matrix;
    }
    let mut m = IDENTITY;
    m[2][2] = 1.1;
    multiply(&leaf.matrix, &m)
}
