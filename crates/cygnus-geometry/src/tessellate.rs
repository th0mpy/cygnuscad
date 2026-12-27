//! Splits faces into triangles without moving or losing any edge, so that
//! neighbouring faces still fit together.

use std::collections::{BTreeMap, HashMap};
use tess2_rust::{ElementType, TessOption, Tessellator, WindingRule};

type Triangle = [u32; 3];
type Links = BTreeMap<u32, Vec<u32>>;

/// Directed edges that still need a triangle on their left.
#[derive(Default)]
struct Edges(HashMap<(u32, u32), u32>);

impl Edges {
    fn contains(&self, from: u32, to: u32) -> bool {
        self.0.contains_key(&(from, to))
    }

    /// Cancels the edge in the opposite direction if there is one.
    fn add(&mut self, from: u32, to: u32) {
        match self.0.get_mut(&(to, from)) {
            Some(n) if *n > 1 => *n -= 1,
            Some(_) => {
                self.0.remove(&(to, from));
            }
            None => *self.0.entry((from, to)).or_default() += 1,
        }
    }

    /// Takes a triangle away, which leaves its other sides to be filled.
    fn cover(&mut self, t: Triangle) {
        for i in 0..3 {
            self.add(t[(i + 1) % 3], t[i]);
        }
    }

    /// Fills whatever loops are left.
    fn fill_loops(&mut self, triangles: &mut Vec<Triangle>) {
        let (mut next, mut previous) = (Links::new(), Links::new());
        let mut edges: Vec<_> = self.0.iter().map(|(e, n)| (*e, *n)).collect();
        edges.sort_unstable();
        for ((from, to), n) in edges {
            for _ in 0..n {
                next.entry(from).or_default().push(to);
                previous.entry(to).or_default().push(from);
            }
        }
        let unlink = |links: &mut Links, from: u32, to: u32| {
            let Some(l) = links.get_mut(&from) else { return };
            if let Some(i) = l.iter().position(|x| *x == to) {
                l.remove(i);
            }
            if l.is_empty() {
                links.remove(&from);
            }
        };
        loop {
            let single = next.iter().find(|(_, l)| l.len() == 1).or(next.iter().next());
            let Some((v, n)) = single.map(|(v, l)| (*v, l[0])) else { return };
            let Some(p) = previous.get(&v).map(|l| l[0]) else { return };
            triangles.push([p, v, n]);
            self.cover([p, v, n]);
            if !next.get(&n).is_some_and(|l| l.contains(&p)) {
                next.entry(p).or_default().push(n);
                previous.entry(n).or_default().push(p);
            }
            for (a, after, before) in [(v, n, p), (p, v, n), (n, p, v)] {
                unlink(&mut next, a, after);
                unlink(&mut previous, a, before);
            }
        }
    }
}

/// Without repeated points, spikes and points that are not finite.
fn cleaned(points: &[[f32; 3]], face: &[u32]) -> Vec<u32> {
    let mut f = face.to_vec();
    let mut i = 0;
    while f.len() >= 3 && i < f.len() {
        let n = f.len();
        let (before, after) = (f[(i + n - 1) % n], f[(i + 1) % n]);
        if f[i] == after || points[f[i] as usize].iter().any(|x| !x.is_finite()) {
            f.remove(i);
        } else if before == after {
            let from = i.saturating_sub(1);
            f.drain(from..from + 2);
            i = from;
        } else {
            i += 1;
        }
    }
    f
}

/// Triangles that cover a face.
pub fn face(points: &[[f32; 3]], face: &[u32]) -> Vec<Triangle> {
    let face = cleaned(points, face);
    if face.len() < 3 {
        return Vec::new();
    }
    if let [a, b, c] = face[..] {
        return vec![[a, b, c]];
    }
    let mut edges = Edges::default();
    for (i, v) in face.iter().enumerate() {
        edges.add(*v, face[(i + 1) % face.len()]);
    }
    let mut t = Tessellator::new();
    t.set_option(TessOption::ConstrainedDelaunayTriangulation, true);
    let contour: Vec<f64> = face.iter().flat_map(|v| points[*v as usize]).map(f64::from).collect();
    t.add_contour(3, &contour);
    let mut triangles = Vec::new();
    if !t.tessellate(WindingRule::Odd, ElementType::Polygons, 3, 3, None) {
        return triangles;
    }
    for element in t.elements().chunks_exact(3) {
        // Points that were added at intersections have no original.
        let original = |e: u32| face.get(*t.vertex_indices().get(e as usize)? as usize).copied();
        let (Some(a), Some(b), Some(c)) = (original(element[0]), original(element[1]), original(element[2])) else {
            continue;
        };
        let mut triangle = [a, b, c];
        let sides = [(a, b), (b, c), (c, a)];
        if !sides.iter().any(|(a, b)| edges.contains(*a, *b)) && sides.iter().any(|(a, b)| edges.contains(*b, *a)) {
            triangle.reverse();
        }
        edges.cover(triangle);
        triangles.push(triangle);
    }
    edges.fill_loops(&mut triangles);
    triangles
}
