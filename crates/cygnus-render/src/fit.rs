//! Places the camera so that what is seen fills the image.

use crate::scene::{Cut, Depth, Scene, Step};
use crate::view;
use cygnus_core::camera::{Camera, Projection};
use cygnus_core::math::tan;
use cygnus_geometry::vector::V3;
use std::ops::Range;

/// The corners of a box.
fn ends([min, max]: [V3; 2]) -> impl Iterator<Item = V3> {
    (0..8).map(move |i| std::array::from_fn(|a| if i >> a & 1 == 0 { min[a] } else { max[a] }))
}

/// How far the camera has to be, and where it has to look, for a side of the image. `places` are
/// across and towards the viewer, and `half` is half the image at a distance of one.
fn reach(places: impl Iterator<Item = [f64; 2]>, half: f64, flat: bool) -> [f64; 2] {
    let toward = if flat { 0.0 } else { 1.0 };
    let (mut a, mut b) = (f64::NEG_INFINITY, f64::NEG_INFINITY);
    for [x, z] in places {
        a = a.max(z * toward + x / half);
        b = b.max(z * toward - x / half);
    }
    [(a + b) / 2.0, (a - b) / 2.0 * half]
}

/// Places that everything in the scene lies between. Shapes that are taken away can be much larger
/// than what is left, so they do not count.
fn outline(scene: &Scene) -> (Vec<Range<u32>>, Vec<V3>) {
    let (mut ranges, mut points) = (Vec::new(), Vec::new());
    for step in &scene.steps {
        match step {
            // Otherwise it is a part of a product, which has been there already.
            Step::Draw(r, style) if style.depth != Depth::Equal => ranges.push(r.clone()),
            Step::Product { shapes, positive: 1, .. } => ranges.extend(shapes.first().cloned()),
            // Where shapes cut each other no corners are known, so the box has to do.
            Step::Product { bounds, .. } if !bounds.is_empty() => points.extend(ends([bounds.min, bounds.max])),
            _ => {}
        }
    }
    (ranges, points)
}

/// The corners of what can be seen, without what was only taken away.
pub fn seen(scene: &Scene) -> Option<[V3; 2]> {
    let (ranges, more) = outline(scene);
    let known = ranges.iter().flat_map(|r| &scene.vertices[r.start as usize..r.end as usize]);
    let points = known.map(|v| v.position.map(f64::from)).chain(more);
    let found = points.fold(None, |found: Option<[V3; 2]>, p| {
        let [min, max] = found.unwrap_or([p; 2]);
        Some([std::array::from_fn(|i| min[i].min(p[i])), std::array::from_fn(|i| max[i].max(p[i]))])
    });
    found.or(scene.corners())
}

/// Turns the camera to the middle of the scene and goes as near as possible. `room` is how much
/// of the image the design may take, up to 1. The direction of the view stays.
pub fn fit(camera: &mut Camera, scene: &Scene, cut: Option<Cut>, room: f64) {
    let Some(mut bounds) = scene.corners() else { return camera.show(None) };
    // What is cut away counts as if it were pressed flat onto the cut.
    let kept = |mut p: V3| {
        if let Some(c) = cut {
            p[c.axis] = if c.upper { p[c.axis].max(c.at) } else { p[c.axis].min(c.at) };
        }
        p
    };
    bounds = bounds.map(kept);
    let [min, max] = bounds;
    let (ranges, more) = outline(scene);
    let points = || {
        let known = ranges.iter().flat_map(|r| &scene.vertices[r.start as usize..r.end as usize]);
        known.map(|v| v.position.map(f64::from)).chain(more.iter().copied()).map(kept)
    };
    let known = points().next().is_some();

    let middle: V3 = std::array::from_fn(|i| (min[i] + max[i]) / 2.0);
    let turn = view::normals(camera);
    let seen = |p: V3| -> V3 { std::array::from_fn(|r| (0..3).map(|i| turn[r][i] * (p[i] - middle[i])).sum()) };
    let flat = camera.projection == Projection::Orthogonal;
    let half = tan(camera.fov / 2.0) * room;
    let sides = [half * camera.width as f64 / camera.height as f64, half];
    let side = |i: usize| {
        if known {
            reach(points().map(|p| seen(p)).map(|p| [p[i], p[2]]), sides[i], flat)
        } else {
            reach(ends(bounds).map(|p| seen(p)).map(|p| [p[i], p[2]]), sides[i], flat)
        }
    };
    let [[across, x], [up, y]] = [side(0), side(1)];
    // Nothing comes too near to be drawn.
    let front = ends(bounds).map(|p| seen(p)[2]).fold(0.0, f64::max);
    let distance = across.max(up).max(front * 1.25);
    if !(distance.is_finite() && distance > 0.0) {
        return camera.show(scene.corners());
    }
    camera.distance = distance;
    // Back from what the viewer sees to the design.
    camera.object_trans = std::array::from_fn(|i| -(middle[i] + turn[0][i] * x + turn[1][i] * y));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Cull, Style, Vertex};
    use cygnus_geometry::vector::Bounds;

    fn scene(points: &[V3], bounds: [V3; 2]) -> Scene {
        let vertex = |p: &V3| Vertex { position: p.map(|x| x as f32), normal: [0.0; 3], color: [0; 4], sides: [0; 4] };
        let style = Style { cull: Cull::Nothing, depth: Depth::Less, write: true };
        let steps = vec![Step::Draw(0..points.len() as u32, style)];
        Scene { steps, vertices: points.iter().map(vertex).collect(), bounds: Bounds { min: bounds[0], max: bounds[1] }, ..Scene::default() }
    }

    /// The outermost place in the image, with 1 at its border.
    fn outermost(camera: &Camera, points: &[V3]) -> f64 {
        let size = [camera.width as f64, camera.height as f64];
        let places = points.iter().map(|p| crate::place_of(camera, *p).expect("in front of the viewer"));
        places.flat_map(|p| [0, 1].map(|i| (p[i] / size[i] * 2.0 - 1.0).abs())).fold(0.0, f64::max)
    }

    #[test]
    fn fills_the_image() {
        let bounds = [[-10.0, 0.0, 5.0], [30.0, 4.0, 90.0]];
        let points: Vec<V3> = ends(bounds).collect();
        let s = scene(&points, bounds);
        for projection in [Projection::Perspective, Projection::Orthogonal] {
            for size in [[800, 600], [300, 900]] {
                for turned in [[55.0, 0.0, 25.0], [0.0, 0.0, 0.0], [90.0, 0.0, 0.0], [120.0, 30.0, 200.0]] {
                    let mut c = Camera { projection, width: size[0], height: size[1], object_rot: turned, ..Camera::default() };
                    fit(&mut c, &s, None, 0.8);
                    let most = outermost(&c, &points);
                    assert!((most - 0.8).abs() < 1e-3, "{projection:?} {size:?} {turned:?}: {most}");
                }
            }
        }
    }

    #[test]
    fn only_counts_what_is_seen() {
        let box_ = [[0.0; 3], [10.0; 3]];
        let mut points: Vec<V3> = ends(box_).collect();
        let mut plain = Camera::default();
        fit(&mut plain, &scene(&points, box_), None, 0.9);
        // Something that is taken away sticks out.
        points.push([500.0, 5.0, 5.0]);
        let bounds = Bounds { min: box_[0], max: box_[1] };
        let mut s = scene(&points, box_);
        s.steps = vec![Step::Product { shapes: vec![0..8, 8..9], positive: 1, bounds }];
        let mut c = Camera::default();
        fit(&mut c, &s, None, 0.9);
        assert_eq!(c.distance, plain.distance);
        // Where shapes cut each other, the box counts.
        s.steps = vec![Step::Product { shapes: vec![0..8, 8..9], positive: 2, bounds }];
        fit(&mut c, &s, None, 0.9);
        assert!((c.distance - plain.distance).abs() < 1e-9);
        // Half of it needs less room.
        fit(&mut c, &s, Some(Cut { axis: 2, at: 2.0, upper: false }), 0.9);
        assert!(c.distance < plain.distance);
        // A needle that points at the viewer is not cut off.
        let needle = [[0.0; 3], [0.1, 0.1, 100.0]];
        fit(&mut c, &scene(&ends(needle).collect::<Vec<_>>(), needle), None, 0.9);
        assert!(c.distance >= 62.0);
    }
}
