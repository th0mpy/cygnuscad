//! `surface()`: height maps from text files and images.

use crate::mesh::{Builder, Mesh};
use crate::Logged;
use cygnus_core::cat;
use cygnus_core::diag::{log_plain, Group};

/// Heights in rows from front to back.
#[derive(Default)]
struct Heights {
    width: usize,
    height: usize,
    values: Vec<f64>,
    min: f64,
}

fn read_image(data: &[u8], invert: bool) -> Option<Heights> {
    let mut decoder = png::Decoder::new(data);
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut reader = decoder.read_info().ok()?;
    let mut pixels = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut pixels).ok()?;
    let (width, height) = (info.width as usize, info.height as usize);
    let channels = info.color_type.samples();
    let wide = info.bit_depth == png::BitDepth::Sixteen;
    let sample = |i: usize| -> f64 {
        if wide {
            u16::from_be_bytes([pixels[2 * i], pixels[2 * i + 1]]).into()
        } else {
            pixels[i] as f64 * 257.0
        }
    };
    let mut h = Heights { width, height, values: vec![0.0; width * height], min: 200.0 };
    for y in 0..height {
        for x in 0..width {
            let i = (y * width + x) * channels;
            let [r, g, b] = if channels < 3 { [sample(i); 3] } else { [sample(i), sample(i + 1), sample(i + 2)] };
            let pixel = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let z = 100.0 / 65535.0 * if invert { 0.0 - pixel } else { pixel };
            h.values[x + width * (height - 1 - y)] = z;
            h.min = h.min.min(z);
        }
    }
    Some(h)
}

fn read_text(file: &str, data: &[u8]) -> Logged<Heights> {
    let text = String::from_utf8_lossy(data);
    let mut rows: Vec<Vec<f64>> = Vec::new();
    // The bottom is one below this.
    let mut min: f64 = 1.0;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let mut row = Vec::new();
        for word in line.split([' ', '\t']).filter(|w| !w.is_empty()) {
            let Ok(v) = word.parse::<f64>() else {
                log_plain(Group::Warning, cat!(
                    "Illegal value in '", file,
                    "': bad lexical cast: source type value could not be interpreted as target"
                ))?;
                return Ok(Heights::default());
            };
            min = min.min(v);
            row.push(v);
        }
        rows.push(row);
    }
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    rows.iter_mut().for_each(|r| r.resize(width, 0.0));
    Ok(Heights { width, height: rows.len(), values: rows.concat(), min })
}

fn read(file: &str, invert: bool) -> Logged<Heights> {
    let Ok(data) = std::fs::read(file) else {
        log_plain(Group::Warning, cat!("The file '", file, "' couldn't be opened."))?;
        return Ok(Heights::default());
    };
    if !data.starts_with(b"\x89PNG\r\n\x1a\n") {
        return read_text(file, &data);
    }
    match read_image(&data, invert) {
        Some(h) => Ok(h),
        None => {
            log_plain(Group::Warning, cat!("Can't read PNG image '", file, "'"))?;
            Ok(Heights::default())
        }
    }
}

pub fn surface(file: &str, center: bool, invert: bool, convexity: i32) -> Logged<Mesh> {
    let h = read(file, invert)?;
    let mut b = Builder::default();
    if h.width == 0 || h.height == 0 {
        return Ok(b.build());
    }
    let (right, back) = (h.width - 1, h.height - 1);
    let bottom = h.min - 1.0;
    let (ox, oy) = if center { (-(right as f64) / 2.0, -(back as f64) / 2.0) } else { (0.0, 0.0) };
    let at = |x: usize, y: usize, z: f64| [ox + x as f64, oy + y as f64, z];
    let top = |x: usize, y: usize| at(x, y, h.values[x + y * h.width]);
    let base = |x: usize, y: usize| at(x, y, bottom);
    for y in 1..h.height {
        for x in 1..h.width {
            let corners = [top(x - 1, y - 1), top(x, y - 1), top(x, y), top(x - 1, y)];
            let z = (corners[0][2] + corners[1][2] + corners[3][2] + corners[2][2]) / 4.0;
            let middle = [ox + x as f64 - 0.5, oy + y as f64 - 0.5, z];
            for i in 0..4 {
                b.add_points(&[corners[i], corners[(i + 1) % 4], middle]);
            }
        }
    }
    for y in 1..h.height {
        b.add_points(&[base(0, y - 1), top(0, y - 1), top(0, y), base(0, y)]);
        b.add_points(&[base(right, y), top(right, y), top(right, y - 1), base(right, y - 1)]);
    }
    for x in 1..h.width {
        b.add_points(&[base(x, 0), top(x, 0), top(x - 1, 0), base(x - 1, 0)]);
        b.add_points(&[base(x - 1, back), top(x - 1, back), top(x, back), base(x, back)]);
    }
    if right > 0 && back > 0 {
        let mut floor = Vec::new();
        floor.extend((0..back).map(|y| base(0, y)));
        floor.extend((0..right).map(|x| base(x, back)));
        floor.extend((1..=back).rev().map(|y| base(right, y)));
        floor.extend((1..=right).rev().map(|x| base(x, 0)));
        b.add_points(&floor);
    }
    Ok(Mesh { convexity, ..b.build() })
}
