//! The OpenSCAD language core.

pub mod ast;
pub mod builtins;
pub mod camera;
pub mod color;
mod color_tables;
pub mod context;
pub mod curve;
pub mod customizer;
pub mod diag;
pub mod dxf;
pub mod dxf_dim;
pub mod eval;
pub mod features;
pub mod fileutils;
mod hash;
pub mod info;
pub mod format;
pub mod ident;
mod ident_tables;
pub mod json;
pub mod lexer;
pub mod location;
pub mod math;
pub mod modules;
pub mod node;
pub mod numfmt;
pub mod params;
pub mod progress;
pub mod parser;
pub mod stack;
pub mod text;
pub mod value;

use std::rc::Rc;

/// Identifiers. Always valid UTF-8 in NFC.
pub type Name = Rc<str>;
/// String values. Usually UTF-8, but the language does not guarantee it.
pub type Bytes = Rc<[u8]>;

/// What `version()` reports.
pub const VERSION: [u32; 3] = [2026, 12, 26];

/// The version as text, with the month and the day in two digits.
pub fn version() -> String {
    let [y, m, d] = VERSION;
    format!("{y}.{m:02}.{d:02}")
}
