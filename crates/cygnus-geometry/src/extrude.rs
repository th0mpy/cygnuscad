//! `linear_extrude()` and `rotate_extrude()`.

use crate::mesh::{Face, Mesh};
use crate::polygon::{apply, Matrix2, Outline, Polygon};
use crate::vector::{V2, V3};
use crate::Logged;
use cygnus_core::cat;
use cygnus_core::curve::{Discretizer, GRID_FINE};
use cygnus_core::diag::{log_plain, Group};
use cygnus_core::math::{cos, sin};
use cygnus_core::node::LinearExtrude;
use std::cmp::Ordering;
use std::collections::BinaryHeap;

const RADIANS: f64 = std::f64::consts::PI / 180.0;

fn length(v: V2) -> f64 {
    square(v).sqrt()
}

fn square(v: V2) -> f64 {
    v[0] * v[0] + v[1] * v[1]
}

fn minus(a: V2, b: V2) -> V2 {
    [a[0] - b[0], a[1] - b[1]]
}

/// Rotates by `angle` degrees, then scales.
fn turn(scale: V2, angle: f64) -> Matrix2 {
    let (s, c) = (sin(angle), cos(angle));
    [[scale[0] * c, scale[0] * -s, 0.0], [scale[1] * s, scale[1] * c, 0.0]]
}

/// How many layers a full twist needs at least.
fn least_slices(twist: f64) -> i32 {
    ((twist / 120.0).ceil() as i32).max(1)
}

/// Layers for a point at `r` that moves up by `height` while turning.
fn helix_slices(d: &Discretizer, r_square: f64, height: f64, twist: f64) -> Option<i32> {
    let twist = twist.abs();
    let least = least_slices(twist);
    let r = r_square.sqrt();
    if r < GRID_FINE || !d.fn_.is_finite() || height.is_nan() || twist.is_nan() {
        return None;
    }
    if d.fn_ > 0.0 {
        return Some(((twist / 360.0 * d.fn_).ceil() as i32).max(least));
    }
    if d.fe > 0.0 {
        if d.fe >= r {
            return Some(least);
        }
        let step = 2.0 * (std::f64::consts::PI - (d.fe / r - 1.0).acos());
        return Some(((twist * RADIANS / step).ceil() as i32).max(least));
    }
    let turned = twist * RADIANS;
    let rise = height / turned;
    let path = turned * (r_square + rise * rise).sqrt();
    Some(((twist / d.fa).ceil() as i32).min((path / d.fs).ceil() as i32).max(least))
}

/// The same while the distance from the axis also changes by `scale`.
fn conical_slices(d: &Discretizer, r_square: f64, height: f64, twist: f64, scale: f64) -> Option<i32> {
    let twist = twist.abs();
    let least = least_slices(twist);
    let r = r_square.sqrt();
    if r < GRID_FINE || !d.fn_.is_finite() {
        return None;
    }
    if d.fn_ > 0.0 {
        return Some(((twist * d.fn_ / 360.0).ceil() as i32).max(least));
    }
    // A section of an Archimedean spiral.
    let turned = twist * RADIANS;
    let end = if scale > 1.0 { turned * scale / (scale - 1.0) } else { turned / (1.0 - scale) };
    let a = r / end;
    let spiral = |t: f64| 0.5 * a * (t * (1.0 + t * t).sqrt() + t.asinh());
    let flat = spiral(end) - spiral(end - turned);
    let path = (flat * flat + height * height).sqrt();
    Some(((twist / d.fa).ceil() as i32).min((path / d.fs).ceil() as i32).max(least))
}

/// Layers for a straight move that is not the same for all points.
fn diagonal_slices(d: &Discretizer, sideways_square: f64, height: f64) -> i32 {
    if sideways_square.sqrt() < GRID_FINE || !d.fn_.is_finite() {
        return 1;
    }
    let n = if d.fn_ > 0.0 { d.fn_ } else { ((sideways_square + height * height).sqrt() / d.fs).ceil() };
    (n as i32).max(1)
}

fn slices(node: &LinearExtrude, polygon: &Polygon) -> u32 {
    if let Some(n) = node.slices {
        return n;
    }
    let (d, height, twist, scale) = (&node.curve, node.height[2], node.twist, node.scale);
    let largest = |f: &dyn Fn(V2) -> f64| polygon.points().map(f).fold(0.0, f64::max);
    let farthest = largest(&square);
    let widest = || largest(&|v| square(minus(v, [v[0] * scale[0], v[1] * scale[1]])));
    let fallback = least_slices(twist);
    let n = if twist != 0.0 {
        if scale == [1.0, 1.0] {
            helix_slices(d, farthest, height, twist).unwrap_or(fallback)
        } else if scale[0] != scale[1] {
            diagonal_slices(d, widest(), height).max(helix_slices(d, farthest, height, twist).unwrap_or(fallback))
        } else {
            conical_slices(d, farthest, height, twist, scale[0]).unwrap_or(fallback)
        }
    } else if scale[0] != scale[1] {
        diagonal_slices(d, widest(), height)
    } else {
        1
    };
    n as u32
}

/// An edge that may be divided further. The one with the longest pieces is next.
#[derive(Clone, Copy)]
struct Edge {
    index: usize,
    length: f64,
    count: u32,
}

impl Edge {
    fn rank(&self) -> f64 {
        self.length / (self.count as f64 + 0.5)
    }

    fn similar(&self, other: &Edge) -> bool {
        let (a, b) = (self.rank(), other.rank());
        a.min(b) / a.max(b) >= 0.999
    }
}

impl PartialEq for Edge {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}
impl Eq for Edge {}
impl PartialOrd for Edge {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for Edge {
    fn cmp(&self, other: &Self) -> Ordering {
        self.rank().total_cmp(&other.rank())
    }
}

struct Splitter<'a> {
    node: &'a LinearExtrude,
    slices: u32,
}

impl Splitter<'_> {
    /// The longest an edge gets on its way up.
    fn edge_length(&self, a: V2, b: V2) -> f64 {
        let [x, y] = self.node.scale;
        if x == y {
            return length(minus(b, a)) * x.max(1.0);
        }
        let mix = |b: f64, t: f64| (1.0 - t) + t * b;
        (0..=self.slices).fold(0.0, |longest: f64, i| {
            let t = i as f64 / self.slices as f64;
            let m = turn([mix(x, t), mix(y, t)], -(self.node.twist * t));
            longest.max(length(minus(apply(&m, b), apply(&m, a))))
        })
    }

    fn lengths(&self, o: &Outline) -> Vec<f64> {
        let p = &o.points;
        (0..p.len()).map(|i| self.edge_length(p[i], p[(i + 1) % p.len()])).collect()
    }

    fn divide(o: &Outline, counts: &[u32]) -> Outline {
        let mut points = Vec::new();
        for (i, a) in o.points.iter().enumerate() {
            let b = o.points[(i + 1) % o.points.len()];
            for j in 0..counts[i] {
                let t = j as f64 / counts[i] as f64;
                points.push([(1.0 - t) * a[0] + t * b[0], (1.0 - t) * a[1] + t * b[1]]);
            }
        }
        Outline { points, positive: o.positive }
    }

    fn into_total(&self, o: &Outline, total: usize) -> Outline {
        let lengths = self.lengths(o);
        let mut counts = vec![1; lengths.len()];
        let mut queue = BinaryHeap::new();
        for (index, length) in lengths.into_iter().enumerate() {
            queue.push(Edge { index, length, count: 1 });
        }
        let mut have = counts.len();
        while have < total {
            let mut group: Vec<Edge> = Vec::new();
            while let Some(e) = queue.peek().copied() {
                if group.first().is_some_and(|f| !e.similar(f)) {
                    break;
                }
                group.push(e);
                queue.pop();
            }
            let room = total - have;
            let mut split = |e: &mut Edge| {
                e.count += 1;
                counts[e.index] += 1;
                have += 1;
            };
            if group.len() <= room {
                while let Some(mut e) = group.pop() {
                    split(&mut e);
                    queue.push(e);
                }
            } else {
                // Spread what is left evenly around the outline.
                group.sort_by_key(|e| e.index);
                let n = group.len();
                (0..room).for_each(|i| split(&mut group[i * n / room]));
                queue.extend(group);
            }
        }
        Self::divide(o, &counts)
    }

    fn split(&self, o: &Outline) -> Outline {
        let d = &self.node.curve;
        let segments = self.node.segments.unwrap_or(0);
        if segments > 0 || d.fn_ > 0.0 {
            let total = if segments > 0 { segments } else { d.fn_.max(3.0) as u32 } as usize;
            return if o.points.len() >= total { o.clone() } else { self.into_total(o, total) };
        }
        let total = (360.0 / d.fa).ceil() as usize;
        if o.points.len() >= total {
            return o.clone();
        }
        let counts: Vec<u32> = self.lengths(o).iter().map(|l| (l / d.fs).ceil() as u32).collect();
        if counts.iter().map(|n| *n as usize).sum::<usize>() >= total {
            return self.into_total(o, total);
        }
        Self::divide(o, &counts)
    }
}

/// Compares lengths, treating them as equal within rounding.
fn compare_lengths(a: V2, b: V2) -> Ordering {
    let (a, b) = (length(a), length(b));
    let difference = 2.0 * (a - b).abs() * 1e5;
    if difference > a + b { a.total_cmp(&b) } else { Ordering::Equal }
}

/// The walls between two layers. Each quad is split along its shorter diagonal.
fn add_walls(faces: &mut Vec<Face>, polygon: &Polygon, below: u32, above: u32, angles: V2, scales: [V2; 2]) {
    let bottom = turn(scales[0], -angles[0]);
    let top = turn(scales[1], -angles[1]);
    let pointed = scales[1].contains(&0.0);
    let back = angles[1] <= angles[0];
    let mut first = 0;
    for o in &polygon.outlines {
        let n = o.points.len();
        let flip = !o.positive != back;
        for i in 0..n {
            let j = (i + 1) % n;
            let (a, b) = (o.points[i], o.points[j]);
            let falling = minus(apply(&bottom, a), apply(&top, b));
            let rising = minus(apply(&bottom, b), apply(&top, a));
            let shorter = match compare_lengths(falling, rising) {
                Ordering::Less => true,
                Ordering::Equal => !flip,
                Ordering::Greater => false,
            };
            let (i, j) = (first + i as u32, first + j as u32);
            if shorter != pointed {
                faces.push(vec![below + j, above + j, below + i]);
                faces.push(vec![above + i, below + i, above + j]);
            } else {
                faces.push(vec![below + j, above + i, below + i]);
                faces.push(vec![below + j, above + j, above + i]);
            }
        }
        first += n as u32;
    }
}

/// The polygon must be sanitized.
pub fn linear(node: &LinearExtrude, polygon: &Polygon) -> Mesh {
    let [x, y] = node.scale;
    if node.height[2] <= 0.0 {
        return Mesh::default();
    }
    let bends = node.twist != 0.0 || x != y;
    let convex = if polygon.is_convex() && bends { None } else { Some(polygon.is_convex()) };
    let slices = slices(node, polygon);
    let segments = node.segments.unwrap_or(0);
    let split = node.segments != Some(0) && (segments > 0 || bends);
    let divided = split.then(|| {
        let splitter = Splitter { node, slices };
        Polygon { outlines: polygon.outlines.iter().map(|o| splitter.split(o)).collect(), ..*polygon }
    });
    let polygon = divided.as_ref().unwrap_or(polygon);

    let start: V3 = if node.center { node.height.map(|h| 0.0 - h / 2.0) } else { [0.0; 3] };
    let end: V3 = if node.center { node.height.map(|h| h - h / 2.0) } else { node.height };
    let rise = [0, 1, 2].map(|i| end[i] - start[i]);
    let n = slices as f64;
    let mut vertices = Vec::new();
    for slice in 0..=slices {
        let i = slice as f64;
        let m = turn([x, y].map(|s| 1.0 - (1.0 - s) * i / n), -node.twist * i / n);
        for p in polygon.points() {
            let p = apply(&m, p);
            let p = [p[0], p[1], 0.0];
            vertices.push([0, 1, 2].map(|k| p[k] + start[k] + rise[k] * i / n));
        }
    }
    let stride = polygon.points().count() as u32;
    let mut faces = Vec::new();
    for slice in 0..slices {
        let (i, j) = (slice as f64, slice as f64 + 1.0);
        let scale = |i: f64| [x, y].map(|s| 1.0 - (1.0 - s) * i / n);
        let angles = [node.twist * i / n, node.twist * j / n];
        add_walls(&mut faces, polygon, slice * stride, (slice + 1) * stride, angles, [scale(i), scale(j)]);
    }
    let ends = polygon.triangulate();
    faces.extend(ends.iter().map(|t| t.iter().map(|v| v + stride * slices).collect::<Face>()));
    faces.extend(ends.iter().map(|t| t.iter().rev().copied().collect::<Face>()));
    Mesh { vertices, faces, triangular: true, convex, convexity: node.convexity as i32, ..Default::default() }
}

/// The polygon must be sanitized.
pub fn rotate(polygon: &Polygon, angle: f64, start: f64, convexity: i32, curve: &Discretizer) -> Logged<Option<Mesh>> {
    if angle == 0.0 {
        return Ok(None);
    }
    let low = polygon.points().map(|p| p[0]).fold(0.0, f64::min);
    let high = polygon.points().map(|p| p[0]).fold(0.0, f64::max);
    if low < 0.0 && high > 0.0 {
        log_plain(Group::Error, cat!(
            "Children of rotate_extrude() may not lie across the Y axis (Range of X coords for all children [",
            format!("{low:.2} : {high:.2}"), "])"
        ))?;
        return Ok(None);
    }
    let fallback = ((angle.abs() / 360.0 * 3.0) as i32).max(1);
    let sections = curve.segments(high - low, angle).unwrap_or(fallback) as usize;
    let closed = angle == 360.0;
    let rings = sections + !closed as usize;
    let flip = if low >= 0.0 { angle > 0.0 } else { angle < 0.0 };

    // Points on the axis are the same in every ring.
    let on_axis: Vec<bool> = polygon.points().map(|p| p[0] == 0.0).collect();
    let mut vertices = Vec::new();
    let mut index: Vec<Vec<u32>> = Vec::with_capacity(rings);
    for j in 0..rings {
        let a = start + j as f64 * angle / sections as f64;
        let mut ring = Vec::with_capacity(on_axis.len());
        for (k, p) in polygon.points().enumerate() {
            if j > 0 && on_axis[k] {
                ring.push(index[0][k]);
            } else {
                ring.push(vertices.len() as u32);
                vertices.push([p[0] * cos(a), p[0] * sin(a), p[1]]);
            }
        }
        index.push(ring);
    }
    let mut faces: Vec<Face> = Vec::new();
    for section in 0..sections {
        let (before, after) = (&index[section], &index[(section + 1) % rings]);
        let mut first = 0;
        for o in &polygon.outlines {
            let n = o.points.len();
            for i in 0..n {
                let (i, j) = (first + i, first + (i + 1) % n);
                if !on_axis[j] {
                    let f = [before[j], after[j], before[i]];
                    faces.push(if flip { vec![f[2], f[1], f[0]] } else { f.to_vec() });
                }
                if !on_axis[i] {
                    let f = [after[i], before[i], after[j]];
                    faces.push(if flip { vec![f[2], f[1], f[0]] } else { f.to_vec() });
                }
            }
            first += n;
        }
    }
    if !closed {
        let ends = polygon.triangulate();
        let last = &index[rings - 1];
        let turned = |t: &[u32; 3], reverse: bool| if reverse { vec![t[2], t[1], t[0]] } else { t.to_vec() };
        faces.extend(ends.iter().map(|t| turned(t, !flip)));
        faces.extend(ends.iter().map(|t| turned(&t.map(|v| last[v as usize]), flip)));
    }
    Ok(Some(Mesh { vertices, faces, triangular: true, convexity, ..Default::default() }))
}
