//! The camera, and what is drawn besides the design: axes, scales and crosshairs.

use crate::hershey;
use crate::scheme::Scheme;
use cygnus_core::camera::{Camera, Projection};
use cygnus_core::color::Color;
use cygnus_core::math::{multiply, rotation, tan, Matrix4, IDENTITY};
use cygnus_core::numfmt::stream;
use cygnus_geometry::vector::translation;

/// A corner of something flat, in the coordinates of the image from -1 to 1.
#[derive(Clone, Copy, Debug)]
pub struct Flat {
    pub position: [f32; 3],
    pub color: Color,
}

/// Lines to draw, as thin rectangles. Coordinates given are homogeneous.
pub struct Lines {
    size: [f64; 2],
    pub corners: Vec<Flat>,
}

fn transform(m: &Matrix4, v: [f64; 4]) -> [f64; 4] {
    m.map(|r| r[0] * v[0] + r[1] * v[1] + r[2] * v[2] + r[3] * v[3])
}

fn point([x, y, z]: [f64; 3]) -> [f64; 4] {
    [x, y, z, 1.0]
}

/// The part of a line that can be seen.
fn clipped(a: [f64; 4], b: [f64; 4]) -> Option<[[f64; 4]; 2]> {
    let distances = |p: [f64; 4]| {
        let [x, y, z, w] = p;
        [w + x, w - x, w + y, w - y, z, w - z]
    };
    let (da, db) = (distances(a), distances(b));
    let (mut start, mut end) = (0f64, 1f64);
    for (p, q) in da.into_iter().zip(db) {
        if !p.is_finite() || !q.is_finite() || p < 0.0 && q < 0.0 {
            return None;
        }
        if p < 0.0 {
            start = start.max(p / (p - q));
        } else if q < 0.0 {
            end = end.min(p / (p - q));
        }
    }
    let at = |t: f64| std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t);
    (start < end).then(|| [at(start), at(end)])
}

impl Lines {
    /// `ratio` is how many pixels of the image count as one.
    pub fn new(size: [u32; 2], ratio: f64) -> Self {
        Lines { size: size.map(|x| x as f64 / ratio), corners: Vec::new() }
    }

    /// A square around a point.
    pub fn dot(&mut self, m: &Matrix4, at: [f64; 3], color: Color, width: f64) {
        let [x, y, z, w] = transform(m, point(at));
        if w > 0.0 {
            let place = [(x / w + 1.0) / 2.0 * self.size[0], (y / w + 1.0) / 2.0 * self.size[1], z / w];
            let end = |side: f64| [place[0] + side * width / 2.0, place[1], place[2]];
            self.stroke(end(-1.0), end(1.0), 1, color, width);
        }
    }

    /// `width` is in pixels.
    pub fn add(&mut self, m: &Matrix4, [a, b]: [[f64; 4]; 2], color: Color, width: f64, dashed: bool) {
        let Some(ends) = clipped(transform(m, a), transform(m, b)) else { return };
        let [a, b] = ends.map(|[x, y, z, w]| {
            [(x / w + 1.0) / 2.0 * self.size[0], (y / w + 1.0) / 2.0 * self.size[1], z / w]
        });
        if !a.iter().chain(&b).all(|x| x.is_finite()) {
            return;
        }
        let across = ((b[0] - a[0]).abs() >= (b[1] - a[1]).abs()) as usize;
        let length = (b[1 - across] - a[1 - across]).abs();
        if !dashed {
            return self.stroke(a, b, across, color, width);
        }
        // Three pixels off, three on.
        for i in 0..(length / 6.0).ceil() as usize {
            let at = |pixels: f64| -> [f64; 3] {
                let t = (pixels / length).min(1.0);
                std::array::from_fn(|j| a[j] + (b[j] - a[j]) * t)
            };
            let start = i as f64 * 6.0 + 3.0;
            if start < length {
                self.stroke(at(start), at(start + 3.0), across, color, width);
            }
        }
    }

    /// The part of a surface in front of the viewer, in the coordinates of the image.
    fn before(m: &Matrix4, points: &[[f64; 3]], colors: &[Color]) -> Vec<Flat> {
        let all: Vec<_> = points.iter().map(|p| transform(m, point(*p))).zip(colors).collect();
        let mut out = Vec::new();
        let mut put = |[x, y, _, w]: [f64; 4], color: Color| {
            out.push(Flat { position: [(x / w) as f32, (y / w) as f32, 0.0], color });
        };
        for (i, (a, ca)) in all.iter().enumerate() {
            let (b, cb) = all[(i + 1) % all.len()];
            if a[2] >= 0.0 {
                put(*a, **ca);
            }
            if (a[2] >= 0.0) != (b[2] >= 0.0) {
                let t = a[2] / (a[2] - b[2]);
                let color = std::array::from_fn(|i| ca[i] + (cb[i] - ca[i]) * t as f32);
                put(std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t), color);
            }
        }
        out
    }

    /// A surface without corners that point inwards.
    pub fn surface(&mut self, m: &Matrix4, points: &[[f64; 3]], colors: &[Color]) {
        let seen = Self::before(m, points, colors);
        for i in 2..seen.len() {
            self.corners.extend([seen[0], seen[i - 1], seen[i]]);
        }
    }

    /// Whether the way around a surface goes against the clock in the image.
    pub fn turns_left(&self, m: &Matrix4, points: &[[f64; 3]]) -> bool {
        let seen = Self::before(m, points, &vec![[0.0; 4]; points.len()]);
        let area = |i: usize| {
            let ([ax, ay, _], [bx, by, _]) = (seen[i].position, seen[(i + 1) % seen.len()].position);
            ax as f64 * by as f64 - bx as f64 * ay as f64
        };
        (0..seen.len()).map(area).sum::<f64>() > 0.0
    }

    /// Lines are widened along the axis `across` only.
    fn stroke(&mut self, a: [f64; 3], b: [f64; 3], across: usize, color: Color, width: f64) {
        let corner = |p: [f64; 3], side: f64| {
            let mut p = p;
            p[across] += side * width / 2.0;
            let position = [p[0] / self.size[0] * 2.0 - 1.0, p[1] / self.size[1] * 2.0 - 1.0, p[2]];
            Flat { position: position.map(|x| x as f32), color }
        };
        let quad = [corner(a, -1.0), corner(a, 1.0), corner(b, -1.0), corner(b, 1.0)];
        self.corners.extend([0, 1, 2, 2, 1, 3].map(|i| quad[i]));
    }

    /// From pixels to the coordinates of the image.
    fn pixels(&self) -> Matrix4 {
        let mut m = translation([-1.0, -1.0, 0.0]);
        m[0][0] = 2.0 / self.size[0];
        m[1][1] = 2.0 / self.size[1];
        m
    }
}

/// The point of the design at a place in the image, given from -1 to 1, and a depth from 0 to 1.
pub fn unproject(m: &Matrix4, [x, y, z]: [f64; 3]) -> Option<[f64; 3]> {
    // Gauss-Jordan elimination with the wanted point on the right.
    let mut rows: [[f64; 5]; 4] = std::array::from_fn(|i| {
        let [a, b, c, d] = m[i];
        [a, b, c, d, [x, y, z, 1.0][i]]
    });
    for i in 0..4 {
        let best = (i..4).max_by(|a, b| rows[*a][i].abs().total_cmp(&rows[*b][i].abs()))?;
        rows.swap(i, best);
        let pivot = rows[i][i];
        if pivot == 0.0 {
            return None;
        }
        rows[i] = rows[i].map(|v| v / pivot);
        for j in (0..4).filter(|j| *j != i) {
            let f = rows[j][i];
            rows[j] = std::array::from_fn(|k| rows[j][k] - f * rows[i][k]);
        }
    }
    let w = rows[3][4];
    (w != 0.0).then(|| [0, 1, 2].map(|i| rows[i][4] / w))
}

/// Turns the design as the camera sees it.
pub fn turning(camera: &Camera) -> Matrix4 {
    let [x, y, z] = camera.object_rot;
    let turn = |angle: f64, axis: [f64; 3]| {
        let r = rotation(angle, axis);
        let mut m = IDENTITY;
        (0..3).for_each(|i| m[i][..3].copy_from_slice(&r[i]));
        m
    };
    let xy = multiply(&turn(x, [1.0, 0.0, 0.0]), &turn(y, [0.0, 1.0, 0.0]));
    multiply(&xy, &turn(z, [0.0, 0.0, 1.0]))
}

/// From looking along Y with Z up, to X right, Y up and Z towards the viewer.
const UPRIGHT: Matrix4 = [[1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, -1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

/// Turns normals so that they can be compared with the light.
pub fn normals(camera: &Camera) -> Matrix4 {
    multiply(&UPRIGHT, &turning(camera))
}

fn orthogonal(width: f64, height: f64, near: f64, far: f64) -> Matrix4 {
    let mut m = IDENTITY;
    m[0][0] = 1.0 / width;
    m[1][1] = 1.0 / height;
    m[2] = [0.0, 0.0, -1.0 / (far - near), -near / (far - near)];
    m
}

/// From the turned design to the image, with depths from 0 to 1.
fn projection(camera: &Camera) -> Matrix4 {
    let aspect = camera.width as f64 / camera.height as f64;
    let far = 100.0 * camera.distance;
    let half = tan(camera.fov / 2.0);
    let lens = match camera.projection {
        Projection::Perspective => {
            let near = 0.1 * camera.distance;
            let k = far / (near - far);
            [[1.0 / half / aspect, 0.0, 0.0, 0.0], [0.0, 1.0 / half, 0.0, 0.0], [0.0, 0.0, k, near * k], [
                0.0, 0.0, -1.0, 0.0,
            ]]
        }
        Projection::Orthogonal => {
            let height = camera.distance * half;
            orthogonal(height * aspect, height, -far, far)
        }
    };
    let back = translation([0.0, 0.0, -camera.distance]);
    multiply(&lens, &multiply(&back, &UPRIGHT))
}

/// Matrices from the turned design and from the design itself to the image.
pub fn matrices(camera: &Camera) -> [Matrix4; 2] {
    let turned = multiply(&projection(camera), &turning(camera));
    [turned, multiply(&turned, &translation(camera.object_trans))]
}

/// From the image to a larger one with it inside. `around` is how much more there is on the
/// left, at the top, on the right and at the bottom.
pub fn wider(camera: &Camera, around: [u32; 4]) -> Matrix4 {
    let [left, top, right, bottom] = around.map(f64::from);
    let (w, h) = (camera.width as f64, camera.height as f64);
    let (wide, high) = (left + w + right, top + h + bottom);
    let mut m = IDENTITY;
    m[0] = [w / wide, 0.0, 0.0, (left - right) / wide];
    m[1] = [0.0, h / high, 0.0, (bottom - top) / high];
    m
}

/// Two triangles behind everything, going from one colour to the other.
pub fn background(scheme: &Scheme) -> Vec<Flat> {
    let corner = |x: f32, y: f32| {
        let color = if y > 0.0 { scheme.background } else { scheme.background_stop };
        Flat { position: [x, y, 0.0], color }
    };
    let [a, b, c, d] = [corner(-1.0, -1.0), corner(1.0, -1.0), corner(-1.0, 1.0), corner(1.0, 1.0)];
    vec![a, b, c, c, b, d]
}

/// Lines through the point looked at, towards the corners of a cube.
pub fn crosshairs(lines: &mut Lines, camera: &Camera, turned: &Matrix4, color: Color) {
    let d = camera.distance / 8.0;
    for (x, y) in [(-d, -d), (-d, d), (d, -d), (d, d)] {
        lines.add(turned, [point([-x, -y, -d]), point([x, y, d])], color, 1.0, false);
    }
}

pub fn axes(lines: &mut Lines, m: &Matrix4, color: Color) {
    for i in 0..3 {
        for (sign, dashed) in [(1.0, false), (-1.0, true)] {
            let mut far = [0.0; 4];
            far[i] = sign;
            lines.add(m, [[0.0, 0.0, 0.0, 1.0], far], color, 1.0, dashed);
        }
    }
}

/// Marks and numbers along the axes, as many as fit the distance.
pub fn scales(lines: &mut Lines, camera: &Camera, m: &Matrix4, color: Color) {
    let l = camera.distance;
    if !(l > 0.0 && l.is_finite()) {
        return;
    }
    let size = 10f64.powf(l.log10().floor());
    let tick = size / 10.0;
    for n in 0..(l / tick) as usize {
        let at = n as f64 * tick;
        let major = n > 0 && n % 10 == 0;
        let length = l / if major { 30.0 } else { 60.0 };
        for sign in [1.0, -1.0] {
            let i = at * sign;
            for mark in [
                [[i, 0.0, 0.0], [i, -length, 0.0]],
                [[0.0, i, 0.0], [-length, i, 0.0]],
                [[0.0, 0.0, i], [-length, 0.0, i]],
            ] {
                lines.add(m, mark.map(point), color, 1.0, sign < 0.0);
            }
        }
        if major || n > 0 && n % 2 == 0 && l / size < 3.0 {
            number(lines, m, at, l / 60.0, color, true);
        }
    }
}

/// The same with steps of 1, 2 or 5 that follow the distance closely. Without the axes
/// only the lines that the marks stand on are there, without their dashed halves.
pub fn close_scales(lines: &mut Lines, camera: &Camera, m: &Matrix4, color: Color, both: bool) {
    let l = camera.distance;
    if !(l > 0.0 && l.is_finite()) {
        return;
    }
    let step = major_step(l / 8.0);
    let tick = step / 5.0;
    let count = (l * 0.8 / tick) as usize;
    let signs: &[f64] = if both { &[1.0, -1.0] } else { &[1.0] };
    for axis in 0..3 {
        let on = |along: f64, out: f64| {
            let mut p = [0.0; 3];
            p[axis] = along;
            p[if axis == 0 { 1 } else { 0 }] = -out;
            p
        };
        if !both {
            lines.add(m, [on(0.0, 0.0), on(count as f64 * tick, 0.0)].map(point), color, 1.0, false);
        }
        for sign in signs {
            for n in 1..=count {
                let length = l / if n % 5 == 0 { 50.0 } else { 110.0 };
                let at = n as f64 * tick * sign;
                lines.add(m, [on(at, 0.0), on(at, length)].map(point), color, 1.0, false);
            }
        }
    }
    for n in (5..=count).step_by(5) {
        number(lines, m, n as f64 * tick, l / 110.0, color, both);
    }
}

/// The next of 1, 2, 5, 10 and so on.
pub fn major_step(least: f64) -> f64 {
    let ten = 10f64.powf(least.log10().floor());
    [1.0, 2.0, 5.0].into_iter().map(|f| f * ten).find(|s| *s >= least * 0.999).unwrap_or(10.0 * ten)
}

/// Labels on all axes for `at`, and for its negative if there are `both`.
fn number(lines: &mut Lines, m: &Matrix4, at: f64, size: f64, color: Color, both: bool) {
    let base = size / 5.0;
    let text = stream(at);
    let minus = hershey::width("-", size);
    let labels = [(text.clone(), at), (format!("-{text}"), -at - minus / 2.0)];
    for (text, center) in labels.into_iter().take(1 + both as usize) {
        for line in hershey::centered(&text, center, size) {
            lines.add(m, line.map(|[x, y]| point([x, y + base, 0.0])), color, 1.0, false);
            lines.add(m, line.map(|[x, y]| point([-y + size + base, x, 0.0])), color, 1.0, false);
            lines.add(m, line.map(|[x, y]| point([-y + size + base, 0.0, x])), color, 1.0, false);
        }
    }
}

/// The small cross in the corner that shows the directions.
pub fn compass(lines: &mut Lines, camera: &Camera, wide: &Matrix4, color: Color) {
    let aspect = camera.width as f64 / camera.height as f64;
    let lens = multiply(&orthogonal(90.0 * aspect, 90.0, -90.0, 90.0), &UPRIGHT);
    let place = multiply(wide, &translation([-0.8, -0.8, 0.0]));
    let m = multiply(&multiply(&place, &lens), &turning(camera));
    for i in 0..3 {
        let mut end = [0.0; 3];
        end[i] = 10.0;
        let mut c = [0.0, 0.0, 0.0, 1.0];
        c[i] = 1.0;
        lines.add(&m, [point([0.0; 3]), point(end)], c, 1.0, false);
    }
    let pixels = lines.pixels();
    let d = 4.0;
    let letters: [&[[[f64; 2]; 2]]; 3] = [
        &[[[-d, -d], [d, d]], [[-d, d], [d, -d]]],
        &[[[0.0, -d], [0.0, 0.0]], [[-d, d], [0.0, 0.0]], [[d, d], [0.0, 0.0]]],
        &[[[-d, -d], [d, -d]], [[-d, d], [d, d]], [[-d, -d], [d, d]]],
    ];
    for (i, letter) in letters.into_iter().enumerate() {
        let mut p = [0.0; 3];
        p[i] = 13.0;
        let [x, y, ..] = transform(&m, point(p));
        let x = ((x + 1.0) / 2.0 * lines.size[0]).round();
        let y = ((y + 1.0) / 2.0 * lines.size[1]).round();
        for line in letter {
            lines.add(&pixels, line.map(|[a, b]| point([x + a, y + b, 0.0])), color, 1.0, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn depth_range() {
        let camera = Camera::default();
        let depth = |y: f64| {
            let p = transform(&projection(&camera), [0.0, y, 0.0, 1.0]);
            p[2] / p[3]
        };
        // The viewer is at -140 on the Y axis.
        assert!(depth(-126.0).abs() < 1e-12);
        assert!((depth(13860.0) - 1.0).abs() < 1e-12);
    }

    #[test]
    fn widening() {
        let camera = Camera { width: 200, height: 100, ..Camera::default() };
        let m = wider(&camera, [50, 20, 150, 0]);
        // The lower left and the upper right corner, in pixels of the larger image.
        let at = |x, y| {
            let p = transform(&m, [x, y, 0.0, 1.0]);
            [(p[0] + 1.0) / 2.0 * 400.0, (p[1] + 1.0) / 2.0 * 120.0].map(f64::round)
        };
        assert_eq!([at(-1.0, -1.0), at(1.0, 1.0)], [[50.0, 0.0], [250.0, 100.0]]);
    }

    #[test]
    fn steps_of_scales() {
        assert_eq!([0.9, 1.1, 2.5, 7.0, 30.0].map(major_step), [1.0, 2.0, 5.0, 10.0, 50.0]);
        let marks = |both| {
            let camera = Camera::default();
            let mut lines = Lines::new([camera.width, camera.height], 1.0);
            close_scales(&mut lines, &camera, &matrices(&camera)[1], [1.0; 4], both);
            lines.corners.len()
        };
        assert!(marks(true) > marks(false) && marks(false) > 0);
    }

    #[test]
    fn unprojecting() {
        let [_, m] = matrices(&Camera::default());
        let p = [3.0, -7.0, 11.0];
        let [x, y, z, w] = transform(&m, point(p));
        let q = unproject(&m, [x / w, y / w, z / w]).unwrap();
        assert!((0..3).all(|i| (p[i] - q[i]).abs() < 1e-9));
    }

    #[test]
    fn lines_are_cut_at_the_border() {
        let [a, b] = clipped([0.0, 0.0, 0.5, 1.0], [1.0, 0.0, 0.0, 0.0]).unwrap();
        assert_eq!((a[0] / a[3], b[0] / b[3]), (0.0, 1.0));
        assert!(clipped([2.0, 0.0, 0.5, 1.0], [3.0, 0.0, 0.5, 1.0]).is_none());
    }
}
