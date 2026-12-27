//! What the design stands on: a plate that is a little larger than the design.

use crate::scheme::Scheme;
use crate::view::{major_step, Lines};
use cygnus_core::color::Color;
use cygnus_core::math::Matrix4;
use cygnus_geometry::vector::V3;
use std::f64::consts::FRAC_PI_2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stage {
    pub min: [f64; 2],
    pub max: [f64; 2],
    /// The height of its upper side.
    pub top: f64,
    /// Between the lines on it.
    pub step: f64,
}

/// Parts of a rounded corner.
const ARC: usize = 8;

impl Stage {
    /// Under a design with these corners. Its edges are on lines, so it keeps its size
    /// while the design changes a little.
    pub fn under(corners: Option<[V3; 2]>) -> Stage {
        let empty = Stage { min: [-20.0; 2], max: [20.0; 2], top: 0.0, step: 5.0 };
        let Some([low, high]) = corners.filter(|c| c.as_flattened().iter().all(|x| x.is_finite())) else {
            return empty;
        };
        let long = (high[0] - low[0]).max(high[1] - low[1]);
        // Something high and thin needs a foot as well.
        let size = long.max((high[2] - low[2]) * 0.3);
        if !(size > 0.0) {
            return empty;
        }
        let (step, room) = (major_step(size / 20.0), size * 0.1);
        Stage {
            min: [0, 1].map(|i| ((low[i] - room) / step).floor() * step),
            max: [0, 1].map(|i| ((high[i] + room) / step).ceil() * step),
            top: low[2],
            step,
        }
    }

    /// On the way to another one, from 0 to 1.
    pub fn toward(&self, to: &Stage, t: f64) -> Stage {
        let mix = |a: f64, b: f64| a + (b - a) * t;
        Stage {
            min: [0, 1].map(|i| mix(self.min[i], to.min[i])),
            max: [0, 1].map(|i| mix(self.max[i], to.max[i])),
            top: mix(self.top, to.top),
            step: to.step,
        }
    }

    fn size(&self) -> f64 {
        (self.max[0] - self.min[0]).max(self.max[1] - self.min[1])
    }

    fn radius(&self) -> f64 {
        (self.max[0] - self.min[0]).min(self.max[1] - self.min[1]) * 0.06
    }

    /// The way around it, against the clock as seen from above, `out` further out.
    fn outline(&self, out: f64) -> Vec<[f64; 2]> {
        let r = self.radius();
        let corners = [
            [self.max[0] - r, self.max[1] - r],
            [self.min[0] + r, self.max[1] - r],
            [self.min[0] + r, self.min[1] + r],
            [self.max[0] - r, self.min[1] + r],
        ];
        let arc = |(i, [x, y]): (usize, [f64; 2])| {
            (0..=ARC).map(move |n| {
                let (s, c) = ((i as f64 + n as f64 / ARC as f64) * FRAC_PI_2).sin_cos();
                [x + c * (r + out), y + s * (r + out)]
            })
        };
        corners.into_iter().enumerate().flat_map(arc).collect()
    }

    /// From where to where a line goes that is `at` along the other axis.
    fn across(&self, axis: usize, at: f64) -> [f64; 2] {
        let (r, other) = (self.radius(), 1 - axis);
        let into = (at - self.min[other]).min(self.max[other] - at);
        let short = if into < r { r - (r * r - (r - into).powi(2)).max(0.0).sqrt() } else { 0.0 };
        [self.min[axis] + short, self.max[axis] - short]
    }

    pub(crate) fn draw(&self, lines: &mut Lines, m: &Matrix4, scheme: &Scheme) {
        let light = scheme.background[..3].iter().sum::<f32>() > 1.5;
        let [r, g, b, _] = scheme.background;
        let mix = |to: f32, t: f32, a: f32| -> Color { [r + (to - r) * t, g + (to - g) * t, b + (to - b) * t, a] };
        let at = |z: f64| move |p: [f64; 2]| [p[0], p[1], z];
        let (rim, bottom) = (self.outline(0.0), self.top - self.size() * 0.018);
        let count = rim.len();
        let upper: Vec<V3> = rim.iter().copied().map(at(self.top)).collect();
        // From below one looks through it.
        let above = lines.turns_left(m, &upper);
        let solid = if above { 1.0 } else { 0.3 };
        let [top, side] = if light { [mix(1.0, 0.75, solid), mix(0.0, 0.2, solid)] } else { [mix(1.0, 0.09, solid), mix(0.0, 0.45, solid)] };
        if above {
            // It gets darker towards the plate.
            let shade = |a: f32| [0.0, 0.0, 0.0, a * if light { 0.16 } else { 0.34 }];
            const RINGS: usize = 6;
            let ring = |n: usize| {
                let t = n as f64 / RINGS as f64;
                (self.outline(self.size() * 0.07 * t), shade((1.0 - t as f32).powi(2)))
            };
            let floor: Vec<V3> = rim.iter().copied().map(at(bottom)).collect();
            lines.surface(m, &floor, &vec![shade(1.0); count]);
            for n in 0..RINGS {
                let ((a, near), (b, far)) = (ring(n), ring(n + 1));
                for i in 0..count {
                    let j = (i + 1) % count;
                    lines.surface(m, &[a[i], b[i], b[j], a[j]].map(at(bottom)), &[near, far, far, near]);
                }
            }
        }
        for i in 0..count {
            let j = (i + 1) % count;
            let wall = [at(bottom)(rim[i]), at(bottom)(rim[j]), upper[j], upper[i]];
            if lines.turns_left(m, &wall) {
                lines.surface(m, &wall, &[side; 4]);
            }
        }
        lines.surface(m, &upper, &vec![top; count]);
        let ink = |a: f32| {
            let [r, g, b, _] = scheme.axes;
            [r, g, b, a * if above { 1.0 } else { 0.6 }]
        };
        for axis in 0..2 {
            let other = 1 - axis;
            // While it changes its size, the lines stay where they are.
            let (first, last) = ((self.min[other] / self.step).ceil() as i64, (self.max[other] / self.step).floor() as i64);
            for n in (first..=last).take(200) {
                let side = n as f64 * self.step;
                let point = |along: f64| {
                    let mut p = [side, side, self.top, 1.0];
                    p[axis] = along;
                    p
                };
                let strength = if n == 0 { 0.5 } else { 0.2 };
                lines.add(m, self.across(axis, side).map(point), ink(strength), 1.0, false);
            }
        }
        for i in 0..count {
            let [a, b] = [upper[i], upper[(i + 1) % count]].map(|[x, y, z]| [x, y, z, 1.0]);
            lines.add(m, [a, b], ink(0.7), 1.0, false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::matrices;
    use cygnus_core::camera::Camera;

    #[test]
    fn follows_the_design() {
        let s = Stage::under(Some([[0.0, 0.0, -3.0], [100.0, 40.0, 7.0]]));
        assert_eq!((s.min, s.max, s.top, s.step), ([-10.0, -10.0], [110.0, 50.0], -3.0, 5.0));
        // A little more does not change it.
        assert_eq!(s, Stage::under(Some([[0.0, 0.0, -3.0], [99.5, 40.0, 8.0]])));
        let thin = Stage::under(Some([[0.0; 3], [1.0, 1.0, 100.0]]));
        assert!(thin.max[0] >= 4.0 && thin.max[0] < 10.0);
        for nothing in [None, Some([[1.0; 3]; 2]), Some([[f64::NEG_INFINITY; 3], [1.0; 3]])] {
            assert_eq!(Stage::under(nothing).max, [20.0; 2]);
        }
        let half = s.toward(&Stage::under(None), 0.5);
        assert_eq!((half.max, half.top), ([65.0, 35.0], -1.5));
    }

    #[test]
    fn lines_end_at_the_rim() {
        let s = Stage::under(None);
        assert_eq!(s.across(0, 0.0), [-20.0, 20.0]);
        let [a, b] = s.across(1, 20.0);
        assert!((a + 17.6).abs() < 1e-9 && (b - 17.6).abs() < 1e-9);
    }

    #[test]
    fn can_be_drawn_from_within() {
        let scheme = Scheme::default();
        for distance in [0.5, 140.0, 1e5] {
            let camera = Camera { distance, ..Camera::default() };
            let mut lines = Lines::new([400, 300], 1.0);
            Stage::under(None).draw(&mut lines, &matrices(&camera)[1], &scheme);
            assert!(!lines.corners.is_empty());
            assert!(lines.corners.iter().all(|c| c.position.iter().all(|x| x.is_finite())));
        }
    }
}
