//! How finely curves are divided: `$fn`, `$fa`, `$fs` and `$fe`.

use crate::context::Stop;
use crate::diag::Put;
use crate::features::Feature;
use crate::params::Params;
use crate::{cat, numfmt};

const MINIMUM: f64 = 0.01;
/// Radii below this are treated as zero.
pub const GRID_FINE: f64 = 0.00000095367431640625;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Discretizer {
    pub fn_: f64,
    pub fs: f64,
    pub fa: f64,
    pub fe: f64,
}

impl Discretizer {
    pub fn silent(p: &Params) -> Self {
        let get = |n| p.get(n).to_f64();
        let fe = if Feature::DiscretizationByError.enabled() { get("$fe").max(0.0) } else { 0.0 };
        Discretizer { fn_: get("$fn").max(0.0), fs: get("$fs").max(MINIMUM), fa: get("$fa").max(MINIMUM), fe }
    }

    /// Also reports values that are out of range.
    pub fn new(p: &Params) -> Result<Self, Stop> {
        let get = |n| p.get(n).to_f64();
        let by_error = Feature::DiscretizationByError.enabled();
        let mut d = Discretizer { fn_: get("$fn"), fs: get("$fs"), fa: get("$fa"), fe: 0.0 };
        if by_error {
            d.fe = get("$fe");
        }
        if d.fn_ < 0.0 {
            p.warn(cat!("$fn negative - setting to 0"))?;
            d.fn_ = 0.0;
        }
        if d.fe < 0.0 {
            p.warn(cat!("$fe negative - setting to 0"))?;
            d.fe = 0.0;
        }
        for (name, v) in [("$fs", &mut d.fs), ("$fa", &mut d.fa)] {
            if *v < MINIMUM {
                p.warn(cat!(name, " too small - clamping to ", format!("{MINIMUM:.6}")))?;
                *v = MINIMUM;
            }
        }
        Ok(d)
    }

    /// Segments of a circle or arc; `None` if the radius or `$fn` is unusable.
    pub fn segments(&self, r: f64, angle: f64) -> Option<i32> {
        if r < GRID_FINE || !self.fn_.is_finite() || !angle.is_finite() {
            return None;
        }
        let by_angle = |fa: f64| 360.0 / fa;
        let by_length = |fs: f64| r * 2.0 * std::f64::consts::PI / fs;
        let part = angle.abs() / 360.0;
        let n = if self.fn_ > 0.0 {
            self.fn_.max(3.0).ceil() * angle.abs() / 360.0
        } else if !self.fe.is_finite() {
            return None;
        } else if self.fe >= GRID_FINE {
            let ratio = self.fe / r;
            let n = if ratio < 1.0 { std::f64::consts::PI / (1.0 - ratio).acos() } else { 0.0 };
            let n = n.min(by_angle(MINIMUM)).min(by_length(MINIMUM));
            // Multiples of four keep a vertex on each axis.
            (4.0 * (n / 4.0).ceil()).max(8.0) * part
        } else {
            by_angle(self.fa).min(by_length(self.fs)).max(5.0).ceil() * part
        };
        Some((n.ceil() as i32).max(1))
    }

    pub fn circle(&self, r: f64) -> i32 {
        self.segments(r, 360.0).unwrap_or(3)
    }
}

impl Put for Discretizer {
    fn put(&self, out: &mut Vec<u8>) {
        let s = numfmt::stream;
        out.extend(cat!("$fn = ", s(self.fn_)));
        if Feature::DiscretizationByError.enabled() {
            out.extend(cat!(", $fe = ", s(self.fe)));
        }
        out.extend(cat!(", $fa = ", s(self.fa), ", $fs = ", s(self.fs)));
    }
}
