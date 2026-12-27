//! Small vector helpers and bounding boxes.

use crate::Logged;
use cygnus_core::cat;
use cygnus_core::diag::{log_plain, Group};
use cygnus_core::math::{Matrix4, IDENTITY};

pub type V2 = [f64; 2];
pub type V3 = [f64; 3];

pub fn sub(a: V3, b: V3) -> V3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn add(a: V3, b: V3) -> V3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

pub fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

/// Unit length, or unchanged if it has none.
pub fn normalized(v: V3) -> V3 {
    let square = dot(v, v);
    if square > 0.0 { v.map(|x| x / square.sqrt()) } else { v }
}

pub fn apply(m: &Matrix4, v: V3) -> V3 {
    let row = |r: [f64; 4]| r[0] * v[0] + r[1] * v[1] + r[2] * v[2] + r[3];
    [row(m[0]), row(m[1]), row(m[2])]
}

/// Whether it turns shapes inside out.
pub fn mirrors(m: &Matrix4) -> bool {
    let row = |i: usize| [m[i][0], m[i][1], m[i][2]];
    dot(row(0), cross(row(1), row(2))) * m[3][3] < 0.0
}

pub fn translation(t: V3) -> Matrix4 {
    let mut m = IDENTITY;
    (0..3).for_each(|i| m[i][3] = t[i]);
    m
}

#[derive(Clone, Copy, Debug)]
pub struct Bounds {
    pub min: V3,
    pub max: V3,
}

impl Default for Bounds {
    fn default() -> Self {
        Bounds { min: [f64::INFINITY; 3], max: [f64::NEG_INFINITY; 3] }
    }
}

impl Bounds {
    pub fn of(points: impl IntoIterator<Item = V3>) -> Self {
        let mut b = Bounds::default();
        points.into_iter().for_each(|p| b.add(p));
        b
    }

    pub fn add(&mut self, p: V3) {
        for i in 0..3 {
            self.min[i] = self.min[i].min(p[i]);
            self.max[i] = self.max[i].max(p[i]);
        }
    }

    pub fn join(&mut self, other: &Bounds) {
        if !other.is_empty() {
            self.add(other.min);
            self.add(other.max);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.min[0] > self.max[0]
    }

    pub fn size(&self) -> V3 {
        sub(self.max, self.min)
    }

    pub fn center(&self) -> V3 {
        add(self.min, self.max).map(|x| x / 2.0)
    }
}

/// The scaling for `resize()`.
pub fn resizing(bounds: &Bounds, size: V3, auto: [bool; 3]) -> Logged<Matrix4> {
    let mut largest = 0;
    for i in 1..3 {
        if size[i] > size[largest] {
            largest = i;
        }
    }
    let mut scale = [1.0; 3];
    for i in 0..3 {
        if size[i] > 0.0 {
            let old = bounds.size()[i];
            if old == 0.0 {
                log_plain(Group::Warning, cat!("Resize in direction normal to flat object is not implemented"))?;
                return Ok(IDENTITY);
            }
            scale[i] = size[i] / old;
        }
    }
    let mut m = IDENTITY;
    for i in 0..3 {
        m[i][i] = if !auto[i] || size[i] > 0.0 { scale[i] } else { scale[largest] };
    }
    Ok(m)
}
