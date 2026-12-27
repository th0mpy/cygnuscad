//! Closed shapes that can be combined. A thin layer over the Manifold library
//! that also keeps track of colors.

use crate::mesh::{single, Mesh};
use crate::polygon::{Outline, Polygon};
use crate::repair;
use crate::vector::{Bounds, V3};
use crate::Logged;
use manifold_rust::csg_tree::{CsgLeafNode, CsgNode};
use manifold_rust::linalg::{Mat3x4, Vec3};
use manifold_rust::manifold::Manifold;
use manifold_rust::types::{Error, MeshGL64};
pub use manifold_rust::types::OpType;
use cygnus_core::cat;
use cygnus_core::color::Color;
use cygnus_core::diag::{log_plain, Group};
use cygnus_core::math::Matrix4;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};

thread_local!(static COLORS: Cell<[Color; 2]> = const {
    Cell::new([
        [0xf9 as f32 / 255.0, 0xd7 as f32 / 255.0, 0x2c as f32 / 255.0, 1.0],
        [0x9d as f32 / 255.0, 0xcb as f32 / 255.0, 0x51 as f32 / 255.0, 1.0],
    ])
});

/// The colors of faces without a color of their own: made by the shape itself,
/// and by something that was cut away.
pub fn default_colors() -> [Color; 2] {
    COLORS.with(Cell::get)
}

/// Follows the color scheme.
pub fn set_default_colors(colors: [Color; 2]) {
    COLORS.with(|c| c.set(colors));
}

#[derive(Clone)]
pub struct Solid {
    /// Moves are collected and only carried out when needed.
    leaf: RefCell<CsgLeafNode>,
    /// Where faces came from.
    origins: BTreeSet<u32>,
    colors: BTreeMap<u32, Color>,
    subtracted: BTreeSet<u32>,
    pub convexity: i32,
}

impl std::fmt::Debug for Solid {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "Solid with {} vertices", self.leaf.borrow().num_vert())
    }
}

impl From<Manifold> for Solid {
    fn from(m: Manifold) -> Self {
        let origin = u32::try_from(m.original_id()).ok();
        Solid {
            leaf: RefCell::new(CsgLeafNode::new(m.into_impl())),
            origins: origin.into_iter().collect(),
            colors: BTreeMap::new(),
            subtracted: BTreeSet::new(),
            convexity: 1,
        }
    }
}

fn status_name(e: Error) -> &'static str {
    match e {
        Error::NoError => "NoError",
        Error::NonFiniteVertex => "NonFiniteVertex",
        Error::NotManifold => "NotManifold",
        Error::VertexOutOfBounds => "VertexOutOfBounds",
        Error::PropertiesWrongLength => "PropertiesWrongLength",
        Error::MissingPositionProperties => "MissingPositionProperties",
        Error::MergeVectorsDifferentLengths => "MergeVectorsDifferentLengths",
        Error::MergeIndexOutOfBounds => "MergeIndexOutOfBounds",
        Error::TransformWrongLength => "TransformWrongLength",
        Error::RunIndexWrongLength => "RunIndexWrongLength",
        Error::FaceIdWrongLength => "FaceIDWrongLength",
        _ => "unknown",
    }
}

/// Fails if the triangles do not form a closed surface.
fn from_triangles(mesh: &Mesh) -> Result<Solid, Error> {
    let mut groups: Vec<(Option<Color>, Vec<usize>)> = Vec::new();
    for i in 0..mesh.faces.len() {
        let color = mesh.color_of(i);
        match groups.iter_mut().find(|g| g.0 == color) {
            Some(g) => g.1.push(i),
            None => groups.push((color, vec![i])),
        }
    }
    groups.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let first = Manifold::reserve_ids(groups.len() as u32);
    let mut colors = BTreeMap::new();
    let mut origins = BTreeSet::new();
    let mut gl = MeshGL64 {
        num_prop: 3,
        vert_properties: mesh.vertices.iter().flatten().copied().collect(),
        ..Default::default()
    };
    for (id, (color, faces)) in (first..).zip(groups) {
        colors.extend(color.map(|c| (id, c)));
        origins.insert(id);
        gl.run_index.push(gl.tri_verts.len() as u64);
        gl.run_original_id.push(id);
        gl.tri_verts.extend(faces.iter().flat_map(|f| &mesh.faces[*f]).map(|v| u64::from(*v)));
    }
    gl.run_index.push(gl.tri_verts.len() as u64);
    let mut m = Manifold::from_mesh_gl64(&gl);
    if m.status() != Error::NoError {
        gl.merge();
        m = Manifold::from_mesh_gl64(&gl);
    }
    if m.status() != Error::NoError {
        // Triangles between corners this close are gone already, which leaves slits.
        let mut same = HashMap::new();
        for v in &mut gl.tri_verts {
            // Adding zero makes no difference between 0 and -0.
            let at = single(mesh.vertices[*v as usize]).map(|x| (x + 0.0).to_bits());
            *v = *same.entry(at).or_insert(*v);
        }
        gl.merge_from_vert.clear();
        gl.merge_to_vert.clear();
        m = Manifold::from_mesh_gl64(&gl);
    }
    if m.status() != Error::NoError {
        return Err(m.status());
    }
    // The library's own volume has no sign.
    if mesh.signed_volume() < 0.0 {
        gl.tri_verts.chunks_exact_mut(3).for_each(|t| t.swap(1, 2));
        m = Manifold::from_mesh_gl64(&gl);
    }
    Ok(Solid { origins, colors, ..Solid::from(m) })
}

fn vec3(v: V3) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

impl Solid {
    /// Tries to mend the mesh if it is not closed. The result may be empty.
    pub fn from_mesh(mesh: &Mesh) -> Logged<Solid> {
        Ok(Solid::try_from_mesh(mesh)?.unwrap_or_else(|| Manifold::empty().into()))
    }

    /// Gives nothing if the mesh cannot be mended.
    pub fn try_from_mesh(mesh: &Mesh) -> Logged<Option<Solid>> {
        let solid = match from_triangles(&mesh.tessellated()?) {
            Ok(s) => s,
            Err(e) => {
                log_plain(Group::Warning, cat!(
                    "PolySet -> Manifold conversion failed: ", status_name(e),
                    "\nTrying to repair and reconstruct mesh.."
                ))?;
                let repaired = repair::repair(mesh)?;
                match repaired.as_ref().map(from_triangles) {
                    None => Manifold::empty().into(),
                    Some(Ok(s)) => s,
                    Some(Err(e)) => {
                        let m = cat!("[manifold] Surface_mesh -> Manifold conversion failed: ", status_name(e));
                        log_plain(Group::Error, m)?;
                        return Ok(None);
                    }
                }
            }
        };
        Ok(Some(Solid { convexity: mesh.convexity, ..solid }))
    }

    pub fn hull(points: &[V3]) -> Solid {
        let points: Vec<Vec3> = points.iter().map(|p| vec3(*p)).collect();
        Manifold::hull(&points).into()
    }

    /// Carries out pending moves.
    fn settled(&self) -> CsgLeafNode {
        let mut leaf = self.leaf.borrow_mut();
        if leaf.transform != Mat3x4::identity() {
            *leaf = CsgLeafNode::new(leaf.get_impl());
        }
        leaf.clone()
    }

    fn manifold(&self) -> Manifold {
        Manifold::from_impl(self.settled().get_impl())
    }

    pub fn is_empty(&self) -> bool {
        self.settled().p_impl.is_empty()
    }

    pub fn vertices(&self) -> Vec<V3> {
        self.settled().p_impl.vert_pos.iter().map(|v| [v.x, v.y, v.z]).collect()
    }

    /// Lines that describe it in the statistics.
    pub fn describe(&self) -> [(&'static str, String); 4] {
        let m = self.manifold();
        [
            ("Status:     ", status_name(m.status()).into()),
            ("Genus:      ", m.genus().to_string()),
            ("Vertices:   ", format!("{:6}", m.num_vert())),
            ("Facets:     ", format!("{:6}", m.num_tri())),
        ]
    }

    pub fn counts(&self) -> (usize, usize) {
        let m = self.manifold();
        (m.num_vert(), m.num_tri())
    }

    pub fn bounds(&self) -> Bounds {
        if self.is_empty() {
            return Bounds::default();
        }
        let b = self.settled().p_impl.bbox;
        Bounds { min: [b.min.x, b.min.y, b.min.z], max: [b.max.x, b.max.y, b.max.z] }
    }

    pub fn transform(&mut self, m: &Matrix4) {
        let column = |j: usize| Vec3::new(m[0][j], m[1][j], m[2][j]);
        let m = Mat3x4::from_cols(column(0), column(1), column(2), column(3));
        let leaf = self.leaf.get_mut();
        *leaf = leaf.apply_transform(m);
    }

    /// Combines the first solid with all others.
    pub fn combine(solids: Vec<Solid>, op: OpType) -> Option<Solid> {
        let mut solids = solids.into_iter();
        let mut result = solids.next()?;
        // All at once, so that the library can choose the best order itself.
        let mut nodes = vec![CsgNode::leaf_node(result.settled())];
        for s in solids {
            nodes.push(CsgNode::leaf_node(s.settled()));
            if op == OpType::Subtract {
                for id in &s.origins {
                    match s.colors.get(id) {
                        Some(c) => {
                            result.colors.insert(*id, *c);
                        }
                        None => {
                            result.subtracted.insert(*id);
                        }
                    }
                }
            } else {
                for (id, c) in s.colors {
                    result.colors.entry(id).or_insert(c);
                }
                result.subtracted.extend(s.subtracted);
            }
            result.origins.extend(s.origins);
        }
        if nodes.len() > 1 {
            result.leaf = RefCell::new(CsgLeafNode::new(CsgNode::op_n(op, nodes).evaluate()));
        }
        Some(result)
    }

    pub fn minkowski(&self, other: &Solid) -> Solid {
        self.manifold().minkowski_sum(&other.manifold()).into()
    }

    /// The same shape with new numbers for where its faces came from.
    fn renumbered(&self) -> Solid {
        let mut gl = self.manifold().get_mesh_gl64(-1);
        let first = Manifold::reserve_ids(gl.run_original_id.len() as u32);
        let (mut origins, mut subtracted) = (BTreeSet::new(), BTreeSet::new());
        let mut colors = BTreeMap::new();
        for (new, id) in (first..).zip(&mut gl.run_original_id) {
            origins.insert(new);
            colors.extend(self.colors.get(id).map(|c| (new, *c)));
            if self.subtracted.contains(id) {
                subtracted.insert(new);
            }
            *id = new;
        }
        let m = Manifold::from_mesh_gl64(&gl);
        if m.status() != Error::NoError {
            return self.clone();
        }
        Solid { origins, colors, subtracted, convexity: self.convexity, ..Solid::from(m) }
    }

    /// Combines the first solid with all others, and marks faces as CGAL does: what
    /// was cut away from a shape counts as solid again when the shape is cut away.
    pub fn combine_marked(solids: Vec<Solid>, op: OpType) -> Option<Solid> {
        let mut known = BTreeSet::new();
        let mut marks = BTreeSet::new();
        let mut separate = Vec::new();
        for (i, s) in solids.into_iter().enumerate() {
            let s = if known.is_disjoint(&s.origins) { s } else { s.renumbered() };
            known.extend(&s.origins);
            if op == OpType::Subtract && i > 0 {
                marks.extend(s.origins.difference(&s.subtracted));
            } else {
                marks.extend(&s.subtracted);
            }
            separate.push(s);
        }
        let mut result = Solid::combine(separate, op)?;
        result.subtracted = marks;
        Some(result)
    }

    /// Refuses meshes that are open or whose faces disagree about the outside.
    /// `snapped` is the mesh with its vertices on a grid, which closes tiny gaps.
    pub fn from_closed_mesh(mesh: &Mesh, snapped: &Mesh) -> Logged<Solid> {
        for m in [snapped, mesh] {
            if let Ok(s) = from_triangles(&m.tessellated()?) {
                return Ok(Solid { convexity: mesh.convexity, ..s });
            }
        }
        if repair::is_consistent(&mesh.tessellated()?) {
            return Solid::from_mesh(mesh);
        }
        log_plain(Group::Error, cat!("The given mesh is not closed! Unable to convert to CGALNefGeometry."))?;
        Ok(Manifold::empty().into())
    }

    pub fn forget_colors(&mut self) {
        self.colors.clear();
    }

    /// Forgets where faces came from.
    pub fn into_original(self) -> Solid {
        let mut m = self.manifold();
        if m.original_id() < 0 {
            m = m.as_original();
        }
        Solid { convexity: self.convexity, ..m.into() }
    }

    pub fn set_color(&mut self, c: Color) {
        *self = self.clone().into_original();
        self.colors = self.origins.iter().map(|id| (*id, c)).collect();
    }

    /// The cut through the plane at height zero, or the whole shadow.
    pub fn section(&self, cut: bool) -> Polygon {
        let m = self.manifold();
        let section = if cut { m.slice(0.0) } else { m.project() };
        let mut result = Polygon { convexity: 1, ..Default::default() };
        for path in section.to_polygons() {
            let points = path.iter().map(|v| [v.x, v.y]).collect();
            result.outlines.push(Outline { points, positive: true });
        }
        result
    }

    pub fn to_mesh(&self) -> Mesh {
        let gl = self.manifold().get_mesh_gl64(-1);
        let stride = gl.num_prop.max(3) as usize;
        let mut mesh = Mesh {
            vertices: gl.vert_properties.chunks_exact(stride).map(|v| [v[0], v[1], v[2]]).collect(),
            triangular: true,
            convexity: self.convexity,
            ..Default::default()
        };
        let [front_color, back_color] = default_colors();
        let (mut front, mut back) = (None, None);
        for (run, id) in gl.run_original_id.iter().enumerate() {
            let range = gl.run_index[run] as usize..gl.run_index[run + 1] as usize;
            if range.is_empty() {
                continue;
            }
            let colors = &mut mesh.colors;
            let mut push = |c| {
                colors.push(c);
                colors.len() - 1
            };
            // The defaults have entries of their own, also when a color is equal.
            let index = if self.subtracted.contains(id) {
                *back.get_or_insert_with(|| push(back_color))
            } else if let Some(c) = self.colors.get(id) {
                let mut c = *c;
                (0..4).filter(|i| c[*i] < 0.0).collect::<Vec<_>>().iter().for_each(|i| c[*i] = front_color[*i]);
                let same = |(i, x): (usize, &Color)| *x == c && Some(i) != front && Some(i) != back;
                let known = colors.iter().enumerate().position(same);
                known.unwrap_or_else(|| {
                    colors.push(c);
                    colors.len() - 1
                })
            } else {
                *front.get_or_insert_with(|| push(front_color))
            };
            let triangles = gl.tri_verts[range].chunks_exact(3);
            mesh.faces.extend(triangles.map(|t| t.iter().map(|v| *v as u32).collect()));
            mesh.face_colors.resize(mesh.faces.len(), index as i32);
        }
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes::cube;
    use crate::vector::translation;

    fn solid(mesh: &Mesh) -> Solid {
        Solid::from_mesh(mesh).ok().expect("warnings are not fatal")
    }

    fn cube_at(x: f64) -> Solid {
        let mut m = cube([2.0; 3], false);
        m.transform(&translation([x, 0.0, 0.0]));
        solid(&m)
    }

    fn volume(s: Solid) -> f64 {
        (s.to_mesh().signed_volume() * 1e6).round() / 1e6
    }

    #[test]
    fn closes_slits_of_dropped_triangles() {
        // The top has an extra corner next to another, and a triangle between them.
        let near = 1.0 - 1e-9;
        let mesh = Mesh {
            vertices: vec![[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [near, 0.0, 0.0]],
            faces: vec![vec![0, 2, 1], vec![0, 4, 3], vec![4, 1, 3], vec![0, 1, 4], vec![0, 3, 2], vec![1, 2, 3]],
            ..Default::default()
        };
        let s = from_triangles(&mesh.tessellated().ok().unwrap()).ok().expect("it is closed");
        assert_eq!(volume(s), 0.166667);
    }

    #[test]
    fn combines() {
        let combined = |op| Solid::combine(vec![cube_at(0.0), cube_at(1.0)], op).map(volume);
        assert_eq!(combined(OpType::Add), Some(12.0));
        assert_eq!(combined(OpType::Intersect), Some(4.0));
        assert_eq!(combined(OpType::Subtract), Some(4.0));
    }

    #[test]
    fn turns_inside_out_shapes() {
        let mut m = cube([2.0; 3], false);
        m.faces.iter_mut().for_each(|f| f.reverse());
        assert_eq!(volume(solid(&m)), 8.0);
        let cut = Solid::combine(vec![cube_at(1.0), solid(&m)], OpType::Subtract);
        assert_eq!(cut.map(volume), Some(4.0));
    }

    /// One operation for each would take minutes.
    #[test]
    fn joins_many() {
        let cubes = (0..3000).map(|i| cube_at(3.0 * i as f64)).collect();
        assert_eq!(Solid::combine(cubes, OpType::Add).map(volume), Some(24000.0));
    }
}
