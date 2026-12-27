//! Writes geometry in the file formats of other programs.

mod dxf;
mod nef;
mod pdf;
mod threemf;

use crate::evaluate::to_solid;
use crate::mesh::Mesh;
use crate::solid::default_colors;
use crate::vector::{cross, dot, sub, V3};
use crate::{Geometry, Logged};
use cygnus_core::camera::Camera;
use cygnus_core::color::Color;
use cygnus_core::cat;
use cygnus_core::diag::{log_plain, Group};
use cygnus_core::format::Format;
use cygnus_core::numfmt::stream;
use std::collections::HashMap;
use std::fmt::Write;

const CREATOR: &str = "OpenSCAD (https://www.openscad.org/)";

pub struct Info<'a> {
    /// Name of the design.
    pub title: &'a str,
    /// Its file, as it was given.
    pub path: &'a str,
    pub camera: &'a Camera,
    /// Options from the command line, such as `export-svg/fill`. Must be valid.
    pub settings: &'a HashMap<String, String>,
}

impl Info<'_> {
    fn text<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        self.settings.get(key).map_or(default, String::as_str)
    }

    fn number<T: std::str::FromStr>(&self, key: &str, default: T) -> T {
        self.settings.get(key).and_then(|t| t.trim().parse().ok()).unwrap_or(default)
    }

    fn flag(&self, key: &str, default: bool) -> bool {
        self.settings.get(key).map_or(default, |t| matches!(t.trim(), "true" | "1"))
    }
}

/// What a solid has as a Nef polyhedron.
pub struct NefCounts {
    /// Everywhere the surface looks like a plane, bent or not.
    pub simple: bool,
    pub vertices: usize,
    pub edges: usize,
    pub facets: usize,
    pub volumes: usize,
}

/// `None` if the surface is not closed.
pub fn nef_counts(m: &Mesh) -> Option<NefCounts> {
    nef::Complex::new(m).map(|c| c.counts())
}

pub fn is_3d(format: Format) -> bool {
    use Format::*;
    matches!(format, AsciiStl | BinaryStl | Obj | Off | Wrl | ThreeMf | NefDbg | Nef3 | Pov)
}

/// `None` for formats that cannot be written yet. The dimension must fit.
pub fn export(g: &Geometry, format: Format, info: &Info) -> Logged<Option<Vec<u8>>> {
    let text = match format {
        Format::AsciiStl => ascii_stl(g)?,
        Format::BinaryStl => return binary_stl(g).map(Some),
        Format::Obj => obj(g)?,
        Format::Off => off(&g.to_mesh().sorted()),
        Format::Wrl => wrl(&g.to_mesh().sorted()),
        Format::Pov => pov(g, info),
        Format::Svg => svg(g, info),
        Format::Dxf => dxf::write(g),
        Format::Pdf => return pdf::write(g, info).map(Some),
        Format::ThreeMf => return threemf::write(g, info).map(Some),
        Format::Nef3 | Format::NefDbg => {
            let Some(solid) = nef::Complex::new(&to_solid(g)?.to_mesh()) else {
                log_plain(Group::Error, cat!("The surface of the object is not closed"))?;
                return Ok(None);
            };
            if format == Format::Nef3 { solid.write() } else { solid.debug() }
        }
        _ => return Ok(None),
    };
    Ok(Some(text.into_bytes()))
}

/// The shortest text that reads back as the same number.
fn exact(x: f64) -> String {
    let x = x + 0.0;
    if x != 0.0 && !(1e-6..1e21).contains(&x.abs()) { format!("{x:e}") } else { x.to_string() }
}

fn exact_point(v: V3) -> String {
    v.map(exact).join(" ")
}

fn channels(c: Color) -> [u8; 4] {
    c.map(|x| (x.clamp(0.0, 1.0) * 255.0) as u8)
}

fn escaped(text: &str) -> String {
    let mut result = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => result += "&amp;",
            '<' => result += "&lt;",
            '>' => result += "&gt;",
            '"' => result += "&quot;",
            '\'' => result += "&apos;",
            c => result.push(c),
        }
    }
    result
}

/// Triangles, one mesh for each separate object.
fn triangle_meshes(g: &Geometry) -> Logged<Vec<Mesh>> {
    match g {
        Geometry::List(l) => Ok(l.iter().map(triangle_meshes).collect::<Logged<Vec<_>>>()?.concat()),
        g => Ok(vec![g.to_mesh().tessellated()?.sorted()]),
    }
}

/// The normal and corners of every triangle.
fn facets(m: &Mesh) -> impl Iterator<Item = [V3; 4]> + '_ {
    m.faces.iter().map(|f| {
        let [a, b, c] = [0, 1, 2].map(|i| m.vertices[f[i] as usize]);
        let n = cross(sub(b, a), sub(c, a));
        let length = dot(n, n).sqrt();
        [if length > 0.0 { n.map(|x| x / length) } else { n }, a, b, c]
    })
}

fn ascii_stl(g: &Geometry) -> Logged<String> {
    let mut out = String::from("solid OpenSCAD_Model\n");
    for [normal, a, b, c] in triangle_meshes(g)?.iter().flat_map(facets) {
        out += &format!("  facet normal {}\n    outer loop\n", exact_point(normal));
        for v in [a, b, c] {
            out += &format!("      vertex {}\n", exact_point(v));
        }
        out += "    endloop\n  endfacet\n";
    }
    Ok(out + "endsolid OpenSCAD_Model\n")
}

fn binary_stl(g: &Geometry) -> Logged<Vec<u8>> {
    let meshes = triangle_meshes(g)?;
    let mut out = b"OpenSCAD Model\n".to_vec();
    out.resize(80, 0);
    let count: usize = meshes.iter().map(|m| m.faces.len()).sum();
    out.extend((count as u32).to_le_bytes());
    for facet in meshes.iter().flat_map(facets) {
        out.extend(facet.iter().flatten().flat_map(|x| (*x as f32).to_le_bytes()));
        out.extend([0, 0]);
    }
    Ok(out)
}

fn obj(g: &Geometry) -> Logged<String> {
    // Many programs cannot read faces with more than three corners.
    let m = g.to_mesh().tessellated()?.sorted();
    let mut out = String::from("# OpenSCAD obj exporter\n");
    m.vertices.iter().for_each(|v| out += &format!("v {}\n", exact_point(*v)));
    for f in &m.faces {
        out += "f ";
        f.iter().for_each(|v| out += &format!(" {}", v + 1));
        out.push('\n');
    }
    Ok(out)
}

fn off(m: &Mesh) -> String {
    let mut out = format!("OFF\n{} {} 0\n", m.vertices.len(), m.faces.len());
    m.vertices.iter().for_each(|v| out += &format!("{} \n", exact_point(*v)));
    for (i, f) in m.faces.iter().enumerate() {
        out += &f.len().to_string();
        f.iter().for_each(|v| out += &format!(" {v}"));
        if let Some([r, g, b, a]) = m.color_of(i).map(channels) {
            out += &format!(" {r} {g} {b}");
            if a != 255 {
                out += &format!(" {a}");
            }
        }
        out.push('\n');
    }
    out
}

fn wrl(m: &Mesh) -> String {
    let mut out = String::from(
        "#VRML V2.0 utf8\n\nShape {\n\nappearance Appearance { material Material {\nambientIntensity 0.3\n\
         diffuseColor 0.97647 0.843137 0.172549\nspecularColor 0.2 0.2 0.2\nshininess 0.3\n} }\n\n\
         geometry IndexedFaceSet {\n\ncreaseAngle 0.5\n\ncoord Coordinate { point [\n",
    );
    let points: Vec<String> = m.vertices.iter().map(|v| exact_point(*v)).collect();
    out += &points.join(",\n");
    out += "\n] }\n\ncoordIndex [\n";
    for f in &m.faces {
        f.iter().for_each(|v| out += &format!("{v},"));
        out += "-1\n";
    }
    out += "]\n\n";
    if !m.face_colors.is_empty() {
        out += "colorPerVertex FALSE\n\ncolor Color { color [\n";
        for c in &m.colors {
            let [r, g, b, _] = c.map(|x| stream(x as f64));
            out += &format!(" {r} {g} {b},\n");
        }
        out += " 0.976471 0.843137 0.172549, # default colour\n] }\n\ncolorIndex [\n";
        for c in &m.face_colors {
            out += &format!("{} ", usize::try_from(*c).unwrap_or(m.colors.len()));
        }
        out += "]\n\n";
    }
    out + "}\n\n}\n"
}

fn pov(g: &Geometry, info: &Info) -> String {
    let m = g.to_mesh().sorted();
    let list = |v: V3| format!("<{}>", v.map(stream).join(", "));
    let mut out = format!(
        "// Generated by {CREATOR}\n// Source file: {}\n\n\
         // Camera settings are at the bottom of this script\n\n\
         #version 3.7;\nglobal_settings {{ assumed_gamma 1.0 }}\n\
         #declare MATERIAL=finish {{ specular 0.5 roughness 0.001 reflection{{0 0.63 fresnel}} ambient 0 diffuse 0.6 conserve_energy }}\n\
         #declare MATERIAL_INT=interior{{ior 1.32}}\n",
        info.title
    );
    for (i, f) in m.faces.iter().enumerate() {
        let corners = f.iter().chain(f.first()).map(|v| list(m.vertices[*v as usize]));
        let [r, g, b, a] = m.color_of(i).unwrap_or_else(|| {
            let [r, g, b, _] = default_colors()[0];
            [r, g, b, 1.0]
        });
        let color = [r, g, b, 1.0 - a].map(|x| stream(x as f64)).join(", ");
        // Writing to a string cannot fail.
        let _ = write!(
            out,
            "polygon {{ {}, \n{}\ntexture {{ pigment {{ color rgbf <{color}> }} }}\n\
             finish {{ MATERIAL }} interior {{ MATERIAL_INT }}\n}}\n",
            f.len() + 1,
            corners.collect::<Vec<_>>().join(", ")
        );
    }
    let b = g.bounds();
    let positions = [0, 1, 2].map(|i| [b.min[i] - b.size()[i] * 2.0, b.center()[i], b.max[i] + b.size()[i] * 2.0]);
    for x in positions[0] {
        for y in positions[1] {
            for z in positions[2] {
                out += &format!("light_source {{ {} color rgb <0.2, 0.2, 0.2> }}\n", list([x, y, z]));
            }
        }
    }
    let [pitch, yaw, roll] = info.camera.rotation().map(stream);
    out + &format!(
        "camera {{ look_at <0, 0, 0>\n location <0, 0, {}>\n angle {} \
         up <0, 1, 0> right <1, 0, 0> sky <0, 1, 0> right -x*image_width/image_height\n\
         translate {}\nrotate <{pitch}, {yaw} + clock * 3, {roll} + clock>\n}}\n\
         #include \"rad_def.inc\"\n\
         global_settings {{ photons {{ count 20000 autostop 0 jitter .4 }} radiosity {{ Rad_Settings(Radiosity_Normal, off, off) }} }}\n",
        stream(info.camera.distance),
        stream(info.camera.fov),
        list(info.camera.translation()),
    )
}

fn svg(g: &Geometry, info: &Info) -> String {
    let has_stroke = info.flag("export-svg/stroke", true);
    let has_fill = info.flag("export-svg/fill", false);
    let width: f64 = info.number("export-svg/stroke-width", 0.35);
    let paint = |on: bool, key: &str, default: &str| if on { escaped(info.text(key, default)) } else { "none".into() };
    let stroke = paint(has_stroke, "export-svg/stroke-color", "black");
    let fill = paint(has_fill, "export-svg/fill-color", "white");
    let b = g.bounds();
    let pad = if has_stroke { width / 2.0 } else { 0.0 };
    let (left, top) = ((b.min[0] - pad).floor() as i32, (-b.max[1] - pad).floor() as i32);
    let (right, bottom) = ((b.max[0] + pad).ceil() as i32, (-b.min[1] + pad).ceil() as i32);
    let (w, h) = (right.wrapping_sub(left), bottom.wrapping_sub(top));
    let mut out = format!(
        "<?xml version=\"1.0\" standalone=\"no\"?>\n\
         <!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\">\n\
         <svg width=\"{w}mm\" height=\"{h}mm\" viewBox=\"{left} {top} {w} {h}\" \
         xmlns=\"http://www.w3.org/2000/svg\" version=\"1.1\">\n<title>OpenSCAD Model</title>\n"
    );
    let polygons = match g {
        Geometry::List(l) => l.as_slice(),
        g => std::slice::from_ref(g),
    };
    for g in polygons {
        let Geometry::Polygon(p) = g else { continue };
        out += "<path d=\"\n";
        for o in p.outlines.iter().filter(|o| !o.points.is_empty()) {
            for (i, [x, y]) in o.points.iter().enumerate() {
                out += if i == 0 { "M " } else { " L " };
                out += &format!("{},{}", stream(*x), stream(-y));
                if i % 6 == 5 {
                    out.push('\n');
                }
            }
            out += " z\n";
        }
        out += &format!("\" stroke=\"{stroke}\" fill=\"{fill}\" stroke-width=\"{}\"/>\n", stream(width));
    }
    out + "</svg>\n"
}
