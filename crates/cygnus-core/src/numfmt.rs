//! The two number formats OpenSCAD uses.

/// Rounds to `precision` significant digits. Returns the digits and the
/// position of the decimal point relative to the first of them.
fn round_digits(v: f64, precision: usize) -> (Vec<u8>, i32) {
    // Exact halves round up here, whereas `format!` rounds them to even. Thirty
    // further digits are enough to tell a half from its neighbours.
    let s = format!("{:.*e}", precision + 30, v.abs());
    let (mantissa, exp) = s.split_once('e').expect("{:e} always writes an exponent");
    let mut digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
    let mut point = exp.parse::<i32>().expect("{:e} writes a decimal exponent") + 1;
    let up = digits[precision] >= b'5';
    digits.truncate(precision);
    if up {
        let mut i = precision;
        loop {
            if i == 0 {
                digits.insert(0, b'1');
                digits.pop();
                point += 1;
                break;
            }
            i -= 1;
            if digits[i] == b'9' {
                digits[i] = b'0';
            } else {
                digits[i] += 1;
                break;
            }
        }
    }
    (digits, point)
}

fn layout(digits: &[u8], point: i32, exponential: bool, exp_width: usize) -> String {
    let used = digits.iter().rposition(|d| *d != b'0').map_or(1, |i| i + 1);
    let d = std::str::from_utf8(&digits[..used]).expect("digits are ASCII");
    if exponential {
        let e = point - 1;
        let sign = if e < 0 { '-' } else { '+' };
        let dot = if used > 1 { "." } else { "" };
        format!("{}{}{}e{}{:0w$}", &d[..1], dot, &d[1..], sign, e.abs(), w = exp_width)
    } else if point <= 0 {
        format!("0.{}{}", "0".repeat(-point as usize), d)
    } else if used <= point as usize {
        format!("{}{}", d, "0".repeat(point as usize - used))
    } else {
        format!("{}.{}", &d[..point as usize], &d[point as usize..])
    }
}

/// How numbers appear in `echo()`, `str()` and `.csg` matrices.
pub fn number(v: f64) -> String {
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf" } else { "inf" }.into();
    }
    if v == 0.0 {
        return "0".into();
    }
    const PRECISION: i32 = 6;
    const MAX_LEADING_ZEROES: i32 = 5;
    let (digits, point) = round_digits(v, PRECISION as usize);
    let exponential = 1 - point > MAX_LEADING_ZEROES || point > PRECISION;
    let body = layout(&digits, point, exponential, 1);
    if v < 0.0 { format!("-{body}") } else { body }
}

/// How C++ streams print a double by default (`%g`).
pub fn stream(v: f64) -> String {
    general(v, 6)
}

/// `%.{precision}g`.
pub fn general(v: f64, precision: usize) -> String {
    if v.is_nan() {
        return "nan".into();
    }
    if v.is_infinite() {
        return if v < 0.0 { "-inf" } else { "inf" }.into();
    }
    let sign = if v.is_sign_negative() { "-" } else { "" };
    if v == 0.0 {
        return format!("{sign}0");
    }
    let s = format!("{:.*e}", precision - 1, v.abs());
    let (mantissa, exp) = s.split_once('e').expect("{:e} always writes an exponent");
    let digits: Vec<u8> = mantissa.bytes().filter(u8::is_ascii_digit).collect();
    let exp: i32 = exp.parse().expect("{:e} writes a decimal exponent");
    let exponential = exp < -4 || exp >= precision as i32;
    format!("{sign}{}", layout(&digits, exp + 1, exponential, 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn echo_format() {
        for (v, s) in [
            (0.0, "0"), (-0.0, "0"), (1.0, "1"), (-1.5, "-1.5"), (100000.0, "100000"),
            (1e6, "1e+6"), (2001000.0, "2.001e+6"), (1e-5, "0.00001"), (1e-6, "1e-6"),
            (0.1 + 0.2, "0.3"), (1.0 / 3.0, "0.333333"), (999999.5, "1e+6"),
            (1000005.0, "1.00001e+6"), (1e100, "1e+100"), (123.456, "123.456"),
            (f64::INFINITY, "inf"), (f64::NEG_INFINITY, "-inf"), (f64::NAN, "nan"),
        ] {
            assert_eq!(number(v), s, "{v:?}");
        }
    }

    #[test]
    fn stream_format() {
        for (v, s) in [
            (0.0, "0"), (-0.0, "-0"), (1e6, "1e+06"), (1e-5, "1e-05"), (0.0001, "0.0001"),
            (100000.0, "100000"), (1234567.0, "1.23457e+06"), (2.5, "2.5"), (1e100, "1e+100"),
        ] {
            assert_eq!(stream(v), s, "{v:?}");
        }
    }
}
