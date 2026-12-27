//! Mends meshes that are not closed, or whose faces point in both directions.

use crate::mesh::{Builder, Mesh};
use crate::solid::Solid;
use crate::Logged;
use cygnus_core::cat;
use cygnus_core::curve::GRID_FINE;
use cygnus_core::diag::{log_plain, Group};
use std::collections::{HashMap, HashSet};

/// Whether every side of a triangle has one of a neighbour that runs the other way,
/// going by where the corners are.
pub fn is_consistent(mesh: &Mesh) -> bool {
    let at = |i: u32| mesh.vertices[i as usize].map(|x| (x + 0.0).to_bits());
    let mut open: HashMap<([u64; 3], [u64; 3]), i32> = HashMap::new();
    for f in &mesh.faces {
        for i in 0..f.len() {
            let (a, b) = (at(f[i]), at(f[(i + 1) % f.len()]));
            *open.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
        }
    }
    open.iter().all(|((a, b), n)| a == b || *n == 0)
}

/// Turns faces so that neighbours agree on what is outside. Returns whether
/// the surface is closed.
fn orient(mesh: &mut Mesh) -> bool {
    let mut sides: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
    let edges = |f: &[u32]| [(f[0], f[1]), (f[1], f[2]), (f[2], f[0])];
    for (i, f) in mesh.faces.iter().enumerate() {
        for (a, b) in edges(f) {
            sides.entry((a.min(b), a.max(b))).or_default().push(i);
        }
    }
    let mut seen = vec![false; mesh.faces.len()];
    for start in 0..mesh.faces.len() {
        if std::mem::replace(&mut seen[start], true) {
            continue;
        }
        let mut part = vec![start];
        let mut next = 0;
        while let Some(i) = part.get(next).copied() {
            next += 1;
            for (a, b) in edges(&mesh.faces[i]) {
                let neighbours = &sides[&(a.min(b), a.max(b))];
                // Where more than two faces meet, nothing can be concluded.
                let [x, y] = neighbours[..] else { continue };
                let other = if x == i { y } else { x };
                if std::mem::replace(&mut seen[other], true) {
                    continue;
                }
                if edges(&mesh.faces[other]).contains(&(a, b)) {
                    mesh.faces[other].reverse();
                }
                part.push(other);
            }
        }
        let shell = Mesh {
            vertices: mesh.vertices.clone(),
            faces: part.iter().map(|i| mesh.faces[*i].clone()).collect(),
            ..Default::default()
        };
        if shell.signed_volume() < 0.0 {
            part.iter().for_each(|i| mesh.faces[*i].reverse());
        }
    }
    sides.values().all(|s| s.len() % 2 == 0)
}

/// The result has only triangles. `None` if nothing is left.
pub fn repair(mesh: &Mesh) -> Logged<Option<Mesh>> {
    let mut mesh = mesh.clone();
    mesh.quantize(GRID_FINE);
    let mesh = mesh.tessellated()?;
    if mesh.is_convex() {
        if mesh.vertices.len() <= 3 {
            return Ok(None);
        }
        return Ok(Some(Solid::hull(&mesh.vertices).to_mesh()));
    }
    let mut builder = Builder::default();
    builder.add_mesh(&mesh);
    let mut mesh = builder.build();
    let mut seen = HashSet::new();
    mesh.faces.retain(|f| {
        let mut f = f.clone();
        f.sort_unstable();
        seen.insert(f)
    });
    mesh.colors.clear();
    mesh.face_colors.clear();
    if !orient(&mut mesh) {
        log_plain(Group::Error, cat!("[manifold] Input mesh is not closed!"))?;
    }
    Ok(Some(mesh))
}
