//! Named sets of colours for the view.

use cygnus_core::color::{self, Color};
use cygnus_core::diag::{log_plain, Group, HardWarning};
use cygnus_core::json::{self, Json};
use cygnus_core::cat;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct Scheme {
    pub name: String,
    /// Position in lists.
    pub index: i64,
    pub listed: bool,
    pub background: Color,
    /// The background blends into this one towards the bottom.
    pub background_stop: Color,
    pub axes: Color,
    pub face: Color,
    /// Surfaces left by something that was subtracted.
    pub cutout: Color,
    pub face_2d: Color,
    pub edge_2d: Color,
    pub crosshair: Color,
    /// Lit softly from above, instead of as the original does it.
    pub studio: bool,
}

pub fn rgb(c: u32) -> Color {
    let part = |shift: u32| (c >> shift & 0xff) as f32 / 255.0;
    [part(16), part(8), part(0), 1.0]
}

impl Default for Scheme {
    fn default() -> Self {
        Scheme {
            name: "Cornfield".into(),
            index: 1000,
            listed: true,
            background: rgb(0xffffe5),
            background_stop: rgb(0xffffe5),
            axes: rgb(0x000000),
            face: rgb(0xf9d72c),
            cutout: rgb(0x9dcb51),
            face_2d: rgb(0x00bf99),
            edge_2d: rgb(0xff0000),
            crosshair: rgb(0x800000),
            studio: false,
        }
    }
}

fn string(j: &Json, key: &str) -> Result<String, String> {
    match j.get(key) {
        Some(Json::String(s)) => Ok(String::from_utf8_lossy(s).into_owned()),
        _ => Err(format!("No such node ({key})")),
    }
}

fn read(text: &[u8]) -> Result<Scheme, String> {
    let j = json::parse(text)?;
    let colors = j.get("colors").ok_or("No such node (colors)")?;
    let get = |key: &str| -> Result<Color, String> {
        let text = string(colors, key)?;
        let known = color::parse(text.as_bytes()).filter(|_| text.len() == 7 && text.starts_with('#'));
        known.ok_or(format!("invalid color value for key '{key}': '{text}'"))
    };
    // Not used by this program, but a scheme without them is not complete.
    for key in ["cgal-face-front", "cgal-face-back", "cgal-edge-front", "cgal-edge-back"] {
        get(key)?;
    }
    Ok(Scheme {
        name: string(&j, "name")?,
        index: match j.get("index") {
            Some(Json::Number(n, _)) => *n as i64,
            _ => return Err("No such node (index)".into()),
        },
        listed: matches!(j.get("show-in-gui"), Some(Json::Bool(true))),
        background: get("background")?,
        background_stop: get("background-stop").or_else(|_| get("background"))?,
        axes: get("axes-color")?,
        face: get("opencsg-face-front")?,
        cutout: get("opencsg-face-back")?,
        face_2d: get("cgal-face-2d")?,
        edge_2d: get("cgal-edge-2d")?,
        crosshair: get("crosshair")?,
        studio: false,
    })
}

/// The built-in scheme and those in `color-schemes/render` below each folder.
pub fn all<P: AsRef<Path>>(folders: impl IntoIterator<Item = P>) -> Result<Vec<Scheme>, HardWarning> {
    let mut schemes = vec![Scheme::default()];
    for folder in folders {
        let files = std::fs::read_dir(folder.as_ref().join("color-schemes/render")).into_iter().flatten().flatten();
        let mut files: Vec<_> = files.map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
        files.sort();
        for path in files {
            match std::fs::read(&path).map_err(|e| e.to_string()).and_then(|t| read(&t)) {
                Ok(s) if schemes.iter().any(|known| known.name == s.name) => {}
                Ok(s) => schemes.push(s),
                Err(e) => {
                    let path = path.to_string_lossy().into_owned();
                    log_plain(Group::None, cat!("Error reading color scheme file: '", path, "': ", e))?;
                }
            }
        }
    }
    schemes.sort_by_key(|s| s.index);
    Ok(schemes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_schemes_are_complete() {
        let project = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let schemes = all([project]).unwrap();
        assert_eq!(schemes.len(), 16);
        let metallic = schemes.iter().find(|s| s.name == "Metallic").unwrap();
        assert_eq!(metallic.background, rgb(0xaaaaff));
        assert_eq!(metallic.background_stop, metallic.background);
    }
}
