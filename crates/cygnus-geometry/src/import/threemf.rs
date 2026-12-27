//! 3MF: XML in a ZIP archive. Parts may be in separate files within it.

use super::{number, words, Source};
use crate::mesh::Mesh;
use crate::solid::{OpType, Solid};
use crate::vector::apply;
use crate::Logged;
use cygnus_core::cat;
use cygnus_core::color::Color;
use cygnus_core::diag::{log_plain, Group};
use cygnus_core::math::{Matrix4, IDENTITY};
use roxmltree::{Document, Node};
use std::collections::HashMap;
use std::io::{Cursor, Read};

type Colors = HashMap<u32, Vec<Color>>;

/// Objects can contain each other only as deep as this.
const MAX_DEPTH: usize = 100;

struct Object {
    mesh: Mesh,
    /// File, number and position of the parts.
    components: Vec<(String, u32, Matrix4)>,
}

struct Model {
    objects: HashMap<(String, u32), Object>,
    items: Vec<(String, u32, Matrix4)>,
    title: Option<String>,
}

fn children<'a, 'b: 'a>(node: Node<'a, 'b>, name: &'static str) -> impl Iterator<Item = Node<'a, 'b>> {
    node.children().filter(move |n| n.is_element() && n.tag_name().name() == name)
}

/// An attribute in any namespace.
fn attribute<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes().find(|a| a.name() == name).map(|a| a.value())
}

fn integer(node: Node, name: &str) -> Option<u32> {
    attribute(node, name)?.trim().parse().ok()
}

fn matrix(node: Node) -> Option<Matrix4> {
    let Some(text) = attribute(node, "transform") else { return Some(IDENTITY) };
    let values = words(text.as_bytes()).into_iter().map(number::<f32>).collect::<Option<Vec<_>>>()?;
    let mut m = IDENTITY;
    if values.len() != 12 {
        return None;
    }
    values.iter().enumerate().for_each(|(i, v)| m[i % 3][i / 3] = *v as f64);
    Some(m)
}

fn multiply(a: &Matrix4, b: &Matrix4) -> Matrix4 {
    let cell = |i: usize, j: usize| (0..4).map(|k| a[i][k] * b[k][j]).sum();
    [0, 1, 2, 3].map(|i| [0, 1, 2, 3].map(|j| cell(i, j)))
}

fn hex_color(text: &str) -> Option<[u8; 4]> {
    let digits = text.trim().strip_prefix('#')?;
    let value = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        6 => Some((value << 8 | 0xff).to_be_bytes()),
        8 => Some(value.to_be_bytes()),
        _ => None,
    }
}

/// All palettes of a file by their number.
fn palettes(resources: Node) -> Colors {
    let mut result = Colors::new();
    for node in resources.children().filter(Node::is_element) {
        let (entry, key) = match node.tag_name().name() {
            "basematerials" => ("base", "displaycolor"),
            "colorgroup" => ("color", "color"),
            _ => continue,
        };
        let Some(id) = integer(node, "id") else { continue };
        let color = |n: Node| {
            let [r, g, b, a] = attribute(n, key).and_then(hex_color).unwrap_or_default();
            // Materials have no transparency.
            [r, g, b, if entry == "base" { 255 } else { a }].map(|x| x as f32 / 255.0)
        };
        result.insert(id, children(node, entry).map(color).collect());
    }
    result
}

fn triangle_color(triangle: Node, object: Node, palettes: &Colors) -> Option<Color> {
    let (id, first) = match integer(triangle, "pid") {
        Some(id) => (id, integer(triangle, "p1")?),
        None => (integer(object, "pid")?, integer(triangle, "p1").or(integer(object, "pindex"))?),
    };
    let palette = palettes.get(&id)?;
    let corner = |name: &str| palette.get(integer(triangle, name).unwrap_or(first) as usize);
    let corners = [corner("p1")?, corner("p2")?, corner("p3")?];
    // Fully transparent black stands for no color.
    if corners.iter().any(|c| **c == [0.0; 4]) {
        return None;
    }
    Some([0, 1, 2, 3].map(|i| ((corners[0][i] + corners[1][i] + corners[2][i]) / 3.0).clamp(0.0, 1.0)))
}

fn read_mesh(node: Node, object: Node, palettes: &Colors) -> Option<Mesh> {
    let mut m = Mesh { triangular: true, ..Default::default() };
    let coordinate = |v: Node, name: &str| number::<f32>(attribute(v, name)?.trim().as_bytes()).map(f64::from);
    for v in children(node, "vertices").flat_map(|n| children(n, "vertex")) {
        m.vertices.push([coordinate(v, "x")?, coordinate(v, "y")?, coordinate(v, "z")?]);
    }
    for t in children(node, "triangles").flat_map(|n| children(n, "triangle")) {
        let face = vec![integer(t, "v1")?, integer(t, "v2")?, integer(t, "v3")?];
        if face.iter().any(|v| *v as usize >= m.vertices.len()) {
            return None;
        }
        m.faces.push(face);
        let index = triangle_color(t, object, palettes).map_or(-1, |c| {
            let known = m.colors.iter().position(|x| *x == c);
            known.unwrap_or_else(|| {
                m.colors.push(c);
                m.colors.len() - 1
            }) as i32
        });
        m.face_colors.push(index);
    }
    if m.colors.is_empty() {
        m.face_colors.clear();
    }
    Some(m)
}

type Archive<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

fn read_part(archive: &mut Archive, path: &str) -> Result<String, String> {
    let mut text = String::new();
    let mut file = archive.by_name(path.trim_start_matches('/')).map_err(|e| e.to_string())?;
    file.read_to_string(&mut text).map_err(|e| e.to_string())?;
    Ok(text)
}

/// Reads one model file, and returns the paths of others it refers to.
fn read_model(text: &str, path: &str, model: &mut Model) -> Result<Vec<String>, String> {
    let document = Document::parse(text).map_err(|e| e.to_string())?;
    let root = document.root_element();
    let bad = || format!("invalid data in '{path}'");
    let mut paths = Vec::new();
    let mut reference = |node: Node| -> Result<(String, u32, Matrix4), String> {
        let target = attribute(node, "path").unwrap_or(path).trim_start_matches('/').to_string();
        if target != path {
            paths.push(target.clone());
        }
        Ok((target, integer(node, "objectid").ok_or_else(bad)?, matrix(node).ok_or_else(bad)?))
    };
    for resources in children(root, "resources") {
        let palettes = palettes(resources);
        for node in children(resources, "object") {
            let id = integer(node, "id").ok_or_else(bad)?;
            let mesh = children(node, "mesh").next().map(|n| read_mesh(n, node, &palettes).ok_or_else(bad));
            let parts = children(node, "components").flat_map(|n| children(n, "component"));
            let components = parts.map(&mut reference).collect::<Result<_, _>>()?;
            let object = Object { mesh: mesh.transpose()?.unwrap_or_default(), components };
            model.objects.insert((path.to_string(), id), object);
        }
    }
    // Only the main file says what to build.
    if model.items.is_empty() {
        let items = children(root, "build").flat_map(|n| children(n, "item"));
        model.items = items.map(&mut reference).collect::<Result<_, _>>()?;
        let title = children(root, "metadata").find(|n| attribute(*n, "name") == Some("Title"));
        model.title = title.and_then(|n| n.text()).map(Into::into);
    }
    Ok(paths)
}

fn read_archive(data: &[u8]) -> Result<Model, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(data)).map_err(|e| e.to_string())?;
    let relationships = read_part(&mut archive, "_rels/.rels")?;
    let relationships = Document::parse(&relationships).map_err(|e| e.to_string())?;
    let is_model = |n: &Node| attribute(*n, "Type").is_some_and(|t| t.ends_with("/3dmodel"));
    let main = relationships.descendants().find(is_model).and_then(|n| attribute(n, "Target"));
    let main = main.ok_or("no model in it")?.trim_start_matches('/').to_string();
    let mut model = Model { objects: HashMap::new(), items: Vec::new(), title: None };
    let mut paths = vec![main];
    let mut next = 0;
    while let Some(path) = paths.get(next).cloned() {
        next += 1;
        for path in read_model(&read_part(&mut archive, &path)?, &path, &mut model)? {
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    Ok(model)
}

impl Model {
    /// Collects all meshes in an object. Returns false if something is missing.
    fn collect(&self, path: &str, id: u32, m: &Matrix4, depth: usize, out: &mut Vec<Mesh>) -> bool {
        let Some(object) = self.objects.get(&(path.to_string(), id)).filter(|_| depth < MAX_DEPTH) else {
            return false;
        };
        if !object.mesh.vertices.is_empty() && !object.mesh.faces.is_empty() {
            // Unlike a normal transformation, mirroring leaves the faces as they are.
            let mut mesh = object.mesh.clone();
            mesh.vertices.iter_mut().for_each(|v| *v = apply(m, *v));
            out.push(mesh);
        }
        let mut parts = object.components.iter();
        parts.all(|(path, id, t)| self.collect(path, *id, &multiply(m, t), depth + 1, out))
    }
}

pub fn read(source: &Source) -> Logged<Mesh> {
    let line = source.loc.first_line;
    let data = std::fs::read(source.path).map_err(|e| e.to_string());
    let model = match data.and_then(|d| read_archive(&d)) {
        Ok(m) => m,
        Err(e) => {
            let m = cat!("Could not read file '", source.path, "', import() at line ", line, ": ", e);
            log_plain(Group::Warning, m)?;
            return Ok(Mesh::default());
        }
    };
    if let Some(title) = model.title.as_deref().filter(|t| !t.is_empty()) {
        log_plain(Group::None, cat!("Reading 3MF with title '", title, "'"))?;
    }
    let mut meshes = Vec::new();
    if !model.items.iter().all(|(path, id, m)| model.collect(path, *id, m, 0, &mut meshes)) {
        log_plain(Group::Warning, cat!("Error collecting meshes, import() at line ", line))?;
        return Ok(Mesh::default());
    }
    if meshes.len() <= 1 {
        return Ok(meshes.pop().unwrap_or_default());
    }
    let solids = meshes.iter().map(Solid::from_mesh).collect::<Logged<Vec<_>>>()?;
    let solids = solids.into_iter().filter(|s| !s.is_empty()).collect();
    Ok(Solid::combine(solids, OpType::Add).map(|s| s.to_mesh()).unwrap_or_default())
}
