//! Draws the page of a PDF file with the graphics of macOS. The original asks
//! Ghostscript for the same: 300 dots per inch on white.

use std::ffi::{c_char, c_void, CString};
use std::path::Path;

type Ref = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect([f64; 4]);

#[link(name = "CoreGraphics", kind = "framework")]
extern "C" {
    fn CGDataProviderCreateWithFilename(name: *const c_char) -> Ref;
    fn CGDataProviderRelease(p: Ref);
    fn CGPDFDocumentCreateWithProvider(p: Ref) -> Ref;
    fn CGPDFDocumentRelease(d: Ref);
    fn CGPDFDocumentGetPage(d: Ref, number: usize) -> Ref;
    fn CGPDFPageGetBoxRect(page: Ref, kind: i32) -> Rect;
    fn CGColorSpaceCreateDeviceRGB() -> Ref;
    fn CGColorSpaceRelease(s: Ref);
    fn CGBitmapContextCreate(data: *mut c_void, w: usize, h: usize, bits: usize, row: usize, s: Ref, info: u32) -> Ref;
    fn CGContextRelease(c: Ref);
    fn CGContextScaleCTM(c: Ref, x: f64, y: f64);
    fn CGContextDrawPDFPage(c: Ref, page: Ref);
}

/// The width, the height and the pixels, four bytes for each.
fn draw(path: &Path) -> Option<(usize, usize, Vec<u8>)> {
    const SCALE: f64 = 300.0 / 72.0;
    let name = CString::new(path.to_str()?).ok()?;
    // SAFETY: all objects are checked before use and released once, in the
    // reverse order. The pixels outlive the context that draws into them.
    unsafe {
        let provider = CGDataProviderCreateWithFilename(name.as_ptr());
        if provider.is_null() {
            return None;
        }
        let document = CGPDFDocumentCreateWithProvider(provider);
        CGDataProviderRelease(provider);
        if document.is_null() {
            return None;
        }
        let page = CGPDFDocumentGetPage(document, 1);
        let mut image = None;
        if !page.is_null() {
            let Rect([_, _, w, h]) = CGPDFPageGetBoxRect(page, 0);
            let (w, h) = ((w * SCALE) as usize, (h * SCALE) as usize);
            let mut pixels = vec![255u8; w * h * 4];
            let space = CGColorSpaceCreateDeviceRGB();
            // Red, green, blue and an unused byte.
            let context = CGBitmapContextCreate(pixels.as_mut_ptr().cast(), w, h, 8, w * 4, space, 5);
            CGColorSpaceRelease(space);
            if !context.is_null() {
                CGContextScaleCTM(context, SCALE, SCALE);
                CGContextDrawPDFPage(context, page);
                CGContextRelease(context);
                image = Some((w, h, pixels));
            }
        }
        CGPDFDocumentRelease(document);
        image
    }
}

pub fn to_png(pdf: &Path, png: &Path) -> Result<(), String> {
    let (w, h, pixels) = draw(pdf).ok_or("the PDF file cannot be drawn")?;
    let show = |e: &dyn std::fmt::Display| format!("{}: {e}", png.display());
    let file = std::fs::File::create(png).map_err(|e| show(&e))?;
    let mut e = ::png::Encoder::new(std::io::BufWriter::new(file), w as u32, h as u32);
    e.set_color(::png::ColorType::Rgb);
    e.set_depth(::png::BitDepth::Eight);
    let rgb: Vec<u8> = pixels.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
    e.write_header().and_then(|mut w| w.write_image_data(&rgb)).map_err(|e| show(&e))
}
