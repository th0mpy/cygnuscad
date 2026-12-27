//! Three-dimensional geometry as a list of faces.

use crate::tessellate;
use crate::vector::{add, apply, cross, dot, mirrors, sub, Bounds, V3};
use crate::Logged;
use cygnus_core::cat;
use cygnus_core::color::{Color, UNSET};
use cygnus_core::diag::{log_plain, Group};
use cygnus_core::math::Matrix4;
use std::collections::hash_map::{Entry, HashMap};

pub type Face = Vec<u32>;

#[derive(Clone, Debug)]
pub struct Mesh {
    pub vertices: Vec<V3>,
    /// Counterclockwise as seen from outside.
    pub faces: Vec<Face>,
    pub colors: Vec<Color>,
    /// For each face an index into `colors`, or -1. Empty if none has a color.
    pub face_colors: Vec<i32>,
    /// Known to have only triangles.
    pub triangular: bool,
    /// Whether it is convex, if known.
    pub convex: Option<bool>,
    pub convexity: i32,
}

impl Default for Mesh {
    fn default() -> Self {
        Mesh {
            vertices: Vec::new(),
            faces: Vec::new(),
            colors: Vec::new(),
            face_colors: Vec::new(),
            triangular: false,
            convex: None,
            convexity: 1,
        }
    }
}

/// Equal points get equal keys, also when they differ in the sign of a zero.
fn key(v: V3) -> [u64; 3] {
    v.map(|x| (x + 0.0).to_bits())
}

pub(crate) fn single(v: V3) -> [f32; 3] {
    v.map(|x| x as f32)
}

/// Newell's method. Its length is twice the area.
fn normal(face: &[u32], vertices: &[V3]) -> V3 {
    let mut n = [0.0; 3];
    for (i, a) in face.iter().enumerate() {
        let a = vertices[*a as usize];
        let b = vertices[face[(i + 1) % face.len()] as usize];
        n = add(n, [
            (a[1] - b[1]) * (a[2] + b[2]),
            (a[2] - b[2]) * (a[0] + b[0]),
            (a[0] - b[0]) * (a[1] + b[1]),
        ]);
    }
    n
}

impl Mesh {
    pub fn bounds(&self) -> Bounds {
        Bounds::of(self.vertices.iter().copied())
    }

    pub fn transform(&mut self, m: &Matrix4) {
        self.vertices.iter_mut().for_each(|v| *v = apply(m, *v));
        if mirrors(m) {
            self.faces.iter_mut().for_each(|f| f.reverse());
        }
    }

    pub fn set_color(&mut self, c: Color) {
        self.colors = vec![c];
        self.face_colors = vec![0; self.faces.len()];
    }

    pub fn without_colors(mut self) -> Mesh {
        self.colors.clear();
        self.face_colors.clear();
        self
    }

    pub fn color_of(&self, face: usize) -> Option<Color> {
        let i = *self.face_colors.get(face)?;
        self.colors.get(usize::try_from(i).ok()?).copied()
    }

    /// The same shape with only triangles. Points that are equal in single
    /// precision are treated as one.
    pub fn tessellated(&self) -> Logged<Mesh> {
        if self.triangular {
            return Ok(self.clone());
        }
        let vertex = |i: u32| single(self.vertices[i as usize]);
        let mut degenerate = false;
        let mut faces: Vec<(Face, i32)> = Vec::with_capacity(self.faces.len());
        let mut used = vec![false; self.vertices.len()];
        for (i, face) in self.faces.iter().enumerate() {
            if face.len() < 3 {
                degenerate = true;
                continue;
            }
            let mut clean: Face = Vec::with_capacity(face.len());
            for v in face {
                if clean.last().is_none_or(|l| vertex(*l) != vertex(*v)) {
                    clean.push(*v);
                }
            }
            let head = vertex(clean[0]);
            while clean.last().is_some_and(|l| vertex(*l) == head) {
                clean.pop();
            }
            if clean.len() >= 3 {
                clean.iter().for_each(|v| used[*v as usize] = true);
                faces.push((clean, self.face_colors.get(i).copied().unwrap_or(-1)));
            }
        }
        let mut result = Mesh {
            colors: self.colors.clone(),
            triangular: true,
            convex: self.convex,
            convexity: self.convexity,
            ..Default::default()
        };
        let mut index = vec![0; self.vertices.len()];
        for (i, v) in self.vertices.iter().enumerate().filter(|(i, _)| used[*i]) {
            index[i] = result.vertices.len() as u32;
            result.vertices.push(*v);
        }
        let points: Vec<_> = result.vertices.iter().map(|v| single(*v)).collect();
        for (mut face, color) in faces {
            face.iter_mut().for_each(|v| *v = index[*v as usize]);
            if face.len() == 3 {
                result.faces.push(face);
            } else {
                result.faces.extend(tessellate::face(&points, &face).iter().map(|t| t.to_vec()));
            }
            if !self.face_colors.is_empty() {
                result.face_colors.resize(result.faces.len(), color);
            }
        }
        if degenerate {
            log_plain(Group::Warning, cat!("PolySet has degenerate polygons"))?;
        }
        Ok(result)
    }

    /// Vertices and faces in a fixed order, so that equal shapes give equal files.
    pub fn sorted(&self) -> Mesh {
        let mut order: Vec<V3> = Vec::new();
        let mut index = HashMap::new();
        for v in self.faces.iter().flatten() {
            let v = self.vertices[*v as usize].map(|x| x + 0.0);
            index.entry(key(v)).or_insert_with(|| {
                order.push(v);
                0
            });
        }
        let compare = |a: &V3, b: &V3| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal);
        order.sort_by(compare);
        for (i, v) in order.iter().enumerate() {
            index.insert(key(*v), i as u32);
        }
        let mut faces: Vec<(Face, i32)> = Vec::with_capacity(self.faces.len());
        for (i, face) in self.faces.iter().enumerate() {
            let mut face: Face = face.iter().map(|v| index[&key(self.vertices[*v as usize])]).collect();
            let least = (0..face.len()).min_by_key(|i| face[*i]).unwrap_or(0);
            face.rotate_left(least);
            faces.push((face, self.face_colors.get(i).copied().unwrap_or(-1)));
        }
        faces.sort_by(|a, b| a.0.cmp(&b.0));
        let (faces, colors): (Vec<Face>, Vec<i32>) = faces.into_iter().unzip();
        Mesh {
            vertices: order,
            faces,
            colors: self.colors.clone(),
            face_colors: if self.face_colors.is_empty() { Vec::new() } else { colors },
            ..*self
        }
    }

    /// Joins vertices that are closer than a grid of the given size. Returns how
    /// many of the faces that are left turned over or lost their area.
    pub fn quantize(&mut self, resolution: f64) -> usize {
        let before = self.vertices.clone();
        let cell = |v: V3| v.map(|x| (x / resolution) as i64);
        let mut grid: HashMap<[i64; 3], u32> = HashMap::new();
        let mut align = |v: &mut V3| {
            let k = cell(*v);
            let mut found = grid.contains_key(&k).then_some(k);
            if found.is_none() {
                let mut nearest = i64::MAX;
                for i in 0..27 {
                    let d = [i / 9 - 1, i / 3 % 3 - 1, i % 3 - 1];
                    let near = [0, 1, 2].map(|j| k[j].saturating_add(d[j]));
                    let distance = d.iter().map(|x| x * x).sum();
                    if distance < nearest && grid.contains_key(&near) {
                        (nearest, found) = (distance, Some(near));
                    }
                }
            }
            let k = found.unwrap_or(k);
            let next = grid.len() as u32;
            let id = *grid.entry(k).or_insert(next);
            *v = k.map(|x| x as f64 * resolution);
            id
        };
        let had_colors = !self.face_colors.is_empty();
        let mut colors = Vec::new();
        let mut kept = Vec::new();
        for (i, face) in std::mem::take(&mut self.faces).into_iter().enumerate() {
            let ids: Vec<u32> = face.iter().map(|v| align(&mut self.vertices[*v as usize])).collect();
            let distinct = |i: &usize| ids[*i] != ids[(i + 1) % ids.len()];
            let face: Face = (0..face.len()).filter(distinct).map(|i| face[i]).collect();
            if face.len() >= 3 {
                kept.push(face);
                if had_colors {
                    colors.push(self.face_colors[i]);
                }
            }
        }
        (self.faces, self.face_colors) = (kept, colors);
        let spoiled = |f: &&Face| {
            let (old, new) = (normal(f, &before), normal(f, &self.vertices));
            old != [0.0; 3] && dot(old, new) <= 0.0
        };
        self.faces.iter().filter(spoiled).count()
    }

    /// Whether it is one closed shape without dents deeper than a tiny tolerance.
    pub fn is_convex(&self) -> bool {
        if let Some(known) = self.convex {
            return known;
        }
        if self.faces.is_empty() {
            return true;
        }
        let mut ids = HashMap::new();
        let faces: Vec<Vec<usize>> = self.faces.iter().map(|f| {
            f.iter().map(|v| {
                let next = ids.len();
                *ids.entry(key(self.vertices[*v as usize])).or_insert(next)
            }).collect()
        }).collect();
        let mut edges = HashMap::new();
        for (i, f) in faces.iter().enumerate() {
            for (j, a) in f.iter().enumerate() {
                if edges.insert((*a, f[(j + 1) % f.len()]), i).is_some() {
                    return false;
                }
            }
        }
        let vertices = &self.vertices;
        let mut seen = vec![false; faces.len()];
        let mut todo = vec![0];
        seen[0] = true;
        let mut count = 0;
        while let Some(i) = todo.pop() {
            count += 1;
            let n = normal(&self.faces[i], vertices);
            let origin = vertices[self.faces[i][0] as usize];
            let square = dot(n, n);
            for (j, a) in faces[i].iter().enumerate() {
                let Some(other) = edges.get(&(faces[i][(j + 1) % faces[i].len()], *a)).copied() else { return false };
                let outside = |v: &u32| {
                    let d = dot(n, sub(vertices[*v as usize], origin));
                    d > 0.0 && d * d > 1e-8 * square
                };
                if self.faces[other].iter().any(outside) {
                    return false;
                }
                if !std::mem::replace(&mut seen[other], true) {
                    todo.push(other);
                }
            }
        }
        count == faces.len()
    }

    /// Positive if the faces point outwards.
    pub fn signed_volume(&self) -> f64 {
        let corner = |v: u32| self.vertices[v as usize];
        let part = |f: &Face| {
            let fan = f.windows(2).skip(1);
            fan.map(|w| dot(corner(f[0]), cross(corner(w[0]), corner(w[1])))).sum::<f64>()
        };
        self.faces.iter().filter(|f| f.len() >= 3).map(part).sum::<f64>() / 6.0
    }
}

/// Collects faces and joins equal vertices.
#[derive(Default)]
pub struct Builder {
    mesh: Mesh,
    index: HashMap<[u64; 3], u32>,
}

impl Builder {
    pub fn vertex(&mut self, v: V3) -> u32 {
        match self.index.entry(key(v)) {
            Entry::Occupied(e) => *e.get(),
            Entry::Vacant(e) => {
                self.mesh.vertices.push(v);
                *e.insert(self.mesh.vertices.len() as u32 - 1)
            }
        }
    }

    /// Leaves out repeated points, and the whole face if fewer than three remain.
    pub fn add_face(&mut self, face: impl IntoIterator<Item = u32>, color: Color) {
        let mut clean: Face = Vec::new();
        for v in face {
            if clean.last() != Some(&v) && clean.first() != Some(&v) {
                clean.push(v);
            }
        }
        if clean.len() < 3 {
            return;
        }
        let m = &mut self.mesh;
        m.faces.push(clean);
        if color != UNSET {
            m.face_colors.resize(m.faces.len() - 1, -1);
            let i = m.colors.iter().position(|c| *c == color).unwrap_or(m.colors.len());
            if i == m.colors.len() {
                m.colors.push(color);
            }
            m.face_colors.push(i as i32);
        }
    }

    pub fn add_points(&mut self, points: &[V3]) {
        let face: Face = points.iter().map(|p| self.vertex(*p)).collect();
        self.add_face(face, UNSET);
    }

    pub fn add_mesh(&mut self, other: &Mesh) {
        for (i, face) in other.faces.iter().enumerate() {
            let face: Face = face.iter().map(|v| self.vertex(other.vertices[*v as usize])).collect();
            self.add_face(face, other.color_of(i).unwrap_or(UNSET));
        }
    }

    pub fn build(self) -> Mesh {
        let mut m = self.mesh;
        if !m.face_colors.is_empty() {
            m.face_colors.resize(m.faces.len(), -1);
        }
        m.triangular = m.faces.iter().all(|f| f.len() == 3);
        m
    }
}
