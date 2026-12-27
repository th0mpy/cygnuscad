//! Turns the object tree into geometry, and reads and writes mesh files.

pub mod clip;
pub mod csg;
pub mod evaluate;
pub mod export;
mod extrude;
pub mod import;
pub mod mesh;
pub mod polygon;
pub mod python;
mod repair;
mod roof;
mod shapes;
pub mod solid;
pub mod summary;
mod skeleton;
mod surface;
mod tessellate;
mod text;
pub mod vector;

use mesh::{Builder, Mesh};
use cygnus_core::color::Color;
use cygnus_core::diag::HardWarning;
use cygnus_core::math::Matrix4;
use polygon::Polygon;
use solid::Solid;
use std::rc::Rc;
use vector::{Bounds, V3};

/// Ends early only when a warning is fatal.
pub type Logged<T> = Result<T, HardWarning>;

#[derive(Clone, Debug)]
pub enum Geometry {
    Polygon(Rc<Polygon>),
    /// Faces as they were made or read, not necessarily closed.
    Mesh(Rc<Mesh>),
    /// The result of a boolean operation.
    Solid(Rc<Solid>),
    /// Top-level objects that were not joined.
    List(Rc<Vec<Geometry>>),
}

impl From<Polygon> for Geometry {
    fn from(p: Polygon) -> Self {
        Geometry::Polygon(Rc::new(p))
    }
}

impl From<Mesh> for Geometry {
    fn from(m: Mesh) -> Self {
        Geometry::Mesh(Rc::new(m))
    }
}

impl From<Solid> for Geometry {
    fn from(s: Solid) -> Self {
        Geometry::Solid(Rc::new(s))
    }
}

impl Geometry {
    pub fn dimension(&self) -> u32 {
        match self {
            Geometry::Polygon(_) => 2,
            Geometry::Mesh(_) | Geometry::Solid(_) => 3,
            Geometry::List(l) => l.first().map_or(0, Geometry::dimension),
        }
    }

    pub fn is_empty(&self) -> bool {
        match self {
            Geometry::Polygon(p) => p.outlines.is_empty(),
            Geometry::Mesh(m) => m.faces.is_empty(),
            Geometry::Solid(s) => s.is_empty(),
            Geometry::List(l) => l.iter().all(Geometry::is_empty),
        }
    }

    pub fn bounds(&self) -> Bounds {
        match self {
            Geometry::Polygon(p) => p.bounds(),
            Geometry::Mesh(m) => m.bounds(),
            Geometry::Solid(s) => s.bounds(),
            Geometry::List(l) => {
                let mut b = Bounds::default();
                l.iter().for_each(|g| b.join(&g.bounds()));
                b
            }
        }
    }

    pub fn set_color(&mut self, c: Color) {
        match self {
            Geometry::Polygon(_) | Geometry::List(_) => {}
            Geometry::Mesh(m) => Rc::make_mut(m).set_color(c),
            Geometry::Solid(s) => Rc::make_mut(s).set_color(c),
        }
    }

    pub fn set_convexity(&mut self, convexity: i32) {
        match self {
            Geometry::Polygon(p) => Rc::make_mut(p).convexity = convexity,
            Geometry::Mesh(m) => Rc::make_mut(m).convexity = convexity,
            Geometry::Solid(s) => Rc::make_mut(s).convexity = convexity,
            Geometry::List(_) => {}
        }
    }

    /// Only for three dimensions.
    fn transform(&mut self, m: &Matrix4) {
        match self {
            Geometry::Mesh(mesh) => Rc::make_mut(mesh).transform(m),
            Geometry::Solid(s) => Rc::make_mut(s).transform(m),
            Geometry::Polygon(_) | Geometry::List(_) => {}
        }
    }

    fn resize(&mut self, size: V3, auto: [bool; 3]) -> Logged<()> {
        if let Geometry::Polygon(p) = self {
            return Rc::make_mut(p).resize([size[0], size[1]], [auto[0], auto[1]]);
        }
        let m = vector::resizing(&self.bounds(), size, auto)?;
        self.transform(&m);
        Ok(())
    }

    /// Everything three-dimensional in it as one mesh.
    pub fn to_mesh(&self) -> Rc<Mesh> {
        match self {
            Geometry::Mesh(m) => m.clone(),
            Geometry::Solid(s) => Rc::new(s.to_mesh()),
            Geometry::Polygon(_) => Rc::default(),
            Geometry::List(l) => {
                let mut b = Builder::default();
                l.iter().for_each(|g| b.add_mesh(&g.to_mesh()));
                Rc::new(b.build())
            }
        }
    }
}
