//! The outlines of `text()`.

use crate::clip::{self, ClipType};
use crate::polygon::{Outline, Polygon};
use crate::vector::V2;
use crate::Logged;
use cygnus_core::text::TextParams;
use cygnus_fonts::Segment;
use std::rc::Rc;

pub fn outlines(t: &TextParams) -> Logged<Polygon> {
    let Some(layout) = t.layout()? else { return Ok(Polygon::default()) };
    let steps = t.curve_steps();
    let mut at = layout.offset;
    let mut polygons = Vec::new();
    for glyph in &layout.glyphs {
        let place = |p: V2| [0, 1].map(|i| t.size * (p[i] + at[i] + glyph.offset[i]));
        let outlines = follow(&glyph.outline, steps, place);
        if !outlines.is_empty() {
            // Holes run the other way round, which must not be corrected.
            polygons.push(Some(Rc::new(Polygon { outlines, sanitized: true, convexity: 1 })));
        }
        for i in 0..2 {
            at[i] += glyph.advance[i] * t.spacing;
        }
    }
    Ok(clip::combine(&polygons, ClipType::Union))
}

fn follow(segments: &[Segment], steps: i32, place: impl Fn(V2) -> V2) -> Vec<Outline> {
    let mut out: Vec<Outline> = Vec::new();
    let mut pen = [0.0; 2];
    for segment in segments {
        // The curve from the pen through some control points to the end.
        let (controls, weights): (&[V2], &[f64]) = match segment {
            Segment::Move(to) => {
                out.push(Outline { points: vec![place(*to)], positive: true });
                pen = *to;
                continue;
            }
            Segment::Line(to) => (&[*to], &[]),
            Segment::Quadratic(c, to) => (&[pen, *c, *to], &[1.0, 2.0, 1.0]),
            Segment::Cubic(c, d, to) => (&[pen, *c, *d, *to], &[1.0, 3.0, 3.0, 1.0]),
        };
        let Some(outline) = out.last_mut() else { continue };
        let to = controls[controls.len() - 1];
        for i in 1..=steps {
            if weights.is_empty() {
                break;
            }
            let a = i as f64 * (1.0 / steps as f64);
            let mut p = [0.0; 2];
            for (k, (c, w)) in controls.iter().zip(weights).enumerate() {
                let w = w * (1.0 - a).powi((weights.len() - 1 - k) as i32) * a.powi(k as i32);
                p = [p[0] + c[0] * w, p[1] + c[1] * w];
            }
            outline.points.push(place(p));
        }
        if weights.is_empty() {
            outline.points.push(place(to));
        }
        pen = to;
    }
    out
}
