//! The built-in shapes.

use crate::mesh::{Face, Mesh};
use crate::polygon::{Outline, Polygon};
use crate::vector::{add, cross, normalized, V2, V3};
use cygnus_core::curve::Discretizer;
use cygnus_core::math::{cos, sin};

fn usable(x: f64) -> bool {
    x > 0.0 && x.is_finite()
}

fn convex(vertices: Vec<V3>, faces: Vec<Face>) -> Mesh {
    Mesh { vertices, faces, convex: Some(true), ..Default::default() }
}

fn ring(r: f64, z: f64, n: u32) -> impl Iterator<Item = V3> {
    (0..n).map(move |i| {
        let a = 360.0 * i as f64 / n as f64;
        [r * cos(a), r * sin(a), z]
    })
}

pub fn cube(size: V3, center: bool) -> Mesh {
    if !size.iter().all(|x| usable(*x)) {
        return Mesh::default();
    }
    let (low, high) = if center { (size.map(|x| -x / 2.0), size.map(|x| x / 2.0)) } else { ([0.0; 3], size) };
    let corner = |i: usize| [0, 1, 2].map(|axis| if i >> axis & 1 == 1 { high[axis] } else { low[axis] });
    let faces = [[4, 5, 7, 6], [2, 3, 1, 0], [0, 1, 5, 4], [1, 3, 7, 5], [3, 2, 6, 7], [2, 0, 4, 6]];
    convex((0..8).map(corner).collect(), faces.iter().map(|f| f.to_vec()).collect())
}

pub fn sphere(curve: &Discretizer, r: f64, octa: bool) -> Mesh {
    if !usable(r) {
        return Mesh::default();
    }
    let n = curve.circle(r) as u32;
    if octa { octasphere(r, n) } else { ring_sphere(r, n) }
}

/// Rings of latitude, with none on the poles or the equator.
fn ring_sphere(r: f64, n: u32) -> Mesh {
    let rings = n.div_ceil(2);
    let mut vertices = Vec::new();
    for i in 0..rings {
        let phi = 180.0 * (i as f64 + 0.5) / rings as f64;
        vertices.extend(ring(r * sin(phi), r * cos(phi), n));
    }
    let mut faces: Vec<Face> = vec![(0..n).collect()];
    for i in 0..rings - 1 {
        for j in 0..n {
            let next = (j + 1) % n;
            faces.push(vec![i * n + next, i * n + j, (i + 1) * n + j, (i + 1) * n + next]);
        }
    }
    faces.push((0..n).map(|i| rings * n - i - 1).collect());
    convex(vertices, faces)
}

/// An octahedron with every face divided into `n * n` triangles, where a
/// quarter circle has `n` segments.
fn octasphere(r: f64, fragments: u32) -> Mesh {
    let n = fragments.div_ceil(4).max(1) as usize;
    let angle = |i: usize| 360.0 * i as f64 / (4 * n) as f64;
    let (c, s): (Vec<f64>, Vec<f64>) = (0..=n).map(|i| (cos(angle(i)), sin(angle(i)))).unzip();
    let meet = |a: V3, b: V3, c: V3, d: V3| normalized(cross(cross(a, b), cross(c, d)));
    // Between the edges: the average of where the three great circles cross.
    let inner = |t: usize, j: usize| {
        let (i, k) = (t - j, n - t);
        let (xz_k, yz_k) = ([c[k], 0.0, s[k]], [0.0, c[k], s[k]]);
        let (xy_j, yz_j) = ([c[j], s[j], 0.0], [0.0, c[n - j], s[n - j]]);
        let (xy_i, xz_i) = ([c[n - i], s[n - i], 0.0], [c[n - i], 0.0, s[n - i]]);
        let sum = add(meet(xz_k, yz_k, xy_j, yz_j), meet(xz_k, yz_k, xy_i, xz_i));
        normalized(add(sum, meet(xy_j, yz_j, xy_i, xz_i)))
    };
    let mut vertices = Vec::with_capacity(4 * n * n + 2);
    let mut starts = Vec::new();
    for ring in 0..=2 * n {
        starts.push(vertices.len() as u32);
        let top = ring <= n;
        let t = if top { ring } else { 2 * n - ring };
        let k = n - t;
        if t == 0 {
            vertices.push([0.0, 0.0, if top { r } else { -r }]);
            continue;
        }
        for q in 0..4 {
            for j in 0..t {
                vertices.push(if t == n {
                    let a = angle(q * n + j);
                    [r * cos(a), r * sin(a), 0.0]
                } else if j == 0 {
                    let i = match (top, q < 2) {
                        (true, true) => k,
                        (true, false) => 2 * n - k,
                        (false, true) => 4 * n - k,
                        (false, false) => 2 * n + k,
                    };
                    let (x, z) = (r * cos(angle(i)), r * sin(angle(i)));
                    if q % 2 == 0 { [x, 0.0, z] } else { [0.0, x, z] }
                } else {
                    let [x, y, z] = inner(t, j);
                    let z = r * if top { z } else { -z };
                    match q {
                        0 => [r * x, r * y, z],
                        1 => [-r * y, r * x, z],
                        2 => [-r * x, -r * y, z],
                        _ => [r * y, -r * x, z],
                    }
                });
            }
        }
    }
    let mut faces: Vec<Face> = Vec::with_capacity(8 * n * n);
    let mut stitch = |inner: usize, outer: usize, t: usize, mirrored: bool| {
        let inside = |i: usize| starts[inner] + if t == 0 { 0 } else { (i % (4 * t)) as u32 };
        let outside = |i: usize| starts[outer] + (i % (4 * (t + 1))) as u32;
        let mut push = |a, b, c| faces.push(if mirrored { vec![a, c, b] } else { vec![a, b, c] });
        for q in 0..4 {
            for j in 0..=t {
                let (i, o) = (q * t + j, q * (t + 1) + j);
                push(inside(i), outside(o), outside(o + 1));
                if j < t {
                    push(inside(i), outside(o + 1), inside(i + 1));
                }
            }
        }
    };
    for t in 0..n {
        stitch(t, t + 1, t, false);
        stitch(2 * n - t, 2 * n - t - 1, t, true);
    }
    convex(vertices, faces)
}

pub fn cylinder(curve: &Discretizer, h: f64, r1: f64, r2: f64, center: bool) -> Mesh {
    let radius = |r: f64| r >= 0.0 && r.is_finite();
    if !usable(h) || !radius(r1) || !radius(r2) || (r1 == 0.0 && r2 == 0.0) {
        return Mesh::default();
    }
    let n = curve.circle(r1.max(r2)) as u32;
    let (z1, z2) = if center { (-h / 2.0, h / 2.0) } else { (0.0, h) };
    let mut vertices = Vec::new();
    for (r, z) in [(r1, z1), (r2, z2)] {
        if r == 0.0 { vertices.push([0.0, 0.0, z]) } else { vertices.extend(ring(r, z, n)) }
    }
    let mut faces: Vec<Face> = Vec::new();
    for i in 0..n {
        let j = (i + 1) % n;
        faces.push(if r2 == 0.0 {
            vec![i, j, n]
        } else if r1 == 0.0 {
            vec![0, j + 1, i + 1]
        } else {
            vec![i, j, j + n, i + n]
        });
    }
    if r1 != 0.0 {
        faces.push((0..n).rev().collect());
    }
    if r2 != 0.0 {
        let first = if r1 == 0.0 { 1 } else { n };
        faces.push((first..first + n).collect());
    }
    convex(vertices, faces)
}

pub fn polyhedron(points: &[V3], faces: &[Vec<usize>], convexity: i32) -> Mesh {
    let faces: Vec<Face> = faces.iter().map(|f| f.iter().rev().map(|i| *i as u32).collect()).collect();
    let triangular = faces.iter().all(|f| f.len() <= 3);
    Mesh { vertices: points.to_vec(), faces, triangular, convexity, ..Default::default() }
}

pub fn square(size: V2, center: bool) -> Polygon {
    if !size.iter().all(|x| usable(*x)) {
        return Polygon::default();
    }
    let [x, y] = size.map(|x| if center { x / 2.0 } else { 0.0 });
    let (low, high) = ([0.0 - x, 0.0 - y], [size[0] - x, size[1] - y]);
    Polygon::simple(vec![low, [high[0], low[1]], high, [low[0], high[1]]])
}

pub fn circle(curve: &Discretizer, r: f64) -> Polygon {
    if !usable(r) {
        return Polygon::default();
    }
    Polygon::simple(ring(r, 0.0, curve.circle(r) as u32).map(|p| [p[0], p[1]]).collect())
}

pub fn polygon(points: &[V2], paths: &[Vec<usize>], convexity: i32) -> Polygon {
    let outlines = if paths.is_empty() && points.len() > 2 {
        vec![Outline { points: points.to_vec(), positive: true }]
    } else {
        let outline = |(i, path): (usize, &Vec<usize>)| Outline {
            points: path.iter().map(|p| points[*p]).collect(),
            positive: i == 0,
        };
        paths.iter().enumerate().map(outline).collect()
    };
    Polygon { outlines, sanitized: false, convexity }
}
