//! `roof()`: a surface over a polygon that rises with the distance from its border.

use crate::clip;
use crate::mesh::{Builder, Mesh};
use crate::polygon::{Outline, Polygon};
use crate::skeleton::skeleton;
use crate::vector::{V2, V3};
use boostvoronoi::prelude::{BvError, Cell, Diagram, EdgeIndex, SourceCategory};
use cygnus_core::curve::Discretizer;
use std::collections::HashMap;

type Made<T> = Result<T, String>;

const DISCONTINUOUS: &str = "Voronoi error: there's probably a zero-thickness wall causing a discontinuity. \
    For now, you must shift things so this can't occur";

/// Makes points that are equal in single precision the same, as meshes are read
/// in that precision later.
#[derive(Default)]
struct Points {
    known: HashMap<[u32; 3], V3>,
    builder: Builder,
}

impl Points {
    fn add_face(&mut self, face: impl IntoIterator<Item = V3>) {
        let one = |p: V3| *self.known.entry(p.map(|x| (x as f32 + 0.0).to_bits())).or_insert(p);
        let face: Vec<V3> = face.into_iter().map(one).collect();
        self.builder.add_points(&face);
    }
}

/// The polygon itself, seen from below.
fn floor(outlines: Vec<Vec<V2>>, b: &mut Points) {
    let outlines = outlines.into_iter().map(|points| Outline { points, positive: true }).collect();
    let floor = Polygon { outlines, sanitized: true, convexity: 1 };
    let points: Vec<V2> = floor.points().collect();
    for t in floor.triangulate() {
        b.add_face([t[2], t[1], t[0]].map(|v| [points[v as usize][0], points[v as usize][1], 0.0]));
    }
}

/// Edges rise with the same slope everywhere, and keep their direction at corners.
pub fn straight(polygon: &Polygon) -> Made<Mesh> {
    const BITS: i32 = 27;
    let mut b = Points::default();
    for shape in clip::shapes(polygon, BITS) {
        let scale = 2f64.powi(-BITS);
        let outlines: Vec<Vec<V2>> =
            shape.iter().map(|o| o.iter().map(|p| p.map(|x| x as f64 * scale)).collect()).collect();
        let s = skeleton(&outlines).ok_or("The shape has parts that are too thin")?;
        // First, so that the corners stay where they are.
        floor(outlines, &mut b);
        for face in &s.faces {
            let at = |v: u32| s.points[face[v as usize] as usize];
            let flat = Polygon::simple((0..face.len() as u32).map(|v| [at(v)[0], at(v)[1]]).collect());
            flat.triangulate().iter().for_each(|t| b.add_face(t.map(at)));
        }
    }
    Ok(b.builder.build())
}

#[derive(Clone, Copy, PartialEq)]
struct Segment {
    start: [i32; 2],
    end: [i32; 2],
}

impl Segment {
    fn has_end(&self, p: [i32; 2]) -> bool {
        self.start == p || self.end == p
    }

    fn distance(&self, p: V2) -> f64 {
        let (a, b) = (self.start.map(f64::from), self.end.map(f64::from));
        let d = [b[0] - a[0], b[1] - a[1]];
        ((d[0] * (p[1] - a[1]) - d[1] * (p[0] - a[0])) / d[0].hypot(d[1])).abs()
    }
}

/// Limits for the pieces of a parabola.
struct Limits {
    angle: f64,
    square_length: Option<f64>,
}

impl Limits {
    fn new(d: &Discretizer, scale: f64) -> Self {
        let degrees = if d.fn_ > 0.0 { 360.0 / d.fn_ } else { d.fa };
        Limits {
            angle: degrees.to_radians() / 2.0,
            square_length: (d.fn_ <= 0.0).then(|| d.fs * d.fs * scale * scale),
        }
    }
}

/// Points on the parabola between a point and a line, from `v0` to `v1`.
fn parabola(point: [i32; 2], line: &Segment, v0: V2, v1: V2, limits: &Limits) -> Made<Vec<V2>> {
    let wrong = || "error in parabolic arc discretization".to_string();
    let p = point.map(f64::from);
    let (a, b) = (line.start.map(f64::from), line.end.map(f64::from));
    let d = [b[0] - a[0], b[1] - a[1]];
    let l = d[0].hypot(d[1]);
    let d = d.map(|x| x / l);
    let along = d[0] * (p[0] - a[0]) + d[1] * (p[1] - a[1]);
    let foot = [a[0] + d[0] * along, a[1] + d[1] * along];
    let away = [p[0] - foot[0], p[1] - foot[1]];
    let distance = away[0].hypot(away[1]);
    if distance.is_nan() || distance <= 0.0 {
        return Err(wrong());
    }
    // Seen with the point as origin and the line below it.
    let up = away.map(|x| x / distance);
    let to_x = |v: V2| up[1] * (v[0] - p[0]) - up[0] * (v[1] - p[1]);
    let from = |x: f64, y: f64| [p[0] + up[1] * x + up[0] * y, p[1] - up[0] * x + up[1] * y];
    let y = |x: f64| (x * x - distance * distance) / (2.0 * distance);
    let (first, last) = (to_x(v0), to_x(v1));
    if first.is_nan() || last.is_nan() || first >= last {
        return Err(wrong());
    }
    let too_long = |x1: f64, x2: f64| {
        let (dx, dy) = (x2 - x1, y(x2) - y(x1));
        let slope = if x1.abs() < x2.abs() { x1 } else { x2 } / distance;
        let angle = (dx * slope - dy).atan2(dx + dy * slope).abs();
        angle > limits.angle || limits.square_length.is_some_and(|m| dx * dx + dy * dy > m)
    };
    let mut result = vec![v0];
    let mut x = first;
    while x != last {
        let mut next = last;
        while too_long(x, next) {
            next = 0.5 * x + 0.5 * next;
        }
        result.push(if next == last { v1 } else { from(next, y(next)) });
        x = next;
    }
    Ok(result)
}

/// The areas of the plane that are nearest to one segment or corner.
struct Cells<'a> {
    diagram: &'a Diagram,
    segments: &'a [Segment],
    limits: Limits,
    faces: Vec<Vec<V2>>,
    /// By the exact place of the point.
    heights: HashMap<[u64; 2], f64>,
}

fn key(p: V2) -> [u64; 2] {
    p.map(|x| (x + 0.0).to_bits())
}

fn failed(e: BvError) -> String {
    format!("Voronoi error: {e}")
}

impl Cells<'_> {
    fn cell_across(&self, e: EdgeIndex) -> Made<&Cell> {
        let d = self.diagram;
        let twin = d.edge_get_twin(e).map_err(failed)?;
        d.cell(d.edge_get_cell(twin).map_err(failed)?).map_err(failed)
    }

    fn next(&self, e: EdgeIndex) -> Made<EdgeIndex> {
        self.diagram.edge_get_next(e).map_err(failed)
    }

    fn segment(&self, c: &Cell) -> Segment {
        self.segments[c.source_index().usize()]
    }

    fn touches(&self, c: &Cell, p: [i32; 2]) -> bool {
        let s = self.segment(c);
        match c.source_category() {
            SourceCategory::Segment => s.has_end(p),
            SourceCategory::SegmentStart => s.start == p,
            SourceCategory::SegmentEnd => s.end == p,
            SourceCategory::SinglePoint => false,
        }
    }

    fn ends(&self, e: EdgeIndex) -> Made<[V2; 2]> {
        let d = self.diagram;
        let place = |v: Option<_>| {
            let v = d.vertex(v.ok_or(DISCONTINUOUS)?).map_err(failed)?;
            Ok::<V2, String>([v.x(), v.y()])
        };
        Ok([place(d.edge_get_vertex0(e).map_err(failed)?)?, place(d.edge_get_vertex1(e).map_err(failed)?)?])
    }

    fn add(&mut self, face: Vec<V2>, height: impl Fn(V2) -> f64) {
        face.iter().for_each(|p| {
            self.heights.insert(key(*p), height(*p));
        });
        self.faces.push(face);
    }

    fn of_segment(&mut self, cell: &Cell, first: EdgeIndex) -> Made<()> {
        let segment = self.segment(cell);
        let mut e = first;
        loop {
            let next = self.next(e)?;
            if self.touches(self.cell_across(e)?, segment.end) && !self.touches(self.cell_across(next)?, segment.end) {
                break;
            }
            e = next;
            if e == first {
                return Err("Voronoi error".into());
            }
        }
        let mut face = vec![segment.end.map(f64::from)];
        loop {
            let [v0, v1] = self.ends(e)?;
            if self.diagram.edge(e).map_err(failed)?.is_linear() {
                face.push(v1);
            } else {
                let other = self.cell_across(e)?;
                let s = self.segment(other);
                let point = match other.source_category() {
                    SourceCategory::Segment => return Err("Voronoi error".into()),
                    SourceCategory::SegmentStart => s.start,
                    _ => s.end,
                };
                let arc = parabola(point, &segment, v1, v0, &self.limits)?;
                face.extend(arc.iter().rev().skip(1));
            }
            e = self.next(e)?;
            if self.touches(self.cell_across(e)?, segment.start) {
                break;
            }
        }
        let (start, end) = (segment.start.map(f64::from), segment.end.map(f64::from));
        face.push(start);
        self.add(face, |p| if p == start || p == end { 0.0 } else { segment.distance(p) });
        Ok(())
    }

    fn of_corner(&mut self, cell: &Cell, first: EdgeIndex) -> Made<()> {
        let segment = self.segment(cell);
        let corner = if cell.contains_segment_startpoint() { segment.start } else { segment.end };
        let d = self.diagram;
        let secondary = |e| Ok::<bool, String>(d.edge(e).map_err(failed)?.is_secondary());
        let mut e = first;
        while !(secondary(e)? && secondary(d.edge_get_prev(e).map_err(failed)?)?) {
            e = self.next(e)?;
            if e == first {
                return Err("Voronoi error".into());
            }
        }
        let after = self.segment(self.cell_across(e)?);
        let before = self.segment(self.cell_across(d.edge_get_prev(e).map_err(failed)?)?);
        if self.next(self.next(e)?)? == e || after.start != before.end {
            // Outside of the polygon, or without any area.
            return Ok(());
        }
        let at = corner.map(f64::from);
        loop {
            e = self.next(e)?;
            if secondary(e)? {
                return Ok(());
            }
            let [v0, v1] = self.ends(e)?;
            let path = if d.edge(e).map_err(failed)?.is_curved() {
                parabola(corner, &self.segment(self.cell_across(e)?), v0, v1, &self.limits)?
            } else {
                vec![v0, v1]
            };
            for w in path.windows(2) {
                self.add(vec![at, w[0], w[1]], |p| (p[0] - at[0]).hypot(p[1] - at[1]));
            }
        }
    }
}

/// Rises with the distance from the nearest place on the border.
pub fn voronoi(polygon: &Polygon, curve: &Discretizer) -> Made<Mesh> {
    // Coordinates have to fit into 32 bits.
    let bounds = polygon.bounds();
    let largest = [bounds.min, bounds.max, bounds.size()].iter().flatten().fold(0f64, |a, x| a.max(x.abs()));
    let mut b = Points::default();
    if largest == 0.0 || !largest.is_finite() {
        return Ok(Mesh::default());
    }
    let bits = 31 - (largest.log2().floor() as i32 + 1);
    let scale = 2f64.powi(bits);
    let paths: Vec<Vec<[i64; 2]>> = clip::shapes(polygon, bits).into_iter().flatten().collect();
    let mut segments = Vec::new();
    for path in &paths {
        let path: Vec<[i32; 2]> = path.iter().map(|p| p.map(|x| x as i32)).collect();
        for (i, end) in path.iter().enumerate() {
            segments.push(Segment { start: path[(i + path.len() - 1) % path.len()], end: *end });
        }
    }
    let lines = segments.iter().map(|s| [s.start[0], s.start[1], s.end[0], s.end[1]]);
    let builder = boostvoronoi::prelude::Builder::<i32>::default().with_segments(lines);
    let diagram = builder.and_then(|b| b.build()).map_err(failed)?;
    let mut cells = Cells {
        diagram: &diagram,
        segments: &segments,
        limits: Limits::new(curve, scale),
        faces: Vec::new(),
        heights: HashMap::new(),
    };
    for cell in diagram.cells() {
        let first = cell.get_incident_edge().ok_or("Voronoi error")?;
        if cell.contains_segment() {
            cells.of_segment(cell, first)?;
        } else {
            cells.of_corner(cell, first)?;
        }
    }
    let unscaled = |p: &[i64; 2]| p.map(|x| x as f64 / scale);
    floor(paths.iter().map(|p| p.iter().map(unscaled).collect()).collect(), &mut b);
    for face in cells.faces {
        let part = Polygon::simple(face);
        let points = &part.outlines[0].points;
        for t in part.triangulate() {
            let corner = |v: u32| {
                let p = points[v as usize];
                [p[0] / scale, p[1] / scale, cells.heights[&key(p)] / scale]
            };
            b.add_face(t.map(corner));
        }
    }
    Ok(b.builder.build())
}
