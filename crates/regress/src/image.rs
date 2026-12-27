//! Compares images as the original's `image_compare.py` does: only blocks of
//! 3 x 3 pixels that all differ in the same direction count.

use std::path::Path;

/// Smaller differences in one colour of one pixel are ignored.
const TOLERANCE: i32 = 8;

struct Image {
    width: usize,
    height: usize,
    pixels: Vec<[u8; 3]>,
}

fn read(path: &Path) -> Result<Image, String> {
    let show = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let file = std::fs::File::open(path).map_err(|e| show(&e))?;
    let mut decoder = png::Decoder::new(std::io::BufReader::new(file));
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| show(&e))?;
    let mut data = vec![0; reader.output_buffer_size()];
    let info = reader.next_frame(&mut data).map_err(|e| show(&e))?;
    let samples = info.color_type.samples();
    let pixel = |p: &[u8]| if samples < 3 { [p[0]; 3] } else { [p[0], p[1], p[2]] };
    Ok(Image {
        width: info.width as usize,
        height: info.height as usize,
        pixels: data[..info.buffer_size()].chunks(samples).map(pixel).collect(),
    })
}

/// An error tells where the images differ.
pub fn compare(expected: &Path, actual: &Path) -> Result<(), String> {
    let (a, b) = (read(expected)?, read(actual)?);
    if (a.width, a.height) != (b.width, b.height) {
        return Err(format!("size {}x{}, expected {}x{}", b.width, b.height, a.width, a.height));
    }
    let sign = |x: usize, y: usize, channel: usize| {
        let i = y * a.width + x;
        let d = a.pixels[i][channel] as i32 - b.pixels[i][channel] as i32;
        if d.abs() < TOLERANCE { 0 } else { d.signum() }
    };
    let differs = |x: usize, y: usize| {
        (0..3).any(|c| {
            let s = sign(x, y, c);
            s != 0 && (0..9).all(|i| sign(x + i % 3, y + i / 3, c) == s)
        })
    };
    let blocks = (0..a.height.saturating_sub(2)).flat_map(|y| (0..a.width.saturating_sub(2)).map(move |x| (x, y)));
    let bad: Vec<_> = blocks.filter(|(x, y)| differs(*x, *y)).collect();
    match bad.first() {
        None => Ok(()),
        Some((x, y)) => Err(format!("{} blocks differ, the first at {x},{y}", bad.len())),
    }
}
