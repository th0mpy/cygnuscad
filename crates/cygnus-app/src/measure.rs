//! Finds corners and edges under the mouse, and measures between them.

use cygnus_geometry::vector::{cross, dot, sub, V3};
use cygnus_geometry::Geometry;

/// The corners and edges of a design.
#[derive(Default)]
pub struct Shape {
    pub vertices: Vec<V3>,
    pub edges: Vec<[u32; 2]>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Point(V3),
    Line(V3, V3),
}

/// What to show, and what to copy when it is chosen.
pub type Line = (String, String);

fn length(v: V3) -> f64 {
    dot(v, v).sqrt()
}

fn along(a: V3, d: V3, t: f64) -> V3 {
    std::array::from_fn(|i| a[i] + d[i] * t)
}

/// Distance of a point from a line, and how far along the line it is.
fn from_line(p: V3, [a, b]: [V3; 2]) -> (f64, f64) {
    let d = sub(b, a);
    let t = dot(sub(p, a), d) / dot(d, d);
    (length(sub(p, along(a, d, t))), t)
}

/// The places on two lines where they are closest, from 0 to 1 between the points.
fn closest([a, b]: [V3; 2], [c, d]: [V3; 2]) -> Option<(f64, f64)> {
    let (u, v, w) = (sub(b, a), sub(d, c), sub(a, c));
    let (uu, uv, vv, uw, vw) = (dot(u, u), dot(u, v), dot(v, v), dot(u, w), dot(v, w));
    let det = uu * vv - uv * uv;
    (det > 1e-12 * uu * vv).then(|| ((uv * vw - vv * uw) / det, (uu * vw - uv * uw) / det))
}

impl Shape {
    pub fn of(g: &Geometry) -> Shape {
        let mut s = Shape::default();
        s.add(g);
        s
    }

    fn add(&mut self, g: &Geometry) {
        let first = self.vertices.len() as u32;
        let ring = |edges: &mut Vec<[u32; 2]>, r: &[u32]| {
            for (i, a) in r.iter().enumerate() {
                let (a, b) = (first + a, first + r[(i + 1) % r.len()]);
                edges.push([a.min(b), a.max(b)]);
            }
        };
        match g {
            Geometry::List(l) => return l.iter().for_each(|g| self.add(g)),
            Geometry::Polygon(p) => {
                let mut next = 0;
                for o in &p.outlines {
                    let r: Vec<u32> = (next..next + o.points.len() as u32).collect();
                    next += r.len() as u32;
                    ring(&mut self.edges, &r);
                    self.vertices.extend(o.points.iter().map(|p| [p[0], p[1], 0.0]));
                }
            }
            g => {
                let m = g.to_mesh();
                m.faces.iter().for_each(|f| ring(&mut self.edges, f));
                self.vertices.extend(&m.vertices);
            }
        }
        self.edges.sort_unstable();
        self.edges.dedup();
    }

    /// Corners win over edges. The line goes away from the viewer. What is not
    /// `kept` cannot be seen.
    pub fn find(&self, sight: [V3; 2], tolerance: f64, kept: impl Fn(V3) -> bool) -> Option<Part> {
        let near = self.vertices.iter().map(|v| (from_line(*v, sight), *v)).filter(|x| x.0 .0 < tolerance && kept(x.1));
        if let Some((_, v)) = near.min_by(|a, b| a.0 .1.total_cmp(&b.0 .1)) {
            return Some(Part::Point(v));
        }
        let mut best: Option<(f64, Part)> = None;
        for e in &self.edges {
            let ends = e.map(|i| self.vertices[i as usize]);
            let Some((t, depth)) = closest(ends, sight) else { continue };
            let at = along(ends[0], sub(ends[1], ends[0]), t);
            let apart = from_line(at, sight).0;
            if kept(at) && (0.0..=1.0).contains(&t) && apart < tolerance && best.is_none_or(|b| depth < b.0) {
                best = Some((depth, Part::Line(ends[0], ends[1])));
            }
        }
        best.map(|b| b.1)
    }
}

fn point(v: V3) -> String {
    let [x, y, z] = v.map(|x| x + 0.0);
    format!("[{x}, {y}, {z}]")
}

impl Part {
    fn name(&self) -> &'static str {
        if let Part::Point(_) = self { "point" } else { "line" }
    }

    fn place(&self) -> String {
        match self {
            Part::Point(p) => point(*p),
            Part::Line(a, b) => format!("[{}, {}]", point(*a), point(*b)),
        }
    }
}

fn from_segment(p: V3, ends: [V3; 2]) -> f64 {
    let t = from_line(p, ends).1.clamp(0.0, 1.0);
    if t.is_nan() { length(sub(p, ends[0])) } else { length(sub(p, along(ends[0], sub(ends[1], ends[0]), t))) }
}

fn between_segments(a: [V3; 2], b: [V3; 2]) -> f64 {
    if let Some((s, t)) = closest(a, b).filter(|(s, t)| (0.0..=1.0).contains(s) && (0.0..=1.0).contains(t)) {
        return length(sub(along(a[0], sub(a[1], a[0]), s), along(b[0], sub(b[1], b[0]), t)));
    }
    let ends = [from_segment(a[0], b), from_segment(a[1], b), from_segment(b[0], a), from_segment(b[1], a)];
    ends.into_iter().fold(f64::INFINITY, f64::min)
}

/// The result first, then details.
pub fn distance(first: Part, second: Part) -> Vec<Line> {
    let vector = |text: &str, v: V3| (format!("{text}{}", point(v)), point(v));
    let mut details = Vec::new();
    let distance = match (first, second) {
        (Part::Point(a), Part::Point(b)) => {
            details.push(vector("Δ = ", sub(b, a)));
            length(sub(b, a))
        }
        (Part::Point(p), Part::Line(a, b)) | (Part::Line(a, b), Part::Point(p)) => {
            details.push(vector("Point to Line Endpoint1 Δ = ", sub(a, p)));
            details.push(vector("Point to Line Endpoint2 Δ = ", sub(b, p)));
            let d = sub(b, a);
            if dot(d, d) > 1e-6 {
                let away = sub(p, along(a, d, from_line(p, [a, b]).1));
                details.push(vector("Perpendicular to (infinite) line Δ = ", away));
            }
            from_segment(p, [a, b])
        }
        (Part::Line(a, b), Part::Line(c, d)) => {
            if let Some((s, t)) = closest([a, b], [c, d]) {
                let away = sub(along(c, sub(d, c), t), along(a, sub(b, a), s));
                if away != [0.0; 3] {
                    details.push(vector("Perpendicular to (infinite) lines Δ = ", away));
                }
            }
            between_segments([a, b], [c, d])
        }
    };
    let mut out = vec![(format!("Distance is {distance}"), distance.to_string())];
    out.extend(details);
    for (text, part) in [("First", first), ("Second", second)] {
        out.push((format!("{text} selection {} is at {}", part.name(), part.place()), part.place()));
    }
    out
}

/// `None` if more has to be selected, an error if it cannot be measured.
pub fn angle(parts: &[Part]) -> Option<Result<Line, &'static str>> {
    let (a, b) = match *parts {
        [Part::Line(a, b), Part::Point(p)] | [Part::Point(p), Part::Line(a, b)] => (sub(b, a), sub(b, p)),
        [Part::Line(a, b), Part::Line(c, d)] => {
            // The corner is where the ends are closest.
            let all = [(a, b, c, d), (b, a, c, d), (a, b, d, c), (b, a, d, c)];
            let apart = |x: &(V3, V3, V3, V3)| length(sub(x.0, x.2));
            let (a, b, c, d) = all.into_iter().min_by(|x, y| apart(x).total_cmp(&apart(y)))?;
            (sub(b, a), sub(d, c))
        }
        [Part::Point(a), Part::Point(b), Part::Point(c)] => (sub(b, a), sub(b, c)),
        [_, _, _] => return Some(Err("If selecting three things, they must all be points")),
        _ => return None,
    };
    let cosine = dot(a, b) / (length(a) * length(b));
    if cosine.is_nan() {
        return Some(Err("Got Not-a-Number when calculating angle; sorry"));
    }
    let sine = length(cross(a, b)) / (length(a) * length(b));
    let degrees = sine.atan2(cosine).to_degrees();
    Some(Ok((format!("Angle is {degrees} Degrees"), degrees.to_string())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube() -> Shape {
        Shape::of(&cygnus_geometry::Geometry::from(cube_mesh()))
    }

    fn cube_mesh() -> cygnus_geometry::mesh::Mesh {
        let mut b = cygnus_geometry::mesh::Builder::default();
        let at = |i: usize| -> V3 { std::array::from_fn(|j| (i >> j & 1) as f64 * 10.0) };
        for f in [[0, 1, 3, 2], [4, 6, 7, 5], [0, 4, 5, 1], [2, 3, 7, 6], [0, 2, 6, 4], [1, 5, 7, 3]] {
            b.add_points(&f.map(at));
        }
        b.build()
    }

    #[test]
    fn finds_the_nearest() {
        let c = cube();
        assert_eq!((c.vertices.len(), c.edges.len()), (8, 12));
        let down = |x: f64, y: f64| [[x, y, 100.0], [x, y, -100.0]];
        assert_eq!(c.find(down(9.9, 0.1), 0.5, |_| true), Some(Part::Point([10.0, 0.0, 10.0])));
        let Some(Part::Line(a, b)) = c.find(down(5.0, 0.1), 0.5, |_| true) else { panic!("an edge") };
        assert_eq!((a[2], b[2]), (10.0, 10.0));
        assert_eq!(c.find(down(5.0, 5.0), 0.5, |_| true), None);
        assert_eq!(c.find(down(9.9, 0.1), 0.5, |p| p[2] < 5.0), Some(Part::Point([10.0, 0.0, 0.0])));
    }

    #[test]
    fn measures() {
        let p = |x: f64, y: f64| Part::Point([x, y, 0.0]);
        let l = |x: f64, y: f64| Part::Line([0.0; 3], [x, y, 0.0]);
        assert_eq!(distance(p(0.0, 0.0), p(3.0, 4.0))[0].1, "5");
        assert_eq!(distance(p(5.0, 2.0), l(10.0, 0.0))[0].1, "2");
        assert_eq!(distance(p(13.0, 4.0), l(10.0, 0.0))[0].1, "5");
        let above = Part::Line([5.0, -5.0, 3.0], [5.0, 5.0, 3.0]);
        assert_eq!(distance(l(10.0, 0.0), above)[0].1, "3");
        assert_eq!(angle(&[l(1.0, 0.0), l(0.0, 1.0)]).unwrap().unwrap().1, "90");
        assert_eq!(angle(&[p(1.0, 0.0), p(0.0, 0.0), p(0.0, 2.0)]).unwrap().unwrap().1, "90");
        assert!(angle(&[p(1.0, 0.0), p(0.0, 0.0)]).is_none());
    }
}
