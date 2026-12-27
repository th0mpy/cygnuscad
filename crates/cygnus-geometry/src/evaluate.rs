//! Walks the object tree and builds the geometry of every node.

use crate::clip::{self, ClipType, JoinType};
use crate::polygon::{determinant, Polygon};
use crate::solid::{OpType, Solid};
use crate::vector::{add, dot, Bounds, V3};
use crate::mesh::Mesh;
use crate::{extrude, import, roof, shapes, surface, text, Geometry, Logged};
use cygnus_core::cat;
use cygnus_core::color::{Color, UNSET};
use cygnus_core::curve::GRID_FINE;
use cygnus_core::diag::{self, log_plain, Group};
use cygnus_core::features::Feature;
use cygnus_core::math::{cos, Matrix4};
use cygnus_core::node::{Join, Kind, Node, NodeRef};
use cygnus_core::progress;
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

#[derive(Clone, Copy, PartialEq)]
enum Op {
    Union,
    Intersection,
    Difference,
    Minkowski,
    Hull,
    Fill,
}

/// What boolean operations are like.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Manifold,
    /// Shapes are computed in the same way, but results are treated as the
    /// original does with the CGAL library: they have no colors.
    Cgal,
}

thread_local!(static BACKEND: Cell<Backend> = const { Cell::new(Backend::Manifold) });

pub fn backend() -> Backend {
    BACKEND.with(Cell::get)
}

pub fn set_backend(b: Backend) {
    if BACKEND.with(|c| c.replace(b)) != b {
        forget_results();
    }
}

/// A child and what became of it.
struct Item {
    node: NodeRef,
    geometry: Option<Geometry>,
}

impl Item {
    fn is_background(&self) -> bool {
        self.node.inst.as_ref().is_some_and(|i| i.background)
    }

    fn is_empty(&self) -> bool {
        self.geometry.as_ref().is_none_or(Geometry::is_empty)
    }
}

pub struct Evaluator<'a> {
    /// Messages show paths relative to this.
    document: &'a str,
    /// Nodes with equal numbers give equal results.
    ids: HashMap<*const Node, u32>,
    /// How many different nodes there are, and how many are done.
    total: usize,
    finished: usize,
    results: Results,
}

/// What is known about nodes, by what they do and their children.
#[derive(Default)]
struct Results {
    numbers: HashMap<(String, Vec<u32>), u32>,
    next: u32,
    done: HashMap<u32, Option<Geometry>>,
}

struct Kept {
    /// How much memory the results of each kind may take, in bytes.
    limit: usize,
    results: Results,
}

thread_local!(static KEPT: RefCell<Option<Kept>> = const { RefCell::new(None) });

/// Keeps results for later runs on this thread.
pub fn keep_results(limit: usize) {
    KEPT.with(|k| match &mut *k.borrow_mut() {
        Some(k) => k.limit = limit,
        k => *k = Some(Kept { limit, results: Results::default() }),
    });
}

pub fn forget_results() {
    KEPT.with(|k| k.borrow_mut().iter_mut().for_each(|k| k.results = Results::default()));
}

/// How many results are kept, and how many bytes they take by the original's count.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cache {
    pub entries: usize,
    pub bytes: usize,
    pub limit: usize,
}

/// Shapes as they were made, and results of boolean operations.
pub fn kept_results() -> [Cache; 2] {
    KEPT.with(|k| k.borrow().as_ref().map_or_else(Default::default, |k| {
        k.results.counts().map(|c| Cache { limit: k.limit, ..c })
    }))
}

fn size(g: &Geometry) -> usize {
    match g {
        Geometry::List(l) => l.iter().map(size).sum(),
        Geometry::Polygon(p) => 48 + p.outlines.len() * 32 + p.points().count() * 16,
        // The original counts every corner three times.
        Geometry::Mesh(m) => 184 + m.vertices.len() * 72 + m.faces.iter().map(|f| f.len() * 4).sum::<usize>(),
        Geometry::Solid(s) => s.counts().0 * 250,
    }
}

/// Which of the two caches of the original a result is in.
fn kind(g: &Option<Geometry>) -> usize {
    usize::from(matches!(g, Some(Geometry::Solid(_))))
}

impl Results {
    fn counts(&self) -> [Cache; 2] {
        let mut counts = [Cache::default(); 2];
        for g in self.done.values() {
            let c = &mut counts[kind(g)];
            c.entries += 1;
            c.bytes += g.as_ref().map_or(0, size);
        }
        counts
    }

    /// Removes the oldest results until the others fit.
    fn shrink(&mut self, limit: usize) {
        let mut bytes = self.counts().map(|c| c.bytes);
        let mut ids: Vec<u32> = self.done.keys().copied().collect();
        ids.sort_unstable();
        for id in ids {
            if bytes.iter().all(|b| *b <= limit) {
                break;
            }
            let g = &self.done[&id];
            let (kind, size) = (kind(g), g.as_ref().map_or(0, size));
            if bytes[kind] > limit && size > 0 {
                bytes[kind] -= size;
                self.done.remove(&id);
            }
        }
    }
}

/// Changes whenever the file does.
fn stamp(kind: &Kind) -> String {
    let file = match kind {
        Kind::Import(i) => &i.file,
        Kind::Surface { file, .. } => file,
        _ => return String::new(),
    };
    std::fs::metadata(file).map(|m| format!("{:?}{}", m.modified().ok(), m.len())).unwrap_or_default()
}

/// Results stay as long as there is room.
impl Drop for Evaluator<'_> {
    fn drop(&mut self) {
        let mut results = std::mem::take(&mut self.results);
        KEPT.with(|k| {
            let Some(kept) = &mut *k.borrow_mut() else { return };
            results.shrink(kept.limit);
            kept.results = results;
        });
    }
}

/// The geometry of a whole tree, or nothing if it has none.
pub fn evaluate(root: &NodeRef, document: &str) -> Logged<Option<Geometry>> {
    let mut e = Evaluator::new(root, document);
    match root.kind {
        Kind::List => e.loose(root),
        Kind::Root if Feature::LazyUnion.enabled() => e.loose(root),
        _ => e.node(root),
    }
}

impl<'a> Evaluator<'a> {
    pub fn new(root: &NodeRef, document: &'a str) -> Self {
        let kept = KEPT.with(|k| k.borrow_mut().as_mut().map(|k| std::mem::take(&mut k.results)));
        let mut e = Evaluator { document, ids: HashMap::new(), total: 0, finished: 0, results: kept.unwrap_or_default() };
        e.number(root);
        let different: HashSet<u32> = e.ids.values().copied().collect();
        e.total = different.iter().filter(|id| !e.results.done.contains_key(id)).count();
        e
    }

    fn number(&mut self, node: &NodeRef) -> u32 {
        let children = node.children.iter().map(|c| self.number(c)).collect();
        let background = node.inst.as_ref().is_some_and(|i| i.background);
        let key = (format!("{background}{}{:?}", stamp(&node.kind), node.kind), children);
        let r = &mut self.results;
        let id = *r.numbers.entry(key).or_insert(r.next);
        r.next = r.next.max(id + 1);
        self.ids.insert(Rc::as_ptr(node), id);
        id
    }

    fn warn(&self, node: &Node, text: &str) -> Logged<()> {
        self.log(Group::Warning, node, text)
    }

    fn log(&self, group: Group, node: &Node, text: &str) -> Logged<()> {
        match &node.inst {
            Some(i) => diag::log(group, &i.loc, self.document, cat!(text)),
            None => log_plain(group, cat!(text)),
        }
    }

    fn children(&mut self, node: &Node) -> Logged<Vec<Item>> {
        let mut items = Vec::new();
        for c in &node.children {
            if !matches!(c.kind, Kind::List) {
                items.push(Item { node: c.clone(), geometry: self.node(c)? });
            } else if !c.inst.as_ref().is_some_and(|i| i.background) {
                let inner = self.children(c)?;
                let n = self.same_dimension(&inner)?.1;
                items.extend(inner.into_iter().take(n));
            }
        }
        Ok(items)
    }

    /// The dimension of the first object, and how many objects come before one
    /// that does not fit.
    fn same_dimension(&self, items: &[Item]) -> Logged<(u32, usize)> {
        let mut dimension = 0;
        for (i, item) in items.iter().enumerate().filter(|(_, i)| !i.is_background()) {
            let Some(g) = &item.geometry else { continue };
            if dimension == 0 {
                dimension = g.dimension();
            } else if dimension != g.dimension() && !g.is_empty() {
                self.warn(&item.node, "Mixing 2D and 3D objects is not supported")?;
                return Ok((dimension, i));
            }
        }
        Ok((dimension, items.len()))
    }

    /// Top-level objects without joining them.
    fn loose(&mut self, node: &Node) -> Logged<Option<Geometry>> {
        let items = self.children(node)?;
        let n = self.same_dimension(&items)?.1;
        let kept = items.into_iter().take(n).filter(|i| !i.is_background() && !i.is_empty());
        let mut list: Vec<Geometry> = kept.filter_map(|i| i.geometry).collect();
        Ok(if list.len() > 1 { Some(Geometry::List(Rc::new(list))) } else { list.pop() })
    }

    /// The geometry of one node of the tree.
    pub fn node(&mut self, node: &NodeRef) -> Logged<Option<Geometry>> {
        let id = self.ids[&Rc::as_ptr(node)];
        if let Some(known) = self.results.done.get(&id) {
            return Ok(known.clone());
        }
        progress::step(self.finished, self.total)?;
        let geometry = self.build(node)?;
        self.finished += 1;
        self.results.done.insert(id, geometry.clone());
        Ok(geometry)
    }

    fn build(&mut self, node: &Node) -> Logged<Option<Geometry>> {
        let leaf = match &node.kind {
            Kind::Cube { size, center } => shapes::cube(*size, *center).into(),
            Kind::Sphere { curve, r, octa } => shapes::sphere(curve, *r, *octa).into(),
            Kind::Cylinder { curve, h, r1, r2, center } => shapes::cylinder(curve, *h, *r1, *r2, *center).into(),
            Kind::Polyhedron { points, faces, convexity } => shapes::polyhedron(points, faces, *convexity).into(),
            Kind::Square { size, center } => shapes::square(*size, *center).into(),
            Kind::Circle { curve, r } => shapes::circle(curve, *r).into(),
            Kind::Polygon { points, paths, convexity } => shapes::polygon(points, paths, *convexity).into(),
            Kind::Surface { file, center, invert, convexity } => {
                surface::surface(file, *center, *invert, *convexity)?.into()
            }
            Kind::Import(i) => {
                let line = node.inst.as_ref().map(|i| i.loc.clone());
                import::import(i, &line.unwrap_or_else(cygnus_core::location::Location::none))?
            }
            Kind::Text(t) => text::outlines(t)?.into(),
            _ => return self.operation(node),
        };
        Ok(Some(match leaf {
            Geometry::Polygon(p) if !p.sanitized => clip::sanitize(&p).into(),
            g => g,
        }))
    }

    fn operation(&mut self, node: &Node) -> Logged<Option<Geometry>> {
        let items = self.children(node)?;
        match &node.kind {
            Kind::Difference => self.apply(items, Op::Difference),
            Kind::Intersection => self.apply(items, Op::Intersection),
            Kind::Hull => self.apply(items, Op::Hull),
            Kind::Fill => self.apply(items, Op::Fill),
            Kind::Transform(_, m) => self.transform(node, items, m),
            Kind::Color(c) => self.color(items, *c),
            Kind::Render { convexity } => self.with_convexity(items, Op::Union, *convexity),
            Kind::Minkowski { convexity } => self.with_convexity(items, Op::Minkowski, *convexity),
            Kind::Resize { size, auto, convexity } => {
                let mut g = self.with_convexity(items, Op::Union, *convexity)?;
                if let Some(g) = &mut g {
                    g.resize(*size, *auto)?;
                }
                Ok(g)
            }
            Kind::Offset { delta, join, curve } => {
                let Some(p) = self.apply_2d(items, Op::Union)? else { return Ok(None) };
                let n = curve.circle(delta.abs()) as f64;
                let tolerance = delta.abs() * (1.0 - cos(180.0 / n));
                let join = match join {
                    Join::Round => JoinType::Round,
                    Join::Miter => JoinType::Miter,
                    Join::Square => JoinType::Square,
                };
                Ok(Some(clip::offset(&p, *delta, join, 1_000_000.0, tolerance).into()))
            }
            Kind::LinearExtrude(e) => {
                let p = self.apply_2d(items, Op::Union)?;
                Ok(p.map(|p| extrude::linear(e, &p).into()))
            }
            Kind::RotateExtrude { angle, start, convexity, curve } => {
                let Some(p) = self.apply_2d(items, Op::Union)? else { return Ok(None) };
                Ok(extrude::rotate(&p, *angle, *start, *convexity, curve)?.map(Into::into))
            }
            Kind::Projection { cut, .. } => {
                let Some(g) = self.apply_3d(items, Op::Union)? else {
                    return Ok((!cut).then(|| Polygon::default().into()));
                };
                let solid = match &g {
                    Geometry::Solid(s) => Some((**s).clone()),
                    g => Solid::try_from_mesh(&g.to_mesh())?,
                };
                Ok(match solid {
                    Some(s) => Some(clip::sanitize(&s.section(*cut)).into()),
                    None if *cut => None,
                    None => Some(clip::shadow(&g.to_mesh()).into()),
                })
            }
            Kind::Roof { straight, curve, convexity } => {
                let Some(p) = self.apply_2d(items, Op::Union)? else { return Ok(None) };
                let made = if *straight { roof::straight(&p) } else { roof::voronoi(&p, curve) };
                let mut mesh = match made {
                    Ok(m) => m,
                    Err(e) => {
                        self.log(Group::Error, node, &format!("Skeleton computation error. {e}"))?;
                        Mesh::default()
                    }
                };
                mesh.convexity = *convexity;
                Ok(Some(mesh.into()))
            }
            _ => self.apply(items, Op::Union),
        }
    }

    fn with_convexity(&mut self, items: Vec<Item>, op: Op, convexity: i32) -> Logged<Option<Geometry>> {
        let mut g = self.apply(items, op)?;
        if let Some(g) = &mut g {
            g.set_convexity(convexity);
        }
        Ok(g)
    }

    fn color(&mut self, items: Vec<Item>, color: Color) -> Logged<Option<Geometry>> {
        let mut g = self.apply(items, Op::Union)?;
        if let Some(g) = g.as_mut().filter(|_| color != UNSET) {
            if backend() == Backend::Cgal && matches!(g, Geometry::Solid(_)) {
                return Ok(Some(g.clone()));
            }
            g.set_color(color);
        }
        Ok(g)
    }

    fn transform(&mut self, node: &Node, items: Vec<Item>, m: &Matrix4) -> Logged<Option<Geometry>> {
        if m.iter().flatten().any(|x| !x.is_finite()) {
            self.warn(node, "Transformation matrix contains Not-a-Number and/or Infinity - removing object.")?;
            return Ok(None);
        }
        let mut g = self.apply(items, Op::Union)?;
        match &mut g {
            Some(Geometry::Polygon(p)) => {
                let flat = [[m[0][0], m[0][1], m[0][3]], [m[1][0], m[1][1], m[1][3]]];
                let p = Rc::make_mut(p);
                p.transform(&flat)?;
                if p.sanitized && determinant(&flat) <= 0.0 {
                    *p = clip::sanitize(p);
                }
            }
            Some(g) => g.transform(m),
            None => {}
        }
        Ok(g)
    }

    fn apply(&mut self, items: Vec<Item>, op: Op) -> Logged<Option<Geometry>> {
        match self.same_dimension(&items)?.0 {
            2 => Ok(self.apply_2d(items, op)?.map(Geometry::Polygon)),
            3 => self.apply_3d(items, op),
            _ => Ok(None),
        }
    }

    fn apply_2d(&mut self, items: Vec<Item>, op: Op) -> Logged<Option<Rc<Polygon>>> {
        let mut polygons = Vec::new();
        for item in items.into_iter().filter(|i| !i.is_background()) {
            polygons.push(match item.geometry {
                Some(Geometry::Polygon(p)) if !p.outlines.is_empty() => Some(p),
                Some(g) if g.dimension() == 3 => {
                    self.warn(&item.node, "Ignoring 3D child object for 2D operation")?;
                    None
                }
                _ => None,
            });
        }
        let clip_type = match op {
            Op::Minkowski => return Ok(clip::minkowski(&polygons).map(Rc::new)),
            Op::Hull => return Ok(Some(Rc::new(hull_2d(&polygons)))),
            Op::Fill => {
                let merged = clip::combine(&polygons, ClipType::Union);
                let outer = merged.outlines.into_iter().filter(|o| o.positive);
                let outer: Vec<_> = outer.map(|o| Some(Rc::new(Polygon::simple(o.points)))).collect();
                return Ok(Some(Rc::new(clip::combine(&outer, ClipType::Union))));
            }
            Op::Union => ClipType::Union,
            Op::Intersection => ClipType::Intersection,
            Op::Difference => ClipType::Difference,
        };
        if polygons.len() <= 1 {
            return Ok(polygons.pop().flatten());
        }
        Ok(Some(Rc::new(clip::combine(&polygons, clip_type))))
    }

    fn apply_3d(&mut self, items: Vec<Item>, op: Op) -> Logged<Option<Geometry>> {
        let mut items: Vec<Item> = items.into_iter().filter(|i| !i.is_background()).collect();
        for item in &mut items {
            if item.geometry.as_ref().is_some_and(|g| g.dimension() == 2) {
                self.warn(&item.node, "Ignoring 2D child object for 3D operation")?;
                item.geometry = None;
            }
        }
        match op {
            Op::Hull => return Ok(hull_3d(&items).map(convex)),
            Op::Fill => {
                for item in &items {
                    self.warn(&item.node, "fill() not yet implemented for 3D")?;
                }
            }
            _ => {}
        }
        if items.len() > 1 && matches!(op, Op::Union | Op::Minkowski) {
            items.retain(|i| !i.is_empty());
        }
        if items.len() <= 1 {
            return Ok(items.pop().and_then(|i| i.geometry));
        }
        if op == Op::Minkowski {
            return minkowski(items);
        }
        let mut solids = Vec::new();
        for item in items {
            let solid = item.geometry.as_ref().map(to_solid).transpose()?;
            match solid.filter(|s| !s.is_empty()) {
                Some(s) => solids.push(s),
                None if op == Op::Intersection => return Ok(None),
                None if op == Op::Difference && solids.is_empty() => return Ok(None),
                None => {}
            }
        }
        let op = match op {
            Op::Intersection => OpType::Intersect,
            Op::Difference => OpType::Subtract,
            Op::Union => OpType::Add,
            _ => {
                for _ in 1..solids.len() {
                    log_plain(Group::Error, cat!("Unsupported CGAL operator: 5"))?;
                }
                solids.truncate(1);
                OpType::Add
            }
        };
        Ok(match backend() {
            Backend::Manifold => Solid::combine(solids, op),
            Backend::Cgal => Solid::combine_marked(solids, op),
        }.map(Into::into))
    }
}

/// A form that boolean operations work on.
pub fn to_solid(g: &Geometry) -> Logged<Solid> {
    let mut solid = match g {
        Geometry::Solid(s) => (**s).clone(),
        g if backend() == Backend::Cgal => Solid::from_closed_mesh(&g.to_mesh(), &on_grid(&g.to_mesh())?)?,
        g => Solid::from_mesh(&g.to_mesh())?,
    };
    if backend() == Backend::Cgal {
        solid.forget_colors();
    }
    Ok(solid)
}

/// The original gives CGAL vertices on a grid, which it makes finer if that spoils a face.
fn on_grid(mesh: &Mesh) -> Logged<Mesh> {
    let mut resolution = GRID_FINE;
    for refined in 0.. {
        let mut m = mesh.clone();
        let spoiled = m.quantize(resolution);
        if spoiled == 0 {
            return Ok(m);
        }
        if refined == 3 {
            log_plain(Group::Warning, cat!(
                "Vertex quantization inverted or collapsed ", spoiled, " faces; CGAL operations may fail."
            ))?;
            return Ok(m);
        }
        resolution /= 16.0;
    }
    Ok(mesh.clone())
}

/// A hull. For CGAL it is a mesh like any other, not a result of an operation.
fn convex(s: Solid) -> Geometry {
    if backend() == Backend::Cgal { s.to_mesh().without_colors().into() } else { s.into() }
}

fn hull_2d(polygons: &[Option<Rc<Polygon>>]) -> Polygon {
    let mut points: Vec<_> = polygons.iter().flatten().flat_map(|p| p.points()).collect();
    if points.is_empty() {
        return Polygon::default();
    }
    points.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    points.dedup();
    let left = |a: [f64; 2], b: [f64; 2], c: [f64; 2]| {
        (b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0]) > 0.0
    };
    // The lower side from left to right, then the upper side back.
    let half = |points: &mut dyn Iterator<Item = [f64; 2]>| {
        let mut side: Vec<[f64; 2]> = Vec::new();
        for p in points {
            while side.len() >= 2 && !left(side[side.len() - 2], side[side.len() - 1], p) {
                side.pop();
            }
            side.push(p);
        }
        side
    };
    let mut hull = half(&mut points.iter().copied());
    let upper = half(&mut points.iter().rev().copied());
    if points.len() > 1 {
        hull.pop();
        hull.extend(&upper[..upper.len() - 1]);
    }
    Polygon::simple(hull)
}

fn hull_3d(items: &[Item]) -> Option<Solid> {
    let mut points: Vec<V3> = Vec::new();
    for g in items.iter().filter_map(|i| i.geometry.as_ref()) {
        points.extend(corners(g));
    }
    (!points.is_empty()).then(|| Solid::hull(&points))
}

/// The points that are part of a face.
fn corners(g: &Geometry) -> Vec<V3> {
    match g {
        Geometry::Solid(s) => s.vertices(),
        g => {
            let m = g.to_mesh();
            m.faces.iter().flatten().map(|v| m.vertices[*v as usize]).collect()
        }
    }
}

fn minkowski(items: Vec<Item>) -> Logged<Option<Geometry>> {
    let mut parts = items.into_iter().filter_map(|i| i.geometry);
    let Some(mut sum) = parts.next() else { return Ok(None) };
    for other in parts {
        if sum.is_empty() {
            log_plain(Group::Warning, cat!(
                "[manifold] Minkowski failed with error, falling back to Nef operation: ",
                "Empty surface mesh for Minkowski operand\n"
            ))?;
            return Ok(None);
        }
        sum = if sum.to_mesh().is_convex() && other.to_mesh().is_convex() {
            let (mut a, mut b) = (corners(&sum), corners(&other));
            for points in [&mut a, &mut b] {
                points.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                points.dedup();
            }
            let sums = a.iter().flat_map(|a| b.iter().map(|b| add(*a, *b)));
            let sums: Vec<V3> = sums.collect();
            let hull = Solid::hull(&sums);
            let size = Bounds::of(sums).size();
            let flat = hull.to_mesh().signed_volume().abs() <= 1e-15 * dot(size, size).powf(1.5);
            convex(if flat { Solid::hull(&[]) } else { hull }.into_original())
        } else {
            let (a, b) = (to_solid(&sum)?, to_solid(&other)?);
            if backend() == Backend::Cgal && (a.is_empty() || b.is_empty()) {
                return Ok(None);
            }
            a.minkowski(&b).into_original().into()
        };
    }
    Ok(Some(sum))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes::cube;
    use crate::vector::translation;

    fn cube_at(x: f64, size: f64) -> Solid {
        let mut m = cube([size; 3], false);
        m.transform(&translation([x, 0.0, 0.0]));
        to_solid(&m.into()).ok().expect("warnings are not fatal")
    }

    #[test]
    fn oldest_results_go_first() {
        let mut r = Results::default();
        for id in 0..4 {
            r.done.insert(id, Some(cube([1.0; 3], false).into()));
        }
        r.done.insert(4, Some(cube_at(0.0, 1.0).into()));
        r.done.insert(5, None);
        let [shapes, solids] = r.counts();
        assert_eq!((shapes.entries, solids.entries, solids.bytes), (5, 1, 2000));
        let one = shapes.bytes / 4;
        r.shrink(one * 2);
        let mut left: Vec<u32> = r.done.keys().copied().collect();
        left.sort();
        assert_eq!(left, [2, 3, 5]);
    }

    #[test]
    fn cgal_marks_what_is_cut() {
        set_backend(Backend::Cgal);
        // The dent of the tool is a bump of the result, which counts as solid.
        let tool = Solid::combine_marked(vec![cube_at(1.0, 4.0), cube_at(2.0, 1.0)], OpType::Subtract).unwrap();
        let whole = Solid::combine_marked(vec![cube_at(0.0, 3.0), tool], OpType::Subtract).unwrap();
        let m = whole.to_mesh();
        let back = crate::solid::default_colors()[1];
        let cut: Vec<f64> = (0..m.faces.len())
            .filter(|i| m.color_of(*i) == Some(back))
            .map(|i| m.faces[i].iter().map(|v| m.vertices[*v as usize][0]).fold(f64::MIN, f64::max))
            .collect();
        assert!(!cut.is_empty() && cut.iter().all(|x| *x == 1.0), "{cut:?}");
        set_backend(Backend::Manifold);
    }
}
