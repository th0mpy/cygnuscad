//! Two-dimensional geometry: outlines that may have holes.

use crate::vector::{Bounds, V2};
use crate::Logged;
use manifold_rust::linalg::Vec2;
use cygnus_core::cat;
use cygnus_core::diag::{log_plain, Group};

#[derive(Clone, Debug, Default)]
pub struct Outline {
    pub points: Vec<V2>,
    /// False for holes.
    pub positive: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Polygon {
    pub outlines: Vec<Outline>,
    /// Outlines do not intersect, and holes run clockwise.
    pub sanitized: bool,
    pub convexity: i32,
}

/// Rows of an affine transformation in the plane.
pub type Matrix2 = [[f64; 3]; 2];

pub fn apply(m: &Matrix2, v: V2) -> V2 {
    m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2])
}

pub fn determinant(m: &Matrix2) -> f64 {
    m[0][0] * m[1][1] - m[0][1] * m[1][0]
}

impl Polygon {
    /// A single outline that needs no cleaning.
    pub fn simple(points: Vec<V2>) -> Self {
        Polygon { outlines: vec![Outline { points, positive: true }], sanitized: true, convexity: 1 }
    }

    pub fn points(&self) -> impl Iterator<Item = V2> + '_ {
        self.outlines.iter().flat_map(|o| o.points.iter().copied())
    }

    pub fn bounds(&self) -> Bounds {
        Bounds::of(self.points().map(|p| [p[0], p[1], 0.0]))
    }

    pub fn transform(&mut self, m: &Matrix2) -> Logged<()> {
        if determinant(m) == 0.0 {
            self.outlines.clear();
            return log_plain(Group::Warning, cat!("Scaling a 2D object with 0 - removing object"));
        }
        let points = self.outlines.iter_mut().flat_map(|o| &mut o.points);
        points.for_each(|p| *p = apply(m, *p));
        Ok(())
    }

    pub fn resize(&mut self, size: V2, auto: [bool; 2]) -> Logged<()> {
        let old = self.bounds().size();
        let largest = (size[1] != 0.0 && size[1] > size[0]) as usize;
        let scale = |i: usize| if size[i] > 0.0 { size[i] / old[i] } else { 1.0 };
        let choose = |i: usize| scale(if !auto[i] || size[i] > 0.0 { i } else { largest });
        self.transform(&[[choose(0), 0.0, 0.0], [0.0, choose(1), 0.0]])
    }

    pub fn is_convex(&self) -> bool {
        let [outline] = self.outlines.as_slice() else { return self.outlines.is_empty() };
        let p = &outline.points;
        let edge = |i: usize| {
            let (a, b) = (p[i % p.len()], p[(i + 1) % p.len()]);
            [b[0] - a[0], b[1] - a[1]]
        };
        (0..p.len()).all(|i| {
            let (a, b) = (edge(i), edge(i + 1));
            a[0] * b[1] - a[1] * b[0] >= 0.0
        })
    }

    pub fn area(&self) -> f64 {
        let points: Vec<V2> = self.points().collect();
        let part = |t: &[u32; 3]| {
            let [a, b, c] = t.map(|i| points[i as usize]);
            ((b[0] - a[0]) * (c[1] - a[1]) - (b[1] - a[1]) * (c[0] - a[0])) / 2.0
        };
        self.triangulate().iter().map(part).sum()
    }

    /// Triangles between the points, which are numbered through all outlines.
    pub fn triangulate(&self) -> Vec<[u32; 3]> {
        let outline = |o: &Outline| o.points.iter().map(|p| Vec2::new(p[0], p[1])).collect();
        let contours = self.outlines.iter().map(outline).collect();
        let triangles = manifold_rust::polygon::triangulate(&contours, -1.0, true);
        triangles.iter().map(|t| [t.x as u32, t.y as u32, t.z as u32]).collect()
    }
}
