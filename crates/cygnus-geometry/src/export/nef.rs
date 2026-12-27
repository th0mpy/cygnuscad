//! Nef polyhedra as the CGAL library writes them ("Selective Nef Complex").
//!
//! Every corner of the solid is described by what a small sphere around it
//! would show: edges appear as points, faces as arcs, and the space between
//! them as areas. All numbers are exact.

use super::Mesh;
use crate::vector::{cross, dot, normalized, sub, V3};
use dashu_int::ops::{Gcd, UnsignedAbs};
use dashu_int::{IBig, UBig};
use cygnus_core::numfmt::stream;
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write;

type Whole3 = [IBig; 3];

/// A point on the sphere around a corner, where an edge leaves.
struct Edge {
    twin: usize,
    vertex: usize,
    /// The next point along the edge that the mesh had, for the direction.
    towards: usize,
    /// All arcs that start here.
    arcs: Vec<usize>,
}

/// An arc on the sphere around a corner, where a face is cut.
struct Arc {
    twin: usize,
    /// Neighbors around the same area of the sphere.
    before: usize,
    after: usize,
    source: usize,
    area: usize,
    /// Neighbors around the same side of a face.
    previous: usize,
    next: usize,
    facet: usize,
    /// A triangle of the face.
    triangle: usize,
}

/// One side of a face. The other one is at the index with the last bit changed.
struct Facet {
    outlines: Vec<usize>,
    volume: usize,
    triangle: usize,
}

struct Area {
    vertex: usize,
    outlines: Vec<usize>,
    volume: usize,
    filled: bool,
}

struct Volume {
    /// An area for every separate part of the border.
    shells: Vec<usize>,
    filled: bool,
}

#[derive(Default)]
struct Vertex {
    point: usize,
    edges: [usize; 2],
    arcs: [usize; 2],
    areas: [usize; 2],
}

pub struct Complex {
    points: Vec<V3>,
    /// The same points as multiples of 2^`exponent`.
    exact: Vec<Whole3>,
    exponent: i32,
    normals: Vec<Whole3>,
    corners: Vec<[usize; 3]>,
    vertices: Vec<Vertex>,
    edges: Vec<Edge>,
    facets: Vec<Facet>,
    volumes: Vec<Volume>,
    arcs: Vec<Arc>,
    areas: Vec<Area>,
}

struct Groups(Vec<usize>);

impl Groups {
    fn new(n: usize) -> Self {
        Groups((0..n).collect())
    }

    fn find(&mut self, mut i: usize) -> usize {
        while self.0[i] != i {
            self.0[i] = self.0[self.0[i]];
            i = self.0[i];
        }
        i
    }

    fn join(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        self.0[a.max(b)] = a.min(b);
    }
}

/// Mantissa and exponent.
fn parts(x: f64) -> (i64, i32) {
    let bits = x.to_bits();
    let raw = (bits >> 52 & 0x7ff) as i32;
    let fraction = (bits & ((1 << 52) - 1)) as i64;
    let (mut m, mut e) = if raw == 0 { (fraction, -1074) } else { (fraction | 1 << 52, raw - 1075) };
    if m == 0 {
        return (0, 0);
    }
    let zeros = m.trailing_zeros();
    m >>= zeros;
    e += zeros as i32;
    (if x < 0.0 { -m } else { m }, e)
}

fn difference(a: &Whole3, b: &Whole3) -> Whole3 {
    [0, 1, 2].map(|i| &a[i] - &b[i])
}

fn product(a: &Whole3, b: &Whole3) -> Whole3 {
    [(1, 2), (2, 0), (0, 1)].map(|(i, j)| &a[i] * &b[j] - &a[j] * &b[i])
}

fn inner(a: &Whole3, b: &Whole3) -> IBig {
    &a[0] * &b[0] + &a[1] * &b[1] + &a[2] * &b[2]
}

fn is_zero(v: &[IBig]) -> bool {
    v.iter().all(|x| *x == IBig::ZERO)
}

fn reduce<const N: usize>(v: [IBig; N]) -> [IBig; N] {
    let mut common = UBig::ZERO;
    for x in &v {
        if *x != IBig::ZERO {
            common = if common == UBig::ZERO { x.clone().unsigned_abs() } else { common.gcd(x.clone().unsigned_abs()) };
        }
    }
    if common <= UBig::ONE {
        return v;
    }
    let common = IBig::from(common);
    v.map(|x| x / &common)
}

fn list<const N: usize>(v: &[IBig; N]) -> String {
    v.iter().map(IBig::to_string).collect::<Vec<_>>().join(" ")
}

fn opposite<const N: usize>(v: [IBig; N], change: bool) -> [IBig; N] {
    if change { v.map(|x| -x) } else { v }
}

/// Removes triangles without area. `None` if that is not possible.
fn clean(mut corners: Vec<[usize; 3]>, exact: &[Whole3]) -> Option<Vec<[usize; 3]>> {
    corners.retain(|t| t[0] != t[1] && t[1] != t[2] && t[2] != t[0]);
    let flat = |t: &[usize; 3]| {
        is_zero(&product(&difference(&exact[t[1]], &exact[t[0]]), &difference(&exact[t[2]], &exact[t[0]])))
    };
    for _ in 0..=corners.len() {
        let Some(i) = corners.iter().position(flat) else {
            // Two triangles back to back have nothing between them.
            let turned = |t: &[usize; 3]| {
                let first = (0..3).min_by_key(|i| t[*i]).unwrap_or(0);
                [t[first], t[(first + 1) % 3], t[(first + 2) % 3]]
            };
            let mut open: HashMap<[usize; 3], Vec<usize>> = HashMap::new();
            let mut gone = vec![false; corners.len()];
            for (i, t) in corners.iter().enumerate() {
                let t = turned(t);
                match open.get_mut(&[t[0], t[2], t[1]]).and_then(Vec::pop) {
                    Some(other) => (gone[i], gone[other]) = (true, true),
                    None => open.entry(t).or_default().push(i),
                }
            }
            let mut gone = gone.into_iter();
            corners.retain(|_| gone.next() != Some(true));
            return Some(corners);
        };
        // The middle point divides the neighbor at the longest side.
        let t = corners[i];
        let middle = (0..3).find(|k| {
            let to = |j: usize| difference(&exact[t[(k + j) % 3]], &exact[t[*k]]);
            inner(&to(1), &to(2)) < IBig::ZERO
        })?;
        let [b, c, a] = [0, 1, 2].map(|j| t[(middle + j) % 3]);
        let side = |o: &[usize; 3]| (0..3).find(|k| o[*k] == a && o[(k + 1) % 3] == c);
        let (n, k) = corners.iter().enumerate().find_map(|(n, o)| (n != i).then(|| side(o).map(|k| (n, k)))?)?;
        let d = corners[n][(k + 2) % 3];
        corners[i] = [a, b, d];
        corners[n] = [b, c, d];
        let mut both = [i, n];
        both.sort();
        for i in both.into_iter().rev().filter(|_| d == b) {
            corners.swap_remove(i);
        }
    }
    None
}

impl Complex {
    /// The triangles have to form closed surfaces. `None` if they do not.
    pub fn new(mesh: &Mesh) -> Option<Complex> {
        let mut known: HashMap<[u64; 3], usize> = HashMap::new();
        let mut points = Vec::new();
        let mut index = Vec::new();
        for v in &mesh.vertices {
            index.push(*known.entry(v.map(|x| (x + 0.0).to_bits())).or_insert_with(|| {
                points.push(*v);
                points.len() - 1
            }));
        }
        let split: Vec<_> = points.iter().map(|p| p.map(parts)).collect();
        let exponent = split.iter().flatten().filter(|p| p.0 != 0).map(|p| p.1).min().unwrap_or(0);
        let whole = |(m, e): (i64, i32)| if m == 0 { IBig::ZERO } else { IBig::from(m) << (e - exponent) as usize };
        let exact: Vec<Whole3> = split.into_iter().map(|p| p.map(whole)).collect();
        let corners = mesh.faces.iter().map(|f| [0, 1, 2].map(|i| index[f[i] as usize])).collect();
        let corners = clean(corners, &exact)?;
        let normal = |t: &[usize; 3]| {
            let side = |i: usize| difference(&exact[t[i]], &exact[t[0]]);
            reduce(product(&side(1), &side(2)))
        };
        let normals = corners.iter().map(normal).collect();
        let mut c = Complex {
            points, exact, exponent, normals, corners,
            vertices: Vec::new(), edges: Vec::new(), facets: Vec::new(),
            volumes: Vec::new(), arcs: Vec::new(), areas: Vec::new(),
        };
        let regions = c.find_corners()?;
        c.find_areas();
        c.find_volumes(&regions);
        Some(c)
    }

    pub fn counts(&self) -> super::NefCounts {
        super::NefCounts {
            simple: self.edges.iter().all(|e| e.arcs.len() == 2)
                && self.vertices.iter().all(|v| v.areas[1] == v.areas[0] + 1),
            vertices: self.vertices.len(),
            edges: self.edges.len() / 2,
            facets: self.facets.len() / 2,
            volumes: self.volumes.len(),
        }
    }

    /// Sides of triangles are numbered; side 3t + k goes from corner k to the next.
    fn from(&self, side: usize) -> usize {
        self.corners[side / 3][side % 3]
    }

    fn to(&self, side: usize) -> usize {
        self.corners[side / 3][(side % 3 + 1) % 3]
    }

    /// Fills in vertices, edges, facets and the arcs along each facet. Gives the
    /// facet of every triangle.
    fn find_corners(&mut self) -> Option<Vec<usize>> {
        let after = |side: usize| if side % 3 == 2 { side - 2 } else { side + 1 };
        let sides = self.corners.len() * 3;
        let mut between: HashMap<[usize; 2], [Vec<usize>; 2]> = HashMap::new();
        for s in 0..sides {
            let (a, b) = (self.from(s), self.to(s));
            between.entry([a.min(b), a.max(b)]).or_default()[usize::from(a > b)].push(s);
        }
        if between.values().any(|[a, b]| a.len() != b.len()) {
            return None;
        }

        // Points where separate surfaces touch, and ends of edges with more than two faces.
        let mut touching = vec![false; self.points.len()];
        let mut fans = Groups::new(sides);
        for (ends, [a, b]) in &between {
            for p in ends {
                let corner = |s: &usize| if self.from(*s) == *p { *s } else { after(*s) };
                let first = corner(&a[0]);
                a.iter().chain(b).for_each(|s| fans.join(first, corner(s)));
                touching[*p] |= a.len() > 1;
            }
        }
        let mut fan_of = vec![None; self.points.len()];
        for s in 0..sides {
            let fan = fans.find(s);
            let p = self.from(s);
            touching[p] |= *fan_of[p].get_or_insert(fan) != fan;
        }

        // Sides where two different faces meet, and the neighbor at the others.
        let near = |s: usize| self.corners[s / 3].iter().any(|p| touching[*p]);
        let mut twin = vec![None; sides];
        let mut regions = Groups::new(self.corners.len());
        let mut neighbors = vec![Vec::new(); self.points.len()];
        let mut ordered: Vec<_> = between.iter().collect();
        ordered.sort();
        for (ends, [a, b]) in ordered {
            let (s, t) = (a[0], b[0]);
            if a.len() == 1 && !near(s) && !near(t) && self.normals[s / 3] == self.normals[t / 3] {
                (twin[s], twin[t]) = (Some(t), Some(s));
                regions.join(s / 3, t / 3);
            } else {
                neighbors[ends[0]].push(ends[1]);
                neighbors[ends[1]].push(ends[0]);
            }
        }
        let regions: Vec<usize> = (0..self.corners.len()).map(|t| regions.find(t)).collect();

        // Points in the middle of a straight edge are left out.
        let straight = |p: usize| {
            let [a, b] = neighbors[p][..] else { return false };
            let (a, b) = (difference(&self.exact[a], &self.exact[p]), difference(&self.exact[b], &self.exact[p]));
            !touching[p] && is_zero(&product(&a, &b)) && inner(&a, &b) < IBig::ZERO
        };
        let straight: Vec<bool> = (0..self.points.len()).map(straight).collect();
        let mut edge_at: HashMap<[usize; 2], usize> = HashMap::new();
        for p in (0..self.points.len()).filter(|p| !neighbors[*p].is_empty() && !straight[*p]) {
            let first = self.edges.len();
            for n in &neighbors[p] {
                edge_at.insert([p, *n], self.edges.len());
                self.edges.push(Edge { twin: 0, vertex: self.vertices.len(), towards: *n, arcs: Vec::new() });
            }
            self.vertices.push(Vertex { point: p, edges: [first, self.edges.len() - 1], ..Default::default() });
        }
        for e in 0..self.edges.len() {
            let mut from = self.vertices[self.edges[e].vertex].point;
            let mut to = self.edges[e].towards;
            while straight[to] {
                let next = neighbors[to][usize::from(neighbors[to][0] == from)];
                (from, to) = (to, next);
            }
            self.edges[e].twin = *edge_at.get(&[to, from])?;
        }

        // The side that follows around the same face.
        let following = |side: usize| {
            let mut s = after(side);
            while let Some(t) = twin[s] {
                s = after(t);
            }
            s
        };
        let mut at_vertex: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for s in (0..sides).filter(|s| twin[*s].is_none() && !straight[self.to(*s)]) {
            at_vertex.entry(self.to(s)).or_default().push(s);
        }
        let mut facet_of: HashMap<usize, usize> = HashMap::new();
        let mut arc_at: HashMap<usize, usize> = HashMap::new();
        for v in 0..self.vertices.len() {
            let p = self.vertices[v].point;
            let first = self.arcs.len();
            for s in at_vertex.get(&p)? {
                let region = regions[s / 3];
                let count = facet_of.len();
                let facet = *facet_of.entry(region).or_insert(2 * count);
                if facet == self.facets.len() {
                    let side = || Facet { outlines: Vec::new(), volume: 0, triangle: region };
                    self.facets.extend([side(), side()]);
                }
                let a = self.arcs.len();
                arc_at.insert(*s, a);
                let ends = [self.from(*s), self.to(following(*s))].map(|n| edge_at.get(&[p, n]).copied());
                for (i, source) in ends.into_iter().enumerate() {
                    let source = source?;
                    self.edges[source].arcs.push(a + i);
                    self.arcs.push(Arc {
                        twin: a + 1 - i, before: 0, after: 0, source, area: 0, previous: 0, next: 0,
                        facet: facet + i, triangle: region,
                    });
                }
            }
            self.vertices[v].arcs = [first, self.arcs.len() - 1];
        }
        let mut order: Vec<_> = arc_at.iter().map(|(s, a)| (*a, *s)).collect();
        order.sort();
        for (a, s) in order {
            let mut to = following(s);
            while straight[self.to(to)] {
                to = following(to);
            }
            let b = arc_at[&to];
            (self.arcs[a].next, self.arcs[b].previous) = (b, a);
            (self.arcs[b + 1].next, self.arcs[a + 1].previous) = (a + 1, b + 1);
        }
        let mut seen = vec![false; self.arcs.len()];
        for a in 0..self.arcs.len() {
            if !seen[a] {
                self.facets[self.arcs[a].facet].outlines.push(a);
                let mut b = a;
                while !seen[b] {
                    seen[b] = true;
                    b = self.arcs[b].next;
                }
            }
        }
        Some(regions.iter().map(|r| facet_of[r]).collect())
    }

    /// The center of the circle that the arc is on, on its left side.
    fn circle(&self, a: usize) -> V3 {
        let t = self.corners[self.arcs[a].triangle];
        let n = normalized(cross(sub(self.points[t[1]], self.points[t[0]]), sub(self.points[t[2]], self.points[t[0]])));
        if self.arcs[a].facet % 2 == 0 { n.map(|x| -x) } else { n }
    }

    fn direction(&self, e: usize) -> V3 {
        let e = &self.edges[e];
        normalized(sub(self.points[e.towards], self.points[self.vertices[e.vertex].point]))
    }

    /// The angle around an edge at which something lies, counterclockwise.
    fn angle(&self, e: usize, v: V3) -> f64 {
        let axis = self.direction(e);
        let least = (0..3).fold(0, |a, i| if axis[i].abs() < axis[a].abs() { i } else { a });
        let x = normalized(cross(axis, [0, 1, 2].map(|i| f64::from(i == least))));
        dot(v, cross(axis, x)).atan2(dot(v, x))
    }

    fn arc_angle(&self, a: usize) -> f64 {
        let e = self.arcs[a].source;
        self.angle(e, cross(self.circle(a), self.direction(e)))
    }

    /// The areas of every sphere.
    fn find_areas(&mut self) {
        for e in 0..self.edges.len() {
            let mut arcs = std::mem::take(&mut self.edges[e].arcs);
            if arcs.len() > 2 {
                let mut angles: Vec<_> = arcs.iter().map(|a| (self.arc_angle(*a), *a)).collect();
                angles.sort_by(|a, b| a.0.total_cmp(&b.0));
                arcs = angles.into_iter().map(|a| a.1).collect();
            }
            for (i, a) in arcs.iter().enumerate() {
                let arriving = self.arcs[*a].twin;
                let leaving = arcs[(i + arcs.len() - 1) % arcs.len()];
                self.arcs[arriving].after = leaving;
                self.arcs[leaving].before = arriving;
            }
            self.edges[e].arcs = arcs;
        }
        for v in 0..self.vertices.len() {
            let [first, last] = self.vertices[v].arcs;
            let count = last + 1 - first;
            // Arcs around the same area, and arcs that hang together.
            let mut around = Groups::new(count);
            let mut connected = Groups::new(count);
            for a in first..=last {
                around.join(a - first, self.arcs[a].after - first);
                connected.join(a - first, self.arcs[a].after - first);
                connected.join(a - first, self.arcs[a].twin - first);
            }
            let outline: Vec<usize> = (0..count).map(|a| around.find(a)).collect();
            let mut parts: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
            (0..count).for_each(|a| parts.entry(connected.find(a)).or_default().push(first + a));
            let parts: Vec<Vec<usize>> = parts.into_values().collect();
            if parts.len() > 1 {
                // Where each part lies as seen from each other part.
                let place = |from: &Vec<usize>, of: &Vec<usize>| {
                    outline[self.locate(from, self.direction(self.arcs[of[0]].source)) - first]
                };
                let places: Vec<Vec<usize>> =
                    parts.iter().map(|p| parts.iter().map(|q| place(p, q)).collect()).collect();
                for i in 0..parts.len() {
                    for j in 0..i {
                        if (0..parts.len()).all(|k| k == i || k == j || places[k][i] == places[k][j]) {
                            around.join(places[i][j], places[j][i]);
                        }
                    }
                }
            }
            let start = self.areas.len();
            let mut area_of: HashMap<usize, usize> = HashMap::new();
            let mut listed = vec![false; count];
            for a in 0..count {
                let area = *area_of.entry(around.find(a)).or_insert(self.areas.len());
                if area == self.areas.len() {
                    let filled = self.arcs[first + a].facet % 2 == 0;
                    self.areas.push(Area { vertex: v, outlines: Vec::new(), volume: 0, filled });
                }
                self.arcs[first + a].area = area;
                if !std::mem::replace(&mut listed[outline[a]], true) {
                    self.areas[area].outlines.push(first + a);
                }
            }
            self.vertices[v].areas = [start, self.areas.len() - 1];
        }
    }

    /// An arc that has the area with the point `p` on its left.
    fn locate(&self, arcs: &[usize], p: V3) -> usize {
        let mut best = (f64::NEG_INFINITY, arcs[0]);
        for a in arcs {
            let e = self.arcs[*a].source;
            let from = self.direction(e);
            let near = dot(from, p);
            if near > best.0 {
                let angle = self.angle(e, p);
                let turn = |a: &usize| (angle - self.arc_angle(*a)).rem_euclid(std::f64::consts::TAU);
                let left = self.edges[e].arcs.iter().min_by(|a, b| turn(a).total_cmp(&turn(b)));
                best = (near, left.copied().unwrap_or(*a));
            }
            let c = self.circle(*a);
            let height = dot(p, c);
            let side = cross(c, from);
            let turn = |v: V3| dot(v, side).atan2(dot(v, from)).rem_euclid(std::f64::consts::TAU);
            let to = self.direction(self.arcs[self.arcs[*a].twin].source);
            let near = (1.0 - height * height).max(0.0).sqrt();
            if turn(p) > 0.0 && turn(p) < turn(to) && near > best.0 {
                best = (near, if height > 0.0 { *a } else { self.arcs[*a].twin });
            }
        }
        best.1
    }

    fn find_volumes(&mut self, facet_of: &[usize]) {
        let mut shells = Groups::new(self.areas.len());
        // For each side of a face an area next to it.
        let mut beside: Vec<Option<usize>> = vec![None; self.facets.len()];
        for a in &self.arcs {
            let facet = a.facet ^ 1;
            let first = *beside[facet].get_or_insert(a.area);
            shells.join(first, a.area);
        }
        let shell: Vec<usize> = (0..self.areas.len()).map(|a| shells.find(a)).collect();
        let shell_of = |facet: usize| shell[beside[facet].unwrap_or(0)];
        let mut content: BTreeMap<usize, f64> = BTreeMap::new();
        for (t, facet) in self.corners.iter().zip(facet_of) {
            let [a, b, c] = t.map(|p| sub(self.points[p], self.points[self.corners[0][0]]));
            let v = dot(a, cross(b, c));
            *content.entry(shell_of(*facet)).or_default() += v;
            *content.entry(shell_of(*facet + 1)).or_default() -= v;
        }
        // Shells around a space of their own, and shells that are holes in another space.
        self.volumes.push(Volume { shells: Vec::new(), filled: false });
        let mut volume_of: HashMap<usize, usize> = HashMap::new();
        for (s, _) in content.iter().filter(|c| *c.1 < 0.0) {
            volume_of.insert(*s, self.volumes.len());
            self.volumes.push(Volume { shells: vec![*s], filled: self.areas[*s].filled });
        }
        const RAY: V3 = [0.5377, 0.6229, 0.5682];
        let mut outside: HashMap<usize, Option<usize>> = HashMap::new();
        for (s, _) in content.iter().filter(|c| *c.1 >= 0.0) {
            let points = self.areas.iter().zip(&shell).filter(|a| a.1 == s).map(|a| self.points[self.vertices[a.0.vertex].point]);
            let Some(top) = points.max_by(|a, b| dot(*a, RAY).total_cmp(&dot(*b, RAY))) else { continue };
            let mut hit = (f64::INFINITY, None);
            for (t, facet) in self.corners.iter().zip(facet_of) {
                let [a, b, c] = t.map(|p| sub(self.points[p], top));
                let n = cross(sub(b, a), sub(c, a));
                let slope = dot(n, RAY);
                let distance = dot(n, a) / slope;
                let signs = [(a, b), (b, c), (c, a)].map(|(a, b)| dot(cross(a, b), RAY) * slope.signum() >= 0.0);
                if distance > 1e-9 && distance < hit.0 && signs == [true; 3] {
                    hit = (distance, Some(shell_of(if slope < 0.0 { *facet } else { *facet + 1 })));
                }
            }
            outside.insert(*s, hit.1);
        }
        for s in content.keys().filter(|s| !volume_of.contains_key(s)) {
            let mut at = Some(*s);
            for _ in 0..content.len() {
                match at {
                    Some(a) if !volume_of.contains_key(&a) => at = outside.get(&a).copied().flatten(),
                    _ => break,
                }
            }
            let volume = at.and_then(|a| volume_of.get(&a).copied()).unwrap_or(0);
            self.volumes[volume].shells.push(*s);
        }
        let mut volume_of = HashMap::new();
        for (i, v) in self.volumes.iter().enumerate() {
            v.shells.iter().for_each(|s| _ = volume_of.insert(*s, i));
        }
        for (a, s) in self.areas.iter_mut().zip(&shell) {
            a.volume = volume_of[s];
        }
        for (f, b) in self.facets.iter_mut().zip(beside) {
            f.volume = b.map_or(0, |b| self.areas[b].volume);
        }
    }

    fn exact_point(&self, vertex: usize) -> [IBig; 4] {
        let [x, y, z] = self.exact[self.vertices[vertex].point].clone();
        let shift = self.exponent.unsigned_abs() as usize;
        if self.exponent < 0 {
            reduce([x, y, z, IBig::ONE << shift])
        } else {
            [x << shift, y << shift, z << shift, IBig::ONE]
        }
    }

    fn exact_direction(&self, edge: usize) -> Whole3 {
        let e = &self.edges[edge];
        reduce(difference(&self.exact[e.towards], &self.exact[self.vertices[e.vertex].point]))
    }

    fn exact_circle(&self, arc: usize) -> [IBig; 4] {
        let a = &self.arcs[arc];
        let [x, y, z] = self.normals[a.triangle].clone();
        opposite([x, y, z, IBig::ZERO], a.facet % 2 == 0)
    }

    fn exact_plane(&self, facet: usize) -> [IBig; 4] {
        let t = self.facets[facet].triangle;
        let n = &self.normals[t];
        let d = -inner(n, &self.exact[self.corners[t][0]]);
        let shift = self.exponent.unsigned_abs() as usize;
        let [x, y, z] = n.clone();
        let plane = if self.exponent < 0 {
            [x << shift, y << shift, z << shift, d]
        } else {
            [x, y, z, d << shift]
        };
        opposite(reduce(plane), facet % 2 == 1)
    }

    pub fn write(&self) -> String {
        let mut o = format!(
            "Selective Nef Complex\nstandard\nvertices   {}\nhalfedges  {}\nfacets     {}\nvolumes    {}\n\
             shalfedges {}\nshalfloops 0\nsfaces     {}\n",
            self.vertices.len(), self.edges.len(), self.facets.len(), self.volumes.len(), self.arcs.len(), self.areas.len()
        );
        let all = |l: &[usize]| l.iter().map(|i| format!("{i} ")).collect::<String>();
        for (i, v) in self.vertices.iter().enumerate() {
            let ranges = [v.edges, v.arcs, v.areas].map(|r| format!("{} {}, ", r[0], r[1])).concat();
            _ = writeln!(o, "{i} {{ {ranges}-2 | {} }} 1", list(&self.exact_point(i)));
        }
        for (i, e) in self.edges.iter().enumerate() {
            let direction = list(&self.exact_direction(i));
            _ = writeln!(o, "{i} {{ {}, {}, 0 {} | {direction} 1 }} 1", e.twin, e.vertex, e.arcs[0]);
        }
        for (i, f) in self.facets.iter().enumerate() {
            let plane = list(&self.exact_plane(i));
            _ = writeln!(o, "{i} {{ {}, {}, , {} | {plane} }} 1", i ^ 1, all(&f.outlines), f.volume);
        }
        for (i, v) in self.volumes.iter().enumerate() {
            _ = writeln!(o, "{i} {{ {}}} {}", all(&v.shells), u8::from(v.filled));
        }
        for (i, a) in self.arcs.iter().enumerate() {
            let circle = list(&self.exact_circle(i));
            _ = writeln!(
                o, "{i} {{ {}, {}, {}, {}, {}, {}, {}, {} | {circle} }} 1",
                a.twin, a.before, a.after, a.source, a.area, a.previous, a.next, a.facet
            );
        }
        for (i, a) in self.areas.iter().enumerate() {
            _ = writeln!(o, "{i} {{ {}, {}, , , {} }} {}", a.vertex, all(&a.outlines), a.volume, u8::from(a.filled));
        }
        o + "/* end Selective Nef complex */\n"
    }

    /// A drawing with everything that is known about the solid as comments.
    pub fn debug(&self) -> String {
        const SIZE: f64 = 480.0;
        let text = |v: V3| v.map(stream).join(",");
        let at = |v: usize| self.points[self.vertices[v].point];
        let to = |e: usize| text(self.exact_direction(e).map(|x| x.to_f64().value()));
        let mut o = format!(
            "<!--CGAL_Nef_polyhedron3 dump begin-->\n<svg width='{SIZE}px' height='{SIZE}px' \
             xmlns='http://www.w3.org/2000/svg' version='1.1'>\n\
             <!-- please do not write code depending on this format -->\n\
             <!-- it is for debugging only and subject to change  -->\n\n <!-- border -->\n  \
             <polyline points='0,0 480,0 480,480 0,480' style='fill:none;stroke:black' />\n <!-- /border -->\n\
             \t<style type='text/css'>\n"
        );
        for kind in ["f0_b1_m0", "f0_b1_m1", "f0_b0_m0", "f0_b0_m1", "f1_b1_m0", "f1_b1_m1", "f1_b0_m0", "f1_b0_m1"] {
            let color = if kind.contains("b1") { "gold" } else { "green" };
            _ = writeln!(o, "\t.halfedge_{kind} {{ stroke: {color}; stroke-width: 0.05px }} ");
        }
        let simple = self.edges.iter().all(|e| e.arcs.len() == 2)
            && self.vertices.iter().all(|v| v.areas[1] - v.areas[0] == 1);
        _ = write!(
            o, "\t</style>\n <!-- axes -->\n  \
             <polyline points='10,455 10,475 10,465 18,465 2,465 10,465 14,461 6,469 10,465' \
             style='fill:none;stroke:black;' />\n <!-- /axes -->\n\n<!-- CGAL Nef Polyhedron data\
             \nnumber of vertices {}\nnumber of halfedges {}\nnumber of edges {}\nnumber of halffacets {}\
             \nnumber of facets {}\nnumber of volumes {}\nis_simple()? {}\nis_valid()? 1\n -->\n\
             <!-- CGAL Nef Polyhedron sphere map: -->\n<!-- sphere map begin -->\n",
            self.vertices.len(), self.edges.len(), self.edges.len() / 2, self.facets.len(), self.facets.len() / 2,
            self.volumes.len(), u8::from(simple)
        );
        for (i, v) in self.vertices.iter().enumerate() {
            let areas = &self.areas[v.areas[0]..=v.areas[1]];
            let outlines: usize = areas.iter().map(|a| a.outlines.len()).sum();
            // Each further part adds one outline to an area that is there already.
            let connected = 1 + outlines - areas.len();
            _ = write!(
                o, "<!-- vertex sphere map begin. vertex counter is {}\n     vertex coordinates: {}-->\n  \
                 vertex sphere map info\n  number of svertices: {}\n  number of shalfedges: {}\n  \
                 number of shalfloops: 0\n  number of sfaces: {}\n  number of sface cycles: {outlines}\n  \
                 connected_components: {connected}\n  integrity check...(asserts if not OK)\n",
                i + 1, text(at(i)), v.edges[1] + 1 - v.edges[0], v.arcs[1] + 1 - v.arcs[0], areas.len()
            );
            for (n, a) in areas.iter().enumerate() {
                _ = writeln!(o, " the sface cycles of sface {n} start with an");
                for a in &a.outlines {
                    let a = &self.arcs[*a];
                    _ = writeln!(o, "  shalfedge from {} to {}", to(a.source), to(self.arcs[a.twin].source));
                }
            }
            o += "\n  vertex sphere map end -->\n";
        }
        o += "<!-- sphere map end -->\n";

        let bounds = crate::vector::Bounds::of((0..self.vertices.len()).map(at));
        let largest = bounds.size().into_iter().fold(0.0, f64::max);
        let project = |p: V3| {
            let [x, y, z] = sub(p, bounds.center()).map(|x| x / largest * SIZE);
            [SIZE / 2.0 + x / 1.618 + y / 3.2, SIZE / 2.0 - z / 1.618 - y / 3.2].map(stream)
        };
        let mut shells = Groups::new(self.areas.len());
        let mut first = vec![None; self.facets.len()];
        for a in &self.arcs {
            shells.join(*first[a.facet ^ 1].get_or_insert(a.area), a.area);
        }
        for v in &self.volumes {
            _ = write!(o, " <!--Volume begin-->\n  <!--Mark: {}-->\n", u8::from(v.filled));
            for shell in &v.shells {
                o += "  <!--Shell begin-->\n";
                let root = shells.find(*shell);
                for (i, f) in self.facets.iter().enumerate() {
                    if first[i].map(|a| shells.find(a)) != Some(root) {
                        continue;
                    }
                    o += "  <!-- Halffacet visit. Mark: 1 -->\n";
                    for (n, start) in f.outlines.iter().enumerate() {
                        let kind = if n == 0 { "Body" } else { "Hole" };
                        _ = write!(o, "   <!-- Halffacet cycle begin: -->\n    <!-- {kind} contour:--> \n");
                        let mut a = *start;
                        loop {
                            let e = &self.edges[self.arcs[a].source];
                            let (from, to) = (at(e.vertex), at(self.edges[e.twin].vertex));
                            let ([x1, y1], [x2, y2]) = (project(from), project(to));
                            _ = write!(
                                o, "     <!-- {} -->\n     <line x1='{x1}' y1='{y1}' x2='{x2}' y2='{y2}'  \
                                 stroke='gold' />\n", text(from)
                            );
                            a = self.arcs[a].next;
                            if a == *start {
                                break;
                            }
                        }
                        o += "   <!-- Halffacet cycle end -->\n";
                    }
                    o += "  <!-- Halffacet visit end -->\n";
                }
                for (i, a) in self.areas.iter().enumerate() {
                    if shells.find(i) == root {
                        _ = writeln!(o, "     <!-- vertex {} -->\n  <!-- sface --> ", text(at(a.vertex)));
                    }
                }
                o += "  <!--Shell end-->\n";
            }
            o += " <!--Volume end-->\n";
        }
        (o + "<!--CGAL_Nef_polyhedron3 dump end-->\n</svg>").replace('\'', "\"")
    }
}
