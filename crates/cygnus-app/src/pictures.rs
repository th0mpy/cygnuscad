//! Small pictures of designs, kept in the folder for caches.

use crate::engine::{Action, Engine, Job, Mode, Options, Reply, Request};
use crate::{resources, ui};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_app_kit::NSImage;
use objc2_foundation::NSBundle;
use cygnus_core::camera::Camera;
use cygnus_render::scheme::Scheme;
use cygnus_render::{Extras, Image, Renderer, Scene};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::time::Duration;

/// In pixels, twice as many as points.
pub const SIZE: [u32; 2] = [336, 210];

/// Where the picture of a design is, whether it exists or not.
fn place(design: &str, dark: bool) -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let name = NSBundle::mainBundle().bundleIdentifier().map_or("app.cygnuscad.CygnusCAD".into(), |i| i.to_string());
    let mut h = DefaultHasher::new();
    design.hash(&mut h);
    format!("{home}/Library/Caches/{name}/pictures/{:016x}-{}.png", h.finish(), if dark { "dark" } else { "light" })
}

/// Written at once or not at all, as another window may be reading it.
fn write(path: &str, image: &Image) {
    let Ok(data) = image.to_png() else { return };
    let part = format!("{path}.part");
    let written = Path::new(path).parent().is_some_and(|p| std::fs::create_dir_all(p).is_ok()) && std::fs::write(&part, data).is_ok();
    // Without one there is a symbol instead.
    let _ = written && std::fs::rename(&part, path).is_ok();
}

/// All of a design from where the camera looks, if there is anything.
pub fn draw(renderer: &mut Renderer, scene: &Scene, from: &Camera, scheme: &Scheme) -> Option<Image> {
    scene.corners()?;
    let mut camera = Camera { width: SIZE[0], height: SIZE[1], ..from.clone() };
    cygnus_render::fit(&mut camera, scene, None, 0.88);
    let extras = Extras { cube: true, ..Extras::default() };
    renderer.picture(scene, &camera, scheme, extras, &[], true).ok()
}

fn is_newer(picture: &str, design: &str) -> bool {
    let time = |p: &str| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    time(picture).is_some_and(|t| Some(t) >= time(design))
}

pub fn keep(design: &str, dark: bool, image: &Image) {
    write(&place(design, dark), image);
}

/// The last picture of a design, if possible in the same look.
pub fn of(design: &str, dark: bool) -> Option<Retained<NSImage>> {
    let path = [dark, !dark].map(|d| place(design, d)).into_iter().find(|p| Path::new(p).exists())?;
    NSImage::initWithContentsOfFile(NSImage::alloc(), &ui::ns(&path))
}

/// Makes those that are missing or too old, one after the other in the
/// background, until the answer is dropped. `done` hears of each one.
pub fn make(designs: Vec<String>, dark: bool, scheme: Scheme, done: impl Fn(String) + Send + Clone + 'static) -> Making {
    let stop = Making(Arc::new(AtomicBool::new(false)));
    let ended = stop.0.clone();
    let todo: Vec<(String, String)> = designs.into_iter().map(|d| (place(&d, dark), d)).filter(|(p, d)| !is_newer(p, d)).collect();
    if todo.is_empty() {
        return stop;
    }
    let folder = resources::folder();
    std::thread::spawn(move || {
        let (send, replies) = channel();
        let engine = Engine::new(folder, move |r| {
            // Nobody listens any more after the last one.
            let _ = send.send(r);
        });
        let Ok(mut renderer) = Renderer::new() else { return };
        for (picture, design) in todo {
            let Ok(source) = std::fs::read(&design) else { continue };
            let options = Options { csg_limit: 100_000, cache: 100 << 20, scheme: scheme.clone(), ..Options::default() };
            let camera = Camera::default();
            engine.send(Request::Run(Box::new(Job {
                action: Action::Preview,
                mode: Mode::Preview,
                source: String::from_utf8_lossy(&source).into_owned(),
                path: design.clone(),
                time: 0.0,
                camera: camera.clone(),
                values: None,
                python: None,
                options,
            })));
            loop {
                match replies.recv_timeout(Duration::from_millis(200)) {
                    Ok(Reply::View(v)) => {
                        if let Some(image) = draw(&mut renderer, &v.scene, &camera, &scheme) {
                            write(&picture, &image);
                            let (done, design) = (done.clone(), design.clone());
                            DispatchQueue::main().exec_async(move || done(design));
                        }
                    }
                    Ok(Reply::Lines) => drop(engine.take_lines()),
                    Ok(Reply::Done { .. }) => break,
                    Err(RecvTimeoutError::Disconnected) => return,
                    _ => {}
                }
                if ended.load(Ordering::Relaxed) {
                    return;
                }
            }
        }
    });
    stop
}

/// Goes on for as long as this is kept.
pub struct Making(Arc<AtomicBool>);

impl Drop for Making {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
