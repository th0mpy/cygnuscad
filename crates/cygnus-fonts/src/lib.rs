//! Finds fonts, lays out text and reads glyph outlines.
//!
//! The results follow those of fontconfig, HarfBuzz and FreeType, which the
//! original uses: positions are rounded in the same places.

mod database;
mod face;
mod pattern;

pub use database::{find, list, register, set_bundled, Entry, NotFound};
pub use face::{Direction, Face, Glyph, Metrics, Segment, Text};
