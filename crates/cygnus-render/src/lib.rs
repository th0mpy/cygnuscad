//! Draws a design into an image, as a preview or from its finished geometry.
//! Nothing here depends on a window or on the platform's user interface.

mod fit;
mod gpu;
mod hershey;
mod scene;
pub mod scheme;
mod stage;
mod view;

use cygnus_core::camera::Camera;
use cygnus_core::diag::HardWarning;
use cygnus_core::color::Color;
use cygnus_core::math::multiply;
pub use fit::{fit, seen};
use gpu::Output;
use scheme::Scheme;

pub use scene::{Content, Cut, Scene};
pub use stage::Stage;
pub use view::turning;

/// What is shown besides the design.
#[derive(Clone, Copy, Debug, Default)]
pub struct Extras {
    pub axes: bool,
    pub scales: bool,
    /// Marks in finer steps, which need no axes.
    pub close_scales: bool,
    pub edges: bool,
    pub crosshairs: bool,
    /// What the design stands on.
    pub stage: Option<Stage>,
    /// How much more there is in the layer than the camera has, in pixels: on the left, at the
    /// top, on the right and at the bottom.
    pub around: [u32; 4],
    /// The window shows the directions itself, so there is no compass.
    pub cube: bool,
    /// To look inside.
    pub cut: Option<Cut>,
    /// Drawn paler, as it is not what the design is now.
    pub pale: bool,
}

impl Extras {
    /// The size of all that is drawn.
    fn whole(&self, camera: &Camera) -> [u32; 2] {
        let [left, top, right, bottom] = self.around;
        [left + camera.width + right, top + camera.height + bottom]
    }
}

pub struct Image {
    pub width: u32,
    pub height: u32,
    /// Red, green, blue and alpha from the top left.
    pub pixels: Vec<[u8; 4]>,
}

impl Image {
    pub fn to_png(&self) -> Result<Vec<u8>, png::EncodingError> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(self.pixels.as_flattened())?;
        writer.finish()?;
        Ok(out)
    }
}

pub enum Error {
    /// A warning ended the run.
    Stopped(HardWarning),
    Failed(String),
}

impl From<HardWarning> for Error {
    fn from(w: HardWarning) -> Self {
        Error::Stopped(w)
    }
}

/// Keeps what is slow to set up, so use one for many images.
pub struct Renderer(gpu::Gpu);

impl Renderer {
    pub fn new() -> Result<Renderer, String> {
        // Without a layer nothing can go wrong.
        unsafe { gpu::Gpu::new(None) }.map(Renderer)
    }

    /// Can also show images in a layer.
    ///
    /// # Safety
    /// The layer must be a `CAMetalLayer` that lives at least as long as this.
    pub unsafe fn for_layer(layer: *mut std::ffi::c_void) -> Result<Renderer, String> {
        gpu::Gpu::new(Some(layer)).map(Renderer)
    }

    /// The graphics processor in use.
    pub fn name(&self) -> String {
        self.0.name()
    }

    /// Moves the camera first if it is to show everything.
    pub fn draw(&mut self, content: &Content, camera: &mut Camera, scheme: &Scheme, extras: Extras) -> Result<Image, Error> {
        let scene = Scene::new(content, scheme)?;
        if camera.view_all {
            camera.show(scene.corners());
        }
        self.image(&scene, camera, scheme, extras, &[]).map_err(Error::Failed)
    }

    pub fn image(
        &mut self, scene: &Scene, camera: &Camera, scheme: &Scheme, extras: Extras, marks: &[Mark],
    ) -> Result<Image, String> {
        self.picture(scene, camera, scheme, extras, marks, false)
    }

    /// With smooth edges if it is `fine`.
    pub fn picture(
        &mut self, scene: &Scene, camera: &Camera, scheme: &Scheme, extras: Extras, marks: &[Mark], fine: bool,
    ) -> Result<Image, String> {
        let extras = Extras { around: [0; 4], ..extras };
        let mut pixels = self.frame(scene, camera, scheme, extras, marks, 1.0, fine, Output::Image)?;
        pixels.iter_mut().for_each(|p| p[3] = 255);
        Ok(Image { width: camera.width, height: camera.height, pixels })
    }

    /// Shows a scene in the layer. `ratio` is how many pixels count as one. Smooth edges take
    /// longer to draw.
    pub fn show(
        &mut self, scene: &Scene, camera: &Camera, scheme: &Scheme, extras: Extras, marks: &[Mark], ratio: f64,
        fine: bool,
    ) -> Result<(), String> {
        self.frame(scene, camera, scheme, extras, marks, ratio, fine, Output::Screen).map(|_| ())
    }

    /// The point of the design that the last frame shows at a pixel. It had this much `around`.
    pub fn point_at(&self, camera: &Camera, around: [u32; 4], pixel: [u32; 2]) -> Result<Option<[f64; 3]>, String> {
        let wide = Extras { around, ..Extras::default() }.whole(camera)[0];
        let finer = self.0.drawn_width().map_or(1, |w| (w / wide.max(1)).max(1));
        let depth = self.0.depth([(pixel[0] + around[0]) * finer, (pixel[1] + around[1]) * finer])?;
        Ok(if depth < 1.0 { point_behind(camera, pixel.map(f64::from), depth as f64) } else { None })
    }

    #[allow(clippy::too_many_arguments)]
    fn frame(
        &mut self, scene: &Scene, camera: &Camera, scheme: &Scheme, extras: Extras, marks: &[Mark], ratio: f64,
        fine: bool, output: Output,
    ) -> Result<Vec<[u8; 4]>, String> {
        let size = extras.whole(camera);
        let fine = fine && self.0.can_be_fine(size);
        let wide = view::wider(camera, extras.around);
        let [turned, clip] = view::matrices(camera).map(|m| multiply(&wide, &m));
        let mut lines = view::Lines::new(size, ratio);
        if extras.crosshairs {
            view::crosshairs(&mut lines, camera, &turned, scheme.crosshair);
        }
        if extras.axes {
            view::axes(&mut lines, &clip, scheme.axes);
        }
        match (extras.scales, extras.close_scales) {
            (true, true) => view::close_scales(&mut lines, camera, &clip, scheme.axes, extras.axes),
            (true, false) if extras.axes => view::scales(&mut lines, camera, &clip, scheme.axes),
            _ => {}
        }
        let mut overlay = view::Lines::new(size, ratio);
        for line in &scene.outlines {
            overlay.add(&clip, line.map(|[x, y, z]| [x, y, z, 1.0]), scheme.edge_2d, 2.0, false);
        }
        if extras.pale {
            // The background once more, so that everything comes nearer to it.
            let veil = view::background(scheme).into_iter();
            overlay.corners.extend(veil.map(|c| view::Flat { color: [c.color[0], c.color[1], c.color[2], 0.55], ..c }));
        }
        for mark in marks {
            match mark.ends {
                [a, b] if a == b => overlay.dot(&clip, a, mark.color, 8.0),
                ends => overlay.add(&clip, ends.map(|[x, y, z]| [x, y, z, 1.0]), mark.color, 4.0, false),
            }
        }
        if (extras.axes || extras.stage.is_some()) && !extras.cube {
            view::compass(&mut overlay, camera, &wide, scheme.axes);
        }
        let mut background = view::Lines::new(size, ratio);
        background.corners = view::background(scheme);
        if let Some(stage) = extras.stage {
            stage.draw(&mut background, &clip, scheme);
        }
        let cut = extras.cut.map_or(Vec::new(), |c| scene.cut_box(&c));
        let cut_steps = (!cut.is_empty()).then(|| scene.cut_steps());
        self.0.draw(&gpu::Frame {
            size: size.map(|x| if fine { x * 2 } else { x }),
            studio: scheme.studio,
            fine,
            scene,
            steps: cut_steps.as_deref().unwrap_or(&scene.steps),
            cut: &cut,
            clip,
            normals: view::normals(camera),
            edges: extras.edges,
            background: &background.corners,
            lines: &lines.corners,
            overlay: &overlay.corners,
        }, output)
    }
}

/// A point or a line to point out in the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    /// The same twice for a point.
    pub ends: [[f64; 3]; 2],
    pub color: Color,
}

/// Where in the image a point is, from the top left. Nothing if it is behind the viewer.
pub fn place_of(camera: &Camera, p: [f64; 3]) -> Option<[f64; 2]> {
    let m = view::matrices(camera)[1];
    let at = |r: [f64; 4]| r[0] * p[0] + r[1] * p[1] + r[2] * p[2] + r[3];
    let w = at(m[3]);
    (w > 0.0).then(|| [(at(m[0]) / w + 1.0) / 2.0 * camera.width as f64, (1.0 - at(m[1]) / w) / 2.0 * camera.height as f64])
}

/// Where the viewer is.
pub fn viewer(camera: &Camera) -> [f64; 3] {
    let [x, y] = [camera.width as f64 / 2.0 - 0.5, camera.height as f64 / 2.0 - 0.5];
    let ends = [0.0, 1.0].map(|d| point_behind(camera, [x, y], d));
    let [Some(a), Some(b)] = ends else { return [0.0; 3] };
    let d = [0, 1, 2].map(|i| a[i] - b[i]);
    let n = d.iter().map(|x| x * x).sum::<f64>().sqrt();
    [0, 1, 2].map(|i| d[i] / n * camera.distance - camera.object_trans[i])
}

/// The point at a place in the image and a depth from 0, the nearest, to 1.
pub fn point_behind(camera: &Camera, [x, y]: [f64; 2], depth: f64) -> Option<[f64; 3]> {
    let place = [
        (x + 0.5) / camera.width as f64 * 2.0 - 1.0,
        1.0 - (y + 0.5) / camera.height as f64 * 2.0,
        depth,
    ];
    view::unproject(&view::matrices(camera)[1], place)
}
