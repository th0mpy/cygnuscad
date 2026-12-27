//! Prints statistics about the result, or writes them to a file.

use crate::options::Options;
use crate::{write_output, Outcome};
use cygnus_core::camera::Camera;
use cygnus_geometry::{summary, Geometry};
use std::time::Duration;

/// An image that is only a preview comes without geometry.
pub fn print(o: &Options, g: Option<&Geometry>, camera: &Camera, time: Duration) -> Outcome<()> {
    let enabled = |name: &str| o.all("summary").any(|s| s == "all" || s == name);
    let g = g.filter(|g| !g.is_empty());
    match o.get("summary-file") {
        Some(path) => write_output(path, summary::json(enabled, g, camera, time).as_bytes()),
        None => Ok(summary::messages(enabled, g, camera, time)?),
    }
}
