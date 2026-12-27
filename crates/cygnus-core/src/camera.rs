//! The viewer's position, as set by `--camera` and the `$vp` variables.

use crate::context::{CtxRef, Stop};
use crate::diag::{self, Group};
use crate::{cat, math};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Projection {
    Perspective,
    Orthogonal,
}

#[derive(Clone, Debug)]
pub struct Camera {
    /// Negated position of the point looked at.
    pub object_trans: [f64; 3],
    pub object_rot: [f64; 3],
    pub distance: f64,
    pub fov: f64,
    pub projection: Projection,
    /// Fit the object into the view.
    pub view_all: bool,
    pub auto_center: bool,
    /// Set on the command line, so `$vp` variables do not apply.
    pub locked: bool,
    pub width: u32,
    pub height: u32,
}

/// What the builtin `$` variables report about the current run.
pub struct RenderVariables {
    pub preview: bool,
    pub time: f64,
    pub camera: Camera,
}

fn wrap(angle: f64) -> f64 {
    (360.0 + angle) % 360.0
}

impl Default for Camera {
    fn default() -> Self {
        let mut c = Camera {
            object_trans: [0.0; 3],
            object_rot: [0.0; 3],
            distance: 140.0,
            fov: 22.5,
            projection: Projection::Perspective,
            view_all: false,
            auto_center: false,
            locked: false,
            width: 512,
            height: 512,
        };
        c.set_translation([0.0; 3]);
        c.set_rotation([55.0, 0.0, 25.0]);
        c
    }
}

impl Camera {
    /// `$vpt`
    pub fn translation(&self) -> [f64; 3] {
        self.object_trans.map(|v| -v)
    }

    pub fn set_translation(&mut self, v: [f64; 3]) {
        self.object_trans = v.map(|v| -v);
    }

    /// `$vpr`
    pub fn rotation(&self) -> [f64; 3] {
        let [x, y, z] = self.object_rot;
        [wrap(90.0 - x), wrap(-y), wrap(-z)]
    }

    pub fn set_rotation(&mut self, [x, y, z]: [f64; 3]) {
        self.object_rot = [wrap(90.0 - x), wrap(-y), wrap(-z)];
    }

    /// Translation, rotation and distance.
    pub fn set_gimbal(&mut self, p: [f64; 7]) {
        self.set_translation([p[0], p[1], p[2]]);
        self.set_rotation([p[3], p[4], p[5]]);
        self.distance = p[6];
        self.locked = true;
    }

    /// Position of the eye and the point it looks at.
    pub fn set_vector(&mut self, p: [f64; 6]) {
        let dir = [p[3] - p[0], p[4] - p[1], p[5] - p[2]];
        self.set_translation([p[3], p[4], p[5]]);
        self.distance = dir.iter().map(|d| d * d).sum::<f64>().sqrt();
        let z = if dir[0] == 0.0 && dir[1] == 0.0 {
            if dir[2] < 0.0 { 0.0 } else { 180.0 }
        } else {
            90.0 - math::atan2(dir[1], dir[0])
        };
        let flat = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
        self.object_rot = [-math::atan2(dir[2], flat), 0.0, z];
        self.locked = true;
    }

    /// Moves back far enough to see everything between two corners, if there is anything.
    pub fn show(&mut self, corners: Option<[[f64; 3]; 2]>) {
        let Some([min, max]) = corners else {
            self.set_translation([0.0; 3]);
            self.distance = Camera::default().distance;
            return;
        };
        let length = |v: [f64; 3]| v.iter().map(|x| x * x).sum::<f64>().sqrt();
        let center = [0, 1, 2].map(|i| (min[i] + max[i]) / 2.0);
        if self.auto_center {
            self.set_translation(center);
        }
        let away = length([0, 1, 2].map(|i| center[i] + self.object_trans[i]));
        let radius = away + length([0, 1, 2].map(|i| max[i] - min[i])) / 2.0;
        self.distance = radius / math::sin(self.fov / 2.0);
    }

    /// Applies the `$vp` variables set at the top level of a design.
    pub fn update(&mut self, ctx: &CtxRef) -> Result<(), Stop> {
        if self.locked {
            return Ok(());
        }
        let mut changed = false;
        for name in ["$vpr", "$vpt", "$vpd", "$vpf"] {
            let Some(v) = ctx.local(name) else { continue };
            let vector = matches!(name, "$vpr" | "$vpt");
            match (v.vec3_or(0.0), v.number()) {
                (Some(p), _) if name == "$vpr" => self.set_rotation(p),
                (Some(p), _) if vector => self.set_translation(p),
                (_, Some(d)) if name == "$vpd" => self.distance = d,
                (_, Some(d)) if name == "$vpf" => self.fov = d,
                _ => {
                    let to = if vector { "a vec3 or vec2 of numbers" } else { "a number" };
                    diag::log_plain(Group::Warning, cat!("Unable to convert ", name, "=", v.shown(), " to ", to))?;
                    continue;
                }
            }
            changed = true;
        }
        if changed && (self.view_all || self.auto_center) {
            diag::log_plain(Group::UiWarning, cat!("Viewall and autocenter disabled in favor of $vp*"))?;
            self.view_all = false;
            self.auto_center = false;
        }
        Ok(())
    }
}
