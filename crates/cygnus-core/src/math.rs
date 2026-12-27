//! Trigonometry in degrees, exact for the common angles, and random numbers.

use std::f64::consts::{FRAC_1_SQRT_2, PI};

const SQRT_3_4: f64 = 0.866_025_403_784_438_6;
const SQRT_3: f64 = 1.732_050_807_568_877_2;
const SQRT_1_3: f64 = 0.577_350_269_189_625_7;
/// Beyond this, angles are too coarse for a meaningful result.
const HUGE: f64 = (1u64 << 26) as f64 * 360.0 * (1u64 << 26) as f64;

fn to_radians(x: f64) -> f64 {
    x * (PI / 180.0)
}

fn to_degrees(x: f64) -> f64 {
    x * (180.0 / PI)
}

/// Reduces an angle to one period, or `None` when it is too large.
fn reduce(x: f64, period: f64) -> Option<f64> {
    if (0.0..period).contains(&x) {
        Some(x)
    } else if x < HUGE && x > -HUGE {
        Some(x - period * (x / period).floor())
    } else {
        None
    }
}

pub fn sin(x: f64) -> f64 {
    let Some(mut x) = reduce(x, 360.0) else { return f64::NAN };
    let oppose = x >= 180.0;
    if oppose {
        x -= 180.0;
    }
    if x > 90.0 {
        x = 180.0 - x;
    }
    let r = if x == 30.0 {
        0.5
    } else if x < 45.0 {
        to_radians(x).sin()
    } else if x == 45.0 {
        FRAC_1_SQRT_2
    } else if x == 60.0 {
        SQRT_3_4
    } else {
        to_radians(90.0 - x).cos()
    };
    if oppose { -r } else { r }
}

pub fn cos(x: f64) -> f64 {
    let Some(mut x) = reduce(x, 360.0) else { return f64::NAN };
    let mut oppose = x >= 180.0;
    if oppose {
        x -= 180.0;
    }
    if x > 90.0 {
        x = 180.0 - x;
        oppose = !oppose;
    }
    let r = if x == 60.0 {
        0.5
    } else if x > 45.0 {
        to_radians(90.0 - x).sin()
    } else if x == 45.0 {
        FRAC_1_SQRT_2
    } else if x == 30.0 {
        SQRT_3_4
    } else {
        to_radians(x).cos()
    };
    if oppose { -r } else { r }
}

pub fn tan(x: f64) -> f64 {
    let cycles = (x / 180.0).floor();
    let sign = if cycles % 2.0 == 0.0 { 1.0 } else { -1.0 };
    let Some(mut x) = reduce(x, 180.0) else { return f64::NAN };
    let oppose = x > 90.0;
    if oppose {
        x = 180.0 - x;
    }
    let r = if x == 0.0 {
        0.0 * sign
    } else if x == 30.0 {
        SQRT_1_3
    } else if x == 45.0 {
        1.0
    } else if x == 60.0 {
        SQRT_3
    } else if x == 90.0 {
        f64::INFINITY * sign
    } else {
        to_radians(x).tan()
    };
    if oppose { -r } else { r }
}

/// Prefers a whole number of degrees when that is exact.
fn snap(degrees: f64, x: f64, f: fn(f64) -> f64) -> f64 {
    let whole = degrees.round();
    if f(whole) == x { whole } else { degrees }
}

pub fn asin(x: f64) -> f64 {
    snap(to_degrees(x.asin()), x, sin)
}

pub fn acos(x: f64) -> f64 {
    snap(to_degrees(x.acos()), x, cos)
}

pub fn atan(x: f64) -> f64 {
    snap(to_degrees(x.atan()), x, tan)
}

pub fn atan2(y: f64, x: f64) -> f64 {
    let d = to_degrees(y.atan2(x));
    let whole = d.round();
    if (d - whole).abs() < 3.0e-14 { whole } else { d }
}

pub type Matrix3 = [[f64; 3]; 3];
/// Rows of an affine transformation.
pub type Matrix4 = [[f64; 4]; 4];

pub const IDENTITY: Matrix4 =
    [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];

pub fn multiply(a: &Matrix4, b: &Matrix4) -> Matrix4 {
    a.map(|row| std::array::from_fn(|j| (0..4).map(|k| row[k] * b[k][j]).sum()))
}

/// The product of the identity and `m`. The sign of its zeros shows in dumps.
pub fn linear(m: Matrix3) -> Matrix4 {
    let mut out = IDENTITY;
    for (i, row) in out.iter_mut().enumerate().take(3) {
        for j in 0..3 {
            row[j] = (0..3).map(|k| IDENTITY[i][k] * m[k][j]).reduce(|a, b| a + b).unwrap_or(0.0);
        }
    }
    out
}

/// Rotation by `a` degrees around `v`; the identity if `v` has no direction.
pub fn rotation(a: f64, v: [f64; 3]) -> Matrix3 {
    let (s, c) = (sin(a), cos(a));
    let m = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if !(m > 0.0) {
        return [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    }
    let k = v.map(|x| x * ((1.0 - c) / m));
    let u = v.map(|x| x / m.sqrt() * s);
    [
        [k[0] * v[0] + c, k[1] * v[0] - u[2], k[2] * v[0] + u[1]],
        [k[0] * v[1] + u[2], k[1] * v[1] + c, k[2] * v[1] - u[0]],
        [k[0] * v[2] - u[1], k[1] * v[2] + u[0], k[2] * v[2] + c],
    ]
}

/// Splits a number into a mantissa in [0.5, 1) and a power of two.
fn frexp(v: f64) -> (f64, i32) {
    if v == 0.0 || !v.is_finite() {
        return (v, 0);
    }
    let exponent = |v: f64| (v.to_bits() >> 52 & 0x7ff) as i32;
    let (v, shift) = if exponent(v) == 0 { (v * 2f64.powi(64), 64) } else { (v, 0) };
    let e = exponent(v) - 1022;
    (f64::from_bits(v.to_bits() & !(0x7ff << 52) | 1022 << 52), e - shift)
}

/// Python's hash of a float, which `rands()` uses to turn a seed into bits.
pub fn hash_float(v: f64) -> u32 {
    const BITS: i32 = 31;
    const MODULUS: u64 = (1 << BITS) - 1;
    if v.is_nan() {
        return 0;
    }
    if v.is_infinite() {
        return if v > 0.0 { 314159 } else { 314159u32.wrapping_neg() };
    }
    let (m, mut e) = frexp(v);
    let mut m = m.abs();
    let mut x: u64 = 0;
    while m != 0.0 {
        x = (x << 28 & MODULUS) | x >> (BITS - 28);
        m *= 268435456.0;
        e -= 28;
        let y = m as u64;
        m -= y as f64;
        x += y;
        if x >= MODULUS {
            x -= MODULUS;
        }
    }
    let e = e.rem_euclid(BITS);
    x = (x << e & MODULUS) | x >> (BITS - e);
    if v < 0.0 { (x as u32).wrapping_neg() } else { x as u32 }
}

/// The 32-bit Mersenne Twister, so that seeded results match the original.
pub struct Random {
    state: [u32; 624],
    next: usize,
}

impl Random {
    pub fn new(seed: u32) -> Self {
        let mut state = [seed; 624];
        for i in 1..624 {
            let p = state[i - 1];
            state[i] = 1812433253u32.wrapping_mul(p ^ p >> 30).wrapping_add(i as u32);
        }
        Random { state, next: 624 }
    }

    fn bits(&mut self) -> u32 {
        if self.next == 624 {
            for i in 0..624 {
                let y = self.state[i] & 0x8000_0000 | self.state[(i + 1) % 624] & 0x7fff_ffff;
                let odd = if y & 1 == 1 { 0x9908_b0df } else { 0 };
                self.state[i] = self.state[(i + 397) % 624] ^ y >> 1 ^ odd;
            }
            self.next = 0;
        }
        let mut y = self.state[self.next];
        self.next += 1;
        y ^= y >> 11;
        y ^= y << 7 & 0x9d2c_5680;
        y ^= y << 15 & 0xefc6_0000;
        y ^ y >> 18
    }

    /// Uniform in [min, max), drawn the way the C++ library does.
    pub fn uniform(&mut self, min: f64, max: f64) -> f64 {
        let low = self.bits() as f64;
        let high = self.bits() as f64;
        let unit = (low + high * 4294967296.0) / 18446744073709551616.0;
        unit.min(1f64.next_down()) * (max - min) + min
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_angles() {
        assert_eq!(sin(30.0), 0.5);
        assert_eq!(sin(-30.0), -0.5);
        assert_eq!(cos(120.0), -0.5);
        assert_eq!(sin(360.0), 0.0);
        assert_eq!(tan(135.0), -1.0);
        assert_eq!(asin(0.5), 30.0);
        assert_eq!(atan(1.0), 45.0);
        assert!(sin(f64::INFINITY).is_nan());
    }

    #[test]
    fn mersenne_twister_reference() {
        let mut r = Random::new(5489);
        let last = (0..10000).map(|_| r.bits()).last();
        assert_eq!(last, Some(4123659995));
    }
}
