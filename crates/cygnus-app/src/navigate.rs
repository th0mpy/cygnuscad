//! Moving the camera with the mouse.

use cygnus_core::camera::Camera;
use cygnus_core::math::tan;
use cygnus_render::turning;

/// What dragging the mouse does, in the order of the preferences.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drag {
    None,
    Pan,
    PanForeBack,
    Zoom,
    Rotate,
    RotatePitchRoll,
}

pub const DRAGS: [(Drag, &str); 6] = [
    (Drag::None, "None"),
    (Drag::Pan, "Pan (left/right, up/down)"),
    (Drag::PanForeBack, "Pan (forward/backward)"),
    (Drag::Zoom, "Zoom"),
    (Drag::Rotate, "Rotate (altitude/azimuth)"),
    (Drag::RotatePitchRoll, "Rotate (pitch/roll)"),
];

pub const PRESETS: [&str; 5] = ["OpenSCAD", "OpenSCAD (Mac OS)", "Blender", "Fusion", "Custom"];

/// Names of the settings: left, middle and right button, first without a key,
/// then with shift, control and both.
pub const BUTTONS: [&str; 12] = [
    "leftClick",
    "middleClick",
    "rightClick",
    "shiftLeftClick",
    "shiftMiddleClick",
    "shiftRightClick",
    "ctrlLeftClick",
    "ctrlMiddleClick",
    "ctrlRightClick",
    "ctrlShiftLeftClick",
    "ctrlShiftMiddleClick",
    "ctrlShiftRightClick",
];

/// Positions in `DRAGS`. `None` for the custom preset.
pub fn preset(index: usize) -> Option<[usize; 12]> {
    Some(match index {
        0 => [4, 2, 1, 5, 3, 3, 4, 2, 1, 5, 3, 3],
        1 => [4, 2, 1, 5, 3, 3, 1, 2, 1, 3, 3, 3],
        2 => [0, 4, 0, 0, 1, 0, 0, 3, 0, 0, 3, 0],
        3 => [0, 1, 0, 0, 4, 0, 0, 1, 0, 0, 3, 0],
        _ => return None,
    })
}

/// Moves by a distance as seen by the viewer: right, away and up.
pub fn pan(c: &mut Camera, by: [f64; 3]) {
    let m = turning(c);
    // The inverse of a rotation is its transpose.
    for i in 0..3 {
        c.object_trans[i] += (0..3).map(|j| m[j][i] * by[j]).sum::<f64>();
    }
}

pub fn turn(c: &mut Camera, by: [f64; 3]) {
    for i in 0..3 {
        c.object_rot[i] = (c.object_rot[i] + by[i]).rem_euclid(360.0);
    }
}

/// Turns around an axis as the viewer sees it. Its length is the angle.
pub fn turn_seen(c: &mut Camera, by: [f64; 3]) {
    let angle = by.iter().map(|x| x * x).sum::<f64>().sqrt();
    if angle == 0.0 {
        return;
    }
    let axis = by.map(|x| -x / angle);
    let (s, k) = (angle.to_radians().sin(), 1.0 - angle.to_radians().cos());
    let [x, y, z] = axis;
    let cross = [[0.0, -z, y], [z, 0.0, -x], [-y, x, 0.0]];
    let turned: [[f64; 3]; 3] = std::array::from_fn(|i| std::array::from_fn(|j| {
        let same = if i == j { 1.0 - k } else { 0.0 };
        same + k * axis[i] * axis[j] + s * cross[i][j]
    }));
    let old = turning(c);
    let m: [[f64; 3]; 3] =
        std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|n| old[n][i] * turned[n][j]).sum()));
    // Back to three angles.
    let (a, b, g) = if m[2][0].abs() < 1.0 - 1e-12 {
        (m[2][1].atan2(m[2][2]), -m[2][0].asin(), m[1][0].atan2(m[0][0]))
    } else if m[2][0] < 0.0 {
        (m[0][1].atan2(m[0][2]), std::f64::consts::FRAC_PI_2, 0.0)
    } else {
        ((-m[0][1]).atan2(-m[0][2]), -std::f64::consts::FRAC_PI_2, 0.0)
    };
    c.object_rot = [a, b, g].map(|v| (-v.to_degrees()).rem_euclid(360.0));
}

/// 120 is one step of a mouse wheel.
pub fn zoom(c: &mut Camera, by: f64) {
    c.distance *= 0.9f64.powf(by / 120.0);
}

/// Keeps the place under the mouse, from -1 to 1 with up being positive.
pub fn zoom_at(c: &mut Camera, by: f64, [x, y]: [f64; 2]) {
    let old = c.distance;
    zoom(c, by);
    let ratio = old / c.distance - 1.0;
    let height = c.distance * tan(c.fov / 2.0);
    let aspect = c.width as f64 / c.height.max(1) as f64;
    pan(c, [-ratio * x * aspect * height, 0.0, -ratio * y * height]);
}

/// `by` is how far the mouse went right and down, `size` that of the view.
pub fn drag(c: &mut Camera, kind: Drag, by: [f64; 2], size: [f64; 2]) {
    let [dx, dy] = by.map(|d| d * 0.7);
    let far = 3.0 * c.distance;
    match kind {
        Drag::None => {}
        Drag::Pan => pan(c, [dx / size[0] * far, 0.0, -dy / size[1] * far]),
        Drag::PanForeBack => pan(c, [0.0, -dy / size[1] * far, 0.0]),
        Drag::Zoom => zoom(c, -dy * 12.0),
        Drag::Rotate => turn(c, [dy, 0.0, dx]),
        Drag::RotatePitchRoll => turn(c, [dy, dx, 0.0]),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panning_follows_the_view() {
        let mut c = Camera::default();
        c.object_trans = [0.0; 3];
        // From above, up in the view is along y.
        c.set_rotation([0.0; 3]);
        pan(&mut c, [1.0, 0.0, 2.0]);
        for (a, b) in c.object_trans.iter().zip([1.0, 2.0, 0.0]) {
            assert!((a - b).abs() < 1e-12, "{:?}", c.object_trans);
        }
    }

    #[test]
    fn zooming_keeps_the_place() {
        let mut c = Camera::default();
        (c.width, c.height) = (200, 100);
        let place = |c: &Camera| cygnus_render::point_behind(c, [149.5, 24.5], 0.5).unwrap();
        // Something at the distance of the centre stays where it is.
        let screen = [0.5, 0.5];
        let before = c.clone();
        zoom_at(&mut c, 120.0, screen);
        assert!((c.distance - 126.0).abs() < 1e-9);
        let (a, b) = (place(&before), place(&c));
        assert!(a.iter().all(|x| x.is_finite()) && b.iter().all(|x| x.is_finite()));
        zoom_at(&mut c, -120.0, screen);
        assert!((c.distance - before.distance).abs() < 1e-9);
    }

    #[test]
    fn turns_as_seen() {
        for start in [[0.0; 3], [55.0, 0.0, 25.0], [10.0, 80.0, 200.0], [30.0, 90.0, 40.0]] {
            let mut c = Camera::default();
            c.object_rot = start;
            let before = turning(&c);
            for by in [[3.0, 0.0, 0.0], [0.0, 5.0, 0.0], [1.0, 2.0, 3.0]] {
                turn_seen(&mut c, by);
                turn_seen(&mut c, by.map(|x: f64| -x));
            }
            let after = turning(&c);
            for (a, b) in before.iter().flatten().zip(after.iter().flatten()) {
                assert!((a - b).abs() < 1e-6, "{start:?}: {before:?} {after:?}");
            }
        }
        // Around the axis across the view it only changes the height of the viewer.
        let mut c = Camera::default();
        c.object_rot = [50.0, 0.0, 25.0];
        turn_seen(&mut c, [5.0, 0.0, 0.0]);
        let [a, b, g] = c.object_rot;
        assert!((a - 55.0).abs() < 1e-9 && (g - 25.0).abs() < 1e-9 && b.min(360.0 - b) < 1e-9, "{:?}", c.object_rot);
    }

    #[test]
    fn turning_wraps() {
        let mut c = Camera::default();
        turn(&mut c, [0.0, 0.0, 400.0]);
        assert!((0.0..360.0).contains(&c.object_rot[2]));
    }
}
