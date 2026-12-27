//! Boolean operations, offsets and Minkowski sums in the plane.

use crate::mesh::{Face, Mesh};
use crate::polygon::{Outline, Polygon};
use crate::vector::V2;
use clipper2_rust as clipper;
use clipper2_rust::{is_positive, Clipper64, EndType, FillRule, Path64, Paths64, Point64, PolyTree64};
pub use clipper2_rust::{ClipType, JoinType};
use std::rc::Rc;

/// Coordinates become integers in units of 2^-27.
const SCALE: f64 = (1u64 << 27) as f64;

fn new_clipper() -> Clipper64 {
    let mut c = Clipper64::new();
    c.set_preserve_collinear(false);
    c
}

fn run(mut c: Clipper64, op: ClipType, fill: FillRule) -> PolyTree64 {
    let mut tree = PolyTree64::new();
    c.execute_tree(op, fill, &mut tree, &mut Paths64::new());
    tree
}

fn to_paths(polygon: &Polygon) -> Paths64 {
    let to_path = |o: &Outline| {
        let fixed = |x: f64| (x * SCALE).round_ties_even() as i64;
        let mut path: Path64 = o.points.iter().map(|p| Point64::new(fixed(p[0]), fixed(p[1]))).collect();
        if !polygon.sanitized && !is_positive(&path) {
            path.reverse();
        }
        path
    };
    polygon.outlines.iter().map(to_path).collect()
}

fn from_tree(tree: &PolyTree64) -> Polygon {
    // Removes points that only exist because of rounding.
    const EPSILON: f64 = 1.1415;
    let mut result = Polygon { sanitized: true, convexity: 1, ..Default::default() };
    let mut todo: Vec<usize> = tree.nodes[0].children().iter().rev().copied().collect();
    while let Some(i) = todo.pop() {
        let node = &tree.nodes[i];
        let path = clipper::simplify_path(node.polygon(), EPSILON, true);
        if path.len() >= 3 {
            let points = path.iter().map(|p| [p.x as f64 / SCALE, p.y as f64 / SCALE]).collect();
            result.outlines.push(Outline { points, positive: is_positive(node.polygon()) });
        }
        todo.extend(node.children().iter().rev());
    }
    result
}

fn even_odd(paths: &Paths64) -> PolyTree64 {
    let mut c = new_clipper();
    c.add_subject(paths);
    run(c, ClipType::Union, FillRule::EvenOdd)
}

/// Resolves intersections, and turns outlines within outlines into holes.
pub fn sanitize(polygon: &Polygon) -> Polygon {
    from_tree(&even_odd(&to_paths(polygon)))
}

/// Separate shapes in units of 2^-`bits`, each with its outline first and then its holes.
pub fn shapes(polygon: &Polygon, bits: i32) -> Vec<Vec<Vec<[i64; 2]>>> {
    let scale = 2f64.powi(bits);
    let fixed = |x: f64| (x * scale).round_ties_even() as i64;
    let to_path = |o: &Outline| o.points.iter().map(|p| Point64::new(fixed(p[0]), fixed(p[1]))).collect();
    let tree = even_odd(&polygon.outlines.iter().map(to_path).collect());
    let points = |i: usize| tree.nodes[i].polygon().iter().map(|p| [p.x, p.y]).collect();
    let mut result = Vec::new();
    let mut outer = tree.nodes[0].children().to_vec();
    while let Some(i) = outer.pop() {
        let holes = tree.nodes[i].children();
        result.push(std::iter::once(i).chain(holes.iter().copied()).map(points).collect());
        outer.extend(holes.iter().flat_map(|h| tree.nodes[*h].children()));
    }
    result
}

/// The outline of a mesh seen from above. It does not have to be closed.
pub fn shadow(mesh: &Mesh) -> Polygon {
    let outline = |f: &Face| {
        let points = f.iter().map(|v| mesh.vertices[*v as usize]).map(|p| [p[0], p[1]]).collect();
        Outline { points, positive: true }
    };
    let faces = Polygon { outlines: mesh.faces.iter().map(outline).collect(), ..Default::default() };
    let mut c = new_clipper();
    c.add_subject(&to_paths(&faces));
    from_tree(&run(c, ClipType::Union, FillRule::NonZero))
}

/// Combines the first polygon with all others. A missing one counts as empty.
pub fn combine(polygons: &[Option<Rc<Polygon>>], op: ClipType) -> Polygon {
    let to_clean_paths = |p: &Option<Rc<Polygon>>| match p {
        None => Paths64::new(),
        Some(p) if p.sanitized => to_paths(p),
        Some(p) => clipper::poly_tree_to_paths64(&even_odd(&to_paths(p))),
    };
    let mut paths = polygons.iter().map(to_clean_paths);
    let mut first = paths.next().unwrap_or_default();
    if op == ClipType::Intersection && polygons.len() >= 2 {
        let mut tree = PolyTree64::new();
        for other in paths {
            let mut c = new_clipper();
            c.add_subject(&first);
            c.add_clip(&other);
            tree = run(c, op, FillRule::NonZero);
            first = clipper::poly_tree_to_paths64(&tree);
        }
        return from_tree(&tree);
    }
    let mut c = new_clipper();
    c.add_subject(&first);
    paths.for_each(|p| c.add_clip(&p));
    from_tree(&run(c, op, FillRule::NonZero))
}

/// The quads swept by moving the outline `shape` along the edges of `path`.
fn sweep(shape: &Path64, path: &Path64, out: &mut Paths64) {
    let at = |i: usize, j: usize| {
        let (p, s) = (path[i % path.len()], shape[j % shape.len()]);
        Point64::new(p.x + s.x, p.y + s.y)
    };
    for i in 0..path.len() {
        for j in 0..shape.len() {
            let mut quad = vec![at(i, j), at(i + 1, j), at(i + 1, j + 1), at(i, j + 1)];
            if !is_positive(&quad) {
                quad.reverse();
            }
            out.push(quad);
        }
    }
}

/// Copies `a` to one point of every part of `b`.
fn fill_inside(a: &Paths64, b: &Paths64, out: &mut Paths64) {
    for part in b.iter().filter(|p| !p.is_empty() && is_positive(p)) {
        let d = part[0];
        let moved = |path: &Path64| path.iter().map(|p| Point64::new(p.x + d.x, p.y + d.y)).collect();
        out.extend(a.iter().map(moved));
    }
}

pub fn minkowski(polygons: &[Option<Rc<Polygon>>]) -> Option<Polygon> {
    if let [only] = polygons {
        return only.as_deref().cloned();
    }
    polygons.iter().flatten().next()?;
    let mut sum = polygons[0].as_deref().map(to_paths).unwrap_or_default();
    let mut tree = PolyTree64::new();
    for other in polygons[1..].iter().flatten() {
        let other = to_paths(other);
        let mut parts = Paths64::new();
        for path in &other {
            sum.iter().for_each(|shape| sweep(shape, path, &mut parts));
        }
        fill_inside(&sum, &other, &mut parts);
        fill_inside(&other, &sum, &mut parts);
        let mut c = new_clipper();
        c.add_subject(&parts);
        tree = run(c, ClipType::Union, FillRule::NonZero);
        sum = clipper::poly_tree_to_paths64(&tree);
    }
    Some(from_tree(&tree))
}

pub fn offset(polygon: &Polygon, delta: f64, join: JoinType, miter_limit: f64, arc_tolerance: f64) -> Polygon {
    let miter = if join == JoinType::Miter { miter_limit } else { 2.0 };
    let arc = if join == JoinType::Round { arc_tolerance * SCALE } else { 1.0 };
    let mut c = clipper::ClipperOffset::new(miter, arc, false, false);
    c.add_paths(&to_paths(polygon), join, EndType::Polygon);
    let mut tree = PolyTree64::new();
    c.execute_tree(delta * SCALE, &mut tree);
    from_tree(&tree)
}

/// The outlines of a line drawn along an open path.
pub fn stroke(path: &[V2], width: f64, join: JoinType, end: EndType) -> Vec<Vec<V2>> {
    if path.is_empty() {
        return Vec::new();
    }
    let fixed = |x: f64| (x * SCALE).round_ties_even() as i64;
    let line: Path64 = path.iter().map(|p| Point64::new(fixed(p[0]), fixed(p[1]))).collect();
    let mut c = clipper::ClipperOffset::new(2.0, 0.0, false, false);
    c.add_path(&line, join, end);
    let mut result = Paths64::new();
    c.execute(width * SCALE / 2.0, &mut result);
    result.iter().map(|o| o.iter().map(|p| [p.x as f64 / SCALE, p.y as f64 / SCALE]).collect()).collect()
}
