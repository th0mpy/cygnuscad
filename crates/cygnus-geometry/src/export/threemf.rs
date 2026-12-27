//! 3MF: XML in a ZIP archive.

use super::{channels, escaped, triangle_meshes, Info, CREATOR};
use crate::solid::default_colors;
use crate::{Geometry, Logged};
use cygnus_core::cat;
use cygnus_core::color::{self, Color};
use cygnus_core::diag::{log_plain, Group};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{Cursor, Write};
use std::time::{SystemTime, UNIX_EPOCH};
use zip::write::SimpleFileOptions;

const CONTENT_TYPES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>
"#;

const RELATIONSHIPS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel" Target="/3D/3dmodel.model" Id="rel0"/></Relationships>
"#;

/// A random identifier, which the format asks for.
fn uuid() -> String {
    let random = || RandomState::new().build_hasher().finish();
    let (a, b) = (random(), random());
    let (version, variant) = (0x4000 | a & 0xfff, 0x8000 | b >> 48 & 0x3fff);
    format!("{:08x}-{:04x}-{version:04x}-{variant:04x}-{:012x}", a >> 32, a >> 16 & 0xffff, b & 0xffff_ffff_ffff)
}

/// The time in UTC as `2026-01-31T12:00:00Z`.
pub(super) fn now() -> String {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let (h, m, s) = (seconds / 3600 % 24, seconds / 60 % 60, seconds % 60);
    // Years that start in March have the leap day at their end.
    let day = seconds / 86400 + 719_468;
    let era = day / 146_097;
    let of_era = day % 146_097;
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let date = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + (month <= 2) as u64;
    format!("{year:04}-{month:02}-{date:02}T{h:02}:{m:02}:{s:02}Z")
}

fn fixed(x: f64, precision: usize) -> String {
    let text = format!("{:.precision$}", x as f32);
    if text.bytes().all(|b| matches!(b, b'0' | b'.' | b'-')) { "0".into() } else { text }
}

/// The palette that triangles refer to.
struct Materials {
    /// Named materials, instead of plain colors.
    named: bool,
    /// The color of each entry, except where nothing may refer to it.
    entries: Vec<(Option<Color>, [u8; 4])>,
}

impl Materials {
    fn index(&mut self, c: Color) -> usize {
        self.entries.iter().position(|e| e.0 == Some(c)).unwrap_or_else(|| {
            self.entries.push((Some(c), channels(c)));
            self.entries.len() - 1
        })
    }

    fn xml(&self) -> String {
        let hex = |c: [u8; 4]| format!("#{:02X}{:02X}{:02X}{:02X}", c[0], c[1], c[2], c[3]);
        let mut out = String::from(if self.named { "\t\t<basematerials id=\"1\">\n" } else { "\t\t<m:colorgroup id=\"1\">\n" });
        for (i, (_, c)) in self.entries.iter().enumerate() {
            let name = if i == 0 { "Default".into() } else { format!("Color {i}") };
            out += &if self.named {
                format!("\t\t\t<base name=\"{name}\" displaycolor=\"{}\"/>\n", hex(*c))
            } else {
                format!("\t\t\t<m:color color=\"{}\"/>\n", hex(*c))
            };
        }
        out + if self.named { "\t\t</basematerials>\n" } else { "\t\t</m:colorgroup>\n" }
    }
}

fn materials(info: &Info) -> Option<Materials> {
    let mode = info.text("export-3mf/color-mode", "model");
    if mode == "none" {
        return None;
    }
    let named = info.text("export-3mf/material-type", "basematerial") == "basematerial";
    let chosen = (mode != "model").then(|| color::parse(info.text("export-3mf/color", "#f9d72c").as_bytes()));
    let default = chosen.flatten().unwrap_or_else(|| default_colors()[0]);
    let [r, g, b, a] = channels(default);
    let first = (named.then_some(default), [r, g, b, if named { 255 } else { a }]);
    Some(Materials { named, entries: vec![first] })
}

fn metadata(info: &Info) -> String {
    if !info.flag("export-3mf/add-meta-data", true) {
        return String::new();
    }
    let option = |key: &str| info.text(&format!("export-3mf/meta-data-{key}"), "").to_string();
    let title = option("title");
    let entries = [
        ("Title", if title.is_empty() { info.title.into() } else { title }),
        ("Application", CREATOR.into()),
        ("CreationDate", now()),
        ("Designer", option("designer")),
        ("Description", option("description")),
        ("Copyright", option("copyright")),
        ("LicenseTerms", option("license-terms")),
        ("Rating", option("rating")),
    ];
    let line = |(name, value): &(&str, String)| {
        format!("\t<metadata name=\"{name}\" preserve=\"1\">{}</metadata>\n", escaped(value))
    };
    entries.iter().filter(|e| !e.1.is_empty()).map(line).collect()
}

pub fn write(g: &Geometry, info: &Info) -> Logged<Vec<u8>> {
    let meshes = triangle_meshes(g)?;
    let precision = info.number("export-3mf/decimal-precision", 6);
    let colorful = info.text("export-3mf/color-mode", "model") == "model";
    let mut materials = materials(info);
    let first_id = 1 + materials.is_some() as usize;
    let (mut objects, mut items) = (String::new(), String::new());
    for (i, m) in meshes.iter().enumerate() {
        let several = matches!(g, Geometry::List(_));
        let name = if several { format!("OpenSCAD Model {}", i + 1) } else { "OpenSCAD Model".into() };
        let part = if several { format!(" partnumber=\"Part {}\"", i + 1) } else { String::new() };
        let id = first_id + i;
        let palette = if materials.is_some() { " pid=\"1\" pindex=\"0\"" } else { "" };
        items += &format!("\t\t<item objectid=\"{id}\"{part} p:UUID=\"{}\"/>\n", uuid());
        objects += &format!("\t\t<object id=\"{id}\" name=\"{name}\" type=\"model\" p:UUID=\"{}\"{palette}>\n", uuid());
        objects += "\t\t\t<mesh>\n\t\t\t\t<vertices>\n";
        for v in &m.vertices {
            let [x, y, z] = v.map(|x| fixed(x, precision));
            objects += &format!("\t\t\t\t\t<vertex x=\"{x}\" y=\"{y}\" z=\"{z}\"/>\n");
        }
        objects += "\t\t\t\t</vertices>\n\t\t\t\t<triangles>\n";
        for (i, f) in m.faces.iter().enumerate() {
            let color = m.color_of(i).filter(|_| colorful);
            // The first entry is the default of the whole object.
            let index = color.and_then(|c| Some(materials.as_mut()?.index(c))).unwrap_or(0);
            let color = if index > 0 { format!(" pid=\"1\" p1=\"{index}\"") } else { String::new() };
            objects += &format!("\t\t\t\t\t<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"{color}/>\n", f[0], f[1], f[2]);
        }
        objects += "\t\t\t\t</triangles>\n\t\t\t</mesh>\n\t\t</object>\n";
    }
    let model = format!(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n\
         <model xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\" unit=\"{}\" xml:lang=\"en-US\" \
         xmlns:m=\"http://schemas.microsoft.com/3dmanufacturing/material/2015/02\" \
         xmlns:p=\"http://schemas.microsoft.com/3dmanufacturing/production/2015/06\">\n\
         {}\t<resources>\n{}{objects}\t</resources>\n\t<build p:UUID=\"{}\">\n{items}\t</build>\n</model>\n",
        info.text("export-3mf/unit", "millimeter"),
        metadata(info),
        materials.map(|m| m.xml()).unwrap_or_default(),
        uuid(),
    );
    match archive(&model) {
        Ok(data) => Ok(data),
        Err(e) => {
            log_plain(Group::Error, cat!("Can't write 3MF file: ", e.to_string()))?;
            Ok(Vec::new())
        }
    }
}

fn archive(model: &str) -> zip::result::ZipResult<Vec<u8>> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let files = [("[Content_Types].xml", CONTENT_TYPES), ("_rels/.rels", RELATIONSHIPS), ("3D/3dmodel.model", model)];
    for (name, content) in files {
        let large = content.len() as u64 >= u32::MAX as u64;
        zip.start_file(name, SimpleFileOptions::default().large_file(large))?;
        zip.write_all(content.as_bytes())?;
    }
    Ok(zip.finish()?.into_inner())
}
