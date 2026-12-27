//! The straight skeleton of a polygon: all edges move inwards at the same speed,
//! and the faces of the roof are the areas they sweep.

use crate::vector::V2;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};

/// Closer to opposite directions than this, two edges have no useful intersection.
const PARALLEL: f64 = 1e-14;

fn dot(a: V2, b: V2) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

fn sub(a: V2, b: V2) -> V2 {
    [a[0] - b[0], a[1] - b[1]]
}

fn length(a: V2) -> f64 {
    a[0].hypot(a[1])
}

pub struct Skeleton {
    /// Points with their heights. The corners of the polygon come first.
    pub points: Vec<[f64; 3]>,
    /// One for each edge, counterclockwise as seen from above.
    pub faces: Vec<Vec<u32>>,
}

/// An edge of the polygon, with the inside on its left.
struct Edge {
    direction: V2,
    normal: V2,
    /// Where its line is along the normal at the start.
    offset: f64,
    /// Corners at which a part of the moving edge has ever started.
    starts: Vec<usize>,
    /// Pairs of points along the border of the face.
    sides: Vec<(u32, u32)>,
}

/// A moving corner between the edge that ends in it and the one that starts.
struct Corner {
    at: V2,
    time: f64,
    speed: V2,
    edges: [usize; 2],
    previous: usize,
    next: usize,
    node: u32,
    reflex: bool,
    alive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum What {
    /// The edge between two corners shrinks to nothing.
    Collapse(usize, usize),
    /// A corner runs into an edge.
    Split(usize, usize),
}

#[derive(PartialEq)]
struct Event {
    time: f64,
    what: What,
    order: usize,
}

impl Eq for Event {}

impl Ord for Event {
    fn cmp(&self, other: &Self) -> Ordering {
        let kind = |e: &Event| matches!(e.what, What::Split(..));
        let key = |e: &Event| (kind(e), e.order);
        // The heap gives the greatest first.
        other.time.total_cmp(&self.time).then_with(|| key(other).cmp(&key(self)))
    }
}

impl PartialOrd for Event {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

struct Builder {
    points: Vec<[f64; 3]>,
    /// Points that are not corners of the polygon, by their place on a grid.
    grid: HashMap<[i64; 2], Vec<u32>>,
    edges: Vec<Edge>,
    corners: Vec<Corner>,
    events: BinaryHeap<Event>,
    order: usize,
    now: f64,
    epsilon: f64,
    /// No event can be later.
    end: f64,
}

impl Builder {
    fn position(&self, c: usize) -> V2 {
        let c = &self.corners[c];
        let t = self.now - c.time;
        [c.at[0] + t * c.speed[0], c.at[1] + t * c.speed[1]]
    }

    /// The point at a place, which may exist already.
    fn node(&mut self, p: V2) -> u32 {
        let cell = p.map(|x| (x / (4.0 * self.epsilon)).floor() as i64);
        for i in 0..9 {
            let near = [cell[0] + i % 3 - 1, cell[1] + i / 3 - 1];
            for n in self.grid.get(&near).into_iter().flatten() {
                let q = self.points[*n as usize];
                if length(sub(p, [q[0], q[1]])) <= self.epsilon {
                    return *n;
                }
            }
        }
        let n = self.points.len() as u32;
        self.points.push([p[0], p[1], self.now]);
        self.grid.entry(cell).or_default().push(n);
        n
    }

    fn side(&mut self, a: u32, b: u32, edges: [usize; 2]) {
        if a != b {
            edges.iter().for_each(|e| self.edges[*e].sides.push((a, b)));
        }
    }

    /// Ends the path of a corner.
    fn stop(&mut self, c: usize, node: u32) {
        self.corners[c].alive = false;
        self.side(self.corners[c].node, node, self.corners[c].edges);
    }

    fn event(&mut self, time: f64, what: What) {
        // This also leaves out what is not a number.
        if time <= self.end {
            self.order += 1;
            self.events.push(Event { time: time.max(self.now), what, order: self.order });
        }
    }

    fn watch_edge(&mut self, a: usize) {
        let b = self.corners[a].next;
        let d = self.edges[self.corners[a].edges[1]].direction;
        let gap = dot(d, sub(self.position(b), self.position(a)));
        let growth = dot(d, sub(self.corners[b].speed, self.corners[a].speed));
        if gap <= self.epsilon && growth <= 1e-9 {
            self.event(self.now, What::Collapse(a, b));
        } else if growth < 0.0 {
            self.event(self.now - gap / growth, What::Collapse(a, b));
        }
    }

    fn watch_corner(&mut self, c: usize) {
        let (p, speed, own) = (self.position(c), self.corners[c].speed, self.corners[c].edges);
        for e in 0..self.edges.len() {
            let edge = &self.edges[e];
            let gap = dot(edge.normal, p) - edge.offset - self.now;
            let closing = 1.0 - dot(edge.normal, speed);
            if !own.contains(&e) && gap >= -self.epsilon && closing > 0.0 {
                self.event(self.now + gap / closing, What::Split(c, e));
            }
        }
    }

    /// Adds a corner to a ring, now. Rings without any area come to an end.
    fn corner(&mut self, at: V2, edges: [usize; 2], previous: usize, next: usize) {
        let (mut at, mut edges, mut previous, mut next) = (at, edges, previous, next);
        loop {
            let node = self.node(at);
            if previous == next {
                let end = self.position(previous);
                let end = self.node(end);
                self.stop(previous, end);
                self.side(node, end, edges);
                return;
            }
            let [a, b] = edges.map(|e| (self.edges[e].normal, self.edges[e].direction));
            let together = 1.0 + dot(a.0, b.0);
            if together >= PARALLEL {
                let speed = [(a.0[0] + b.0[0]) / together, (a.0[1] + b.0[1]) / together];
                let reflex = a.1[0] * b.1[1] - a.1[1] * b.1[0] < -1e-12;
                let c = self.corners.len();
                let time = self.now;
                self.corners.push(Corner { at, time, speed, edges, previous, next, node, reflex, alive: true });
                self.corners[previous].next = c;
                self.corners[next].previous = c;
                self.edges[edges[1]].starts.push(c);
                self.watch_edge(previous);
                self.watch_edge(c);
                if reflex {
                    self.watch_corner(c);
                }
                return;
            }
            // Two edges lie on each other. They leave a ridge up to the nearer end.
            let ends = [previous, next].map(|c| self.position(c));
            let far = ends.map(|p| length(sub(p, at)));
            let both = (far[0] - far[1]).abs() <= self.epsilon;
            let first = both || far[0] < far[1];
            at = ends[!first as usize];
            let end = self.node(at);
            self.side(node, end, edges);
            let closed = self.corners[previous].previous == next;
            if first {
                self.stop(previous, end);
                edges[0] = self.corners[previous].edges[0];
            }
            if both || !first {
                self.stop(next, end);
                edges[1] = self.corners[next].edges[1];
            }
            if both && closed {
                return;
            }
            if first {
                previous = self.corners[previous].previous;
            }
            if both || !first {
                next = self.corners[next].next;
            }
        }
    }

    fn collapse(&mut self, a: usize, b: usize) {
        if !self.corners[a].alive || !self.corners[b].alive || self.corners[a].next != b {
            return;
        }
        let (p, q) = (self.position(a), self.position(b));
        let at = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0];
        let node = self.node(at);
        self.stop(a, node);
        self.stop(b, node);
        let (previous, next) = (self.corners[a].previous, self.corners[b].next);
        if previous != b {
            self.corner(at, [self.corners[a].edges[0], self.corners[b].edges[1]], previous, next);
        }
    }

    fn split(&mut self, c: usize, e: usize) {
        if !self.corners[c].alive {
            return;
        }
        let at = self.position(c);
        let mut starts = std::mem::take(&mut self.edges[e].starts);
        starts.retain(|s| self.corners[*s].alive);
        let direction = self.edges[e].direction;
        let hit = starts.iter().copied().find(|s| {
            let along = |c: usize| dot(direction, sub(at, self.position(c)));
            let end = self.corners[*s].next;
            *s != c && end != c && along(*s) >= -self.epsilon && along(end) <= self.epsilon
        });
        self.edges[e].starts = starts;
        let Some(start) = hit else { return };
        let end = self.corners[start].next;
        let node = self.node(at);
        self.stop(c, node);
        let Corner { edges: [a, b], previous, next, .. } = self.corners[c];
        self.corner(at, [a, e], previous, end);
        self.corner(at, [e, b], start, next);
    }

    /// The border of a face, from the start of its edge over the end.
    fn face(&self, edge: usize, from: u32, to: u32) -> Option<Vec<u32>> {
        let mut around: HashMap<u32, Vec<(u32, usize)>> = HashMap::new();
        let mut used = vec![false; self.edges[edge].sides.len()];
        // Sides that are there twice enclose nothing.
        let mut seen: HashMap<(u32, u32), usize> = HashMap::new();
        for (i, (a, b)) in self.edges[edge].sides.iter().enumerate() {
            if let Some(j) = seen.remove(&(*a.min(b), *a.max(b))) {
                (used[i], used[j]) = (true, true);
            } else {
                seen.insert((*a.min(b), *a.max(b)), i);
            }
        }
        for (i, (a, b)) in self.edges[edge].sides.iter().enumerate().filter(|(i, _)| !used[*i]) {
            around.entry(*a).or_default().push((*b, i));
            around.entry(*b).or_default().push((*a, i));
        }
        // Walks over every side once, with a detour wherever one is left out.
        let (mut path, mut result) = (vec![to], Vec::new());
        while let Some(at) = path.last() {
            let open = around.get_mut(at).and_then(|l| {
                while l.last().is_some_and(|(_, i)| used[*i]) {
                    l.pop();
                }
                l.pop()
            });
            match open {
                Some((next, i)) => {
                    used[i] = true;
                    path.push(next);
                }
                None => result.extend(path.pop()),
            }
        }
        result.reverse();
        let whole = result.last() == Some(&from) && result.len() >= 3 && used.iter().all(|u| *u);
        whole.then_some(result)
    }
}

/// `outlines` are one outline that runs counterclockwise and its holes, which run
/// clockwise. `None` if the polygon is too badly shaped.
pub fn skeleton(outlines: &[Vec<V2>]) -> Option<Skeleton> {
    let all = || outlines.iter().flatten();
    let least = all().fold([f64::INFINITY; 2], |a, p| [a[0].min(p[0]), a[1].min(p[1])]);
    let most = all().fold([f64::NEG_INFINITY; 2], |a, p| [a[0].max(p[0]), a[1].max(p[1])]);
    let size = sub(most, least);
    let mut b = Builder {
        points: all().map(|p| [p[0], p[1], 0.0]).collect(),
        grid: HashMap::new(),
        edges: Vec::new(),
        corners: Vec::new(),
        events: BinaryHeap::new(),
        order: 0,
        now: 0.0,
        epsilon: 1e-10 * size[0].max(size[1]),
        end: size[0].min(size[1]) * 0.500001,
    };
    let mut ends = Vec::new();
    for points in outlines {
        let (first, n) = (b.edges.len(), points.len());
        for (i, p) in points.iter().enumerate() {
            let along = sub(points[(i + 1) % n], *p);
            let direction = along.map(|x| x / length(along));
            let normal = [-direction[1], direction[0]];
            let edge = Edge { direction, normal, offset: dot(normal, *p), starts: vec![first + i], sides: Vec::new() };
            b.edges.push(edge);
            ends.push(((first + i) as u32, (first + (i + 1) % n) as u32));
        }
        for (i, p) in points.iter().enumerate() {
            let edges = [first + (i + n - 1) % n, first + i];
            let [a, c] = edges.map(|e| &b.edges[e]);
            let together = 1.0 + dot(a.normal, c.normal);
            let turn = a.direction[0] * c.direction[1] - a.direction[1] * c.direction[0];
            if together.is_nan() || together < PARALLEL {
                return None;
            }
            let speed = [(a.normal[0] + c.normal[0]) / together, (a.normal[1] + c.normal[1]) / together];
            b.corners.push(Corner {
                at: *p,
                time: 0.0,
                speed,
                edges,
                previous: edges[0],
                next: first + (i + 1) % n,
                node: (first + i) as u32,
                reflex: turn < -1e-12,
                alive: true,
            });
        }
    }
    for c in 0..b.corners.len() {
        b.watch_edge(c);
        if b.corners[c].reflex {
            b.watch_corner(c);
        }
    }
    while let Some(e) = b.events.pop() {
        b.now = b.now.max(e.time);
        match e.what {
            What::Collapse(x, y) => b.collapse(x, y),
            What::Split(c, e) => b.split(c, e),
        }
    }
    if b.corners.iter().any(|c| c.alive) {
        return None;
    }
    let faces = ends.iter().enumerate().map(|(i, (from, to))| b.face(i, *from, *to));
    let faces = faces.collect::<Option<_>>()?;
    Some(Skeleton { points: b.points, faces })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(p: &[[f64; 3]], face: &[u32]) -> f64 {
        let at = |i: usize| p[face[i % face.len()] as usize];
        (0..face.len()).map(|i| (at(i)[0] * at(i + 1)[1] - at(i)[1] * at(i + 1)[0]) / 2.0).sum()
    }

    /// Every face is flat with a slope of one, and together they cover the polygon.
    fn check(outlines: &[Vec<V2>]) -> Skeleton {
        let s = skeleton(outlines).expect("a skeleton");
        let edges: Vec<(V2, V2)> =
            outlines.iter().flat_map(|o| (0..o.len()).map(|i| (o[i], o[(i + 1) % o.len()]))).collect();
        assert_eq!(edges.len(), s.faces.len());
        let mut sum = 0.0;
        for ((a, b), face) in edges.iter().zip(&s.faces) {
            let part = area(&s.points, face);
            assert!(part > 0.0);
            sum += part;
            let d = sub(*b, *a);
            for p in face.iter().map(|v| s.points[*v as usize]) {
                let from = sub([p[0], p[1]], *a);
                let height = (d[0] * from[1] - d[1] * from[0]) / length(d);
                assert!((height - p[2]).abs() < 1e-6, "{height} is not {}", p[2]);
            }
        }
        let whole: f64 = edges.iter().map(|(a, b)| (a[0] * b[1] - a[1] * b[0]) / 2.0).sum();
        assert!((sum - whole).abs() < 1e-6 * whole, "{sum} is not {whole}");
        s
    }

    fn top(s: &Skeleton) -> f64 {
        s.points.iter().map(|p| p[2]).fold(0.0, f64::max)
    }

    fn rectangle(x: f64, y: f64, w: f64, h: f64) -> Vec<V2> {
        vec![[x, y], [x + w, y], [x + w, y + h], [x, y + h]]
    }

    #[test]
    fn convex() {
        assert!((top(&check(&[rectangle(0.0, 0.0, 10.0, 10.0)])) - 5.0).abs() < 1e-9);
        let s = check(&[rectangle(1.0, 2.0, 10.0, 4.0)]);
        assert_eq!(s.points.len(), 6);
        assert!((top(&s) - 2.0).abs() < 1e-9);
        for n in 3..40 {
            let at = |i: usize| (i as f64 * std::f64::consts::TAU / n as f64).sin_cos();
            check(&[(0..n).map(|i| [at(i).1, at(i).0]).collect()]);
        }
    }

    #[test]
    fn symmetric_shapes_with_many_events_at_once() {
        let l = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 4.0], [4.0, 4.0], [4.0, 10.0], [0.0, 10.0]];
        check(&[l]);
        let plus: Vec<V2> = [
            [1, 0], [2, 0], [2, 1], [3, 1], [3, 2], [2, 2], [2, 3], [1, 3], [1, 2], [0, 2], [0, 1], [1, 1],
        ].iter().map(|p| p.map(f64::from)).collect();
        check(&[plus]);
        let t = vec![[0.0, 4.0], [0.0, 6.0], [-4.0, 6.0], [-4.0, 8.0], [6.0, 8.0], [6.0, 6.0], [2.0, 6.0], [2.0, 4.0]];
        check(&[t.into_iter().rev().collect()]);
        for n in 3..20 {
            let r = |i: usize| if i % 2 == 0 { 1.0 } else { 0.4 };
            let at = |i: usize| (i as f64 * std::f64::consts::PI / n as f64).sin_cos();
            check(&[(0..2 * n).map(|i| [r(i) * at(i).1, r(i) * at(i).0]).collect()]);
        }
    }

    #[test]
    fn holes() {
        let hole = |x, y, w, h| rectangle(x, y, w, h).into_iter().rev().collect::<Vec<_>>();
        check(&[rectangle(0.0, 0.0, 10.0, 10.0), hole(3.0, 3.0, 4.0, 4.0)]);
        check(&[rectangle(0.0, 0.0, 10.0, 6.0), hole(1.0, 2.0, 2.0, 1.0), hole(5.0, 1.5, 3.0, 3.0)]);
    }

    #[test]
    fn random_shapes() {
        let mut state = 1u64;
        let mut random = || {
            state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (state >> 40) as f64 / (1u64 << 24) as f64
        };
        for round in 0..400 {
            // Around a centre, so that the outline does not cross itself.
            let n = 5 + round % 60;
            let at = |i: usize| (i as f64 * std::f64::consts::TAU / n as f64).sin_cos();
            let points = (0..n).map(|i| {
                let r = 1.0 + 9.0 * random();
                [r * at(i).1, r * at(i).0]
            });
            check(&[points.collect()]);
        }
        // On a coarse grid, where many things happen at the same time.
        for _ in 0..400 {
            let (mut low, mut high) = (Vec::new(), Vec::new());
            for x in 0..8 {
                let (a, b) = ((random() * 4.0).floor(), 5.0 + (random() * 4.0).floor());
                low.extend([[x as f64, a], [x as f64 + 1.0, a]]);
                high.extend([[x as f64, b], [x as f64 + 1.0, b]]);
            }
            high.reverse();
            low.extend(high);
            low.dedup();
            // Without corners that do not turn.
            let n = low.len();
            let turns = |i: &usize| {
                let (a, b) = (sub(low[*i], low[(i + n - 1) % n]), sub(low[(i + 1) % n], low[*i]));
                a[0] * b[1] != a[1] * b[0]
            };
            check(&[(0..n).filter(turns).map(|i| low[i]).collect()]);
        }
    }
}
