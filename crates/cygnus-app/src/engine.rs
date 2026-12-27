//! Runs designs on a thread of its own, so that windows stay responsive.
//! Everything that crosses threads is plain data.

use crate::measure::Shape;
use cygnus_core::ast::SourceFile;
use cygnus_core::location::Location;
use cygnus_core::camera::{Camera, RenderVariables};
use cygnus_core::context::{parse_design, Session};
use cygnus_core::customizer::{self, Input, ParameterSet};
use cygnus_core::diag::{self, log_plain, Group, HardWarning, Message};
use cygnus_core::features;
use cygnus_core::format::Format;
use cygnus_core::node::{Kind, NodeRef};
use cygnus_core::numfmt::stream;
use cygnus_core::{cat, fileutils, progress, stack};
use cygnus_geometry::evaluate::Backend;
use cygnus_geometry::export::{self, Info};
use cygnus_geometry::vector::Bounds;
use cygnus_geometry::{csg, evaluate, python, solid, summary, Geometry};
use cygnus_render::scheme::Scheme;
use cygnus_render::{Content, Scene};
use std::collections::HashMap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// What to do after reading a design.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Preview,
    Render,
}

/// Ways to show a design. Previews and renderings are kept separately.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Preview,
    ThrownTogether,
    Rendered,
}

pub struct Job {
    pub action: Action,
    /// How to show a preview.
    pub mode: Mode,
    pub source: String,
    /// Empty for a new document.
    pub path: String,
    pub time: f64,
    pub camera: Camera,
    /// Values from the customizer. Without them the design's own ones count.
    pub values: Option<Vec<(String, String)>>,
    /// The virtual environment, or nothing, for a design in Python that is trusted.
    pub python: Option<String>,
    pub options: Options,
}

/// The preferences that matter here.
#[derive(Clone, Default)]
pub struct Options {
    pub hard_warnings: bool,
    pub trace_depth: i32,
    pub trace_parameters: bool,
    pub check_parameters: bool,
    pub check_ranges: bool,
    pub csg_limit: usize,
    /// In bytes.
    pub cache: usize,
    /// Treats results as the original does with the CGAL library.
    pub cgal: bool,
    pub features: Vec<String>,
    pub scheme: Scheme,
    /// `camera`, `area` and `bounding-box`
    pub summary: Vec<&'static str>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dump {
    Ast,
    Csg,
    Products,
}

pub enum Request {
    Run(Box<Job>),
    /// Prepares the last result again, for another mode or other colours.
    Show(Mode, Scheme),
    Export { format: Format, path: String, title: String, camera: Camera, settings: HashMap<String, String> },
    Dump(Dump),
    CheckValidity,
    /// Whether the last rendering encloses a volume.
    Inspect,
    FlushCaches,
}

/// A line for the console and the error log.
#[derive(Clone, Debug)]
pub struct Line {
    pub group: Group,
    /// As the console shows it.
    pub text: String,
    /// Without the place.
    pub message: String,
    /// Empty if it has no place, or the document has no file.
    pub file: String,
    /// From 1, or 0 for messages without a place.
    pub line: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    Check,
    Text { longest: Option<usize> },
    /// One or more numbers.
    Numbers { min: Option<f64>, max: Option<f64>, step: Option<f64>, vector: bool },
    /// Labels and values, and whether a value is text and not a number.
    Choice(Vec<(String, String, bool)>),
}

/// A parameter for the customizer. Values are as in files of parameter sets.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub description: String,
    pub group: String,
    pub control: Control,
    pub default: String,
}

/// A part of a file, counting from 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub file: String,
    pub first: [usize; 2],
    pub last: [usize; 2],
}

/// How an object came to be, innermost first.
#[derive(Clone, Debug)]
pub struct Step {
    pub name: String,
    pub place: Option<Place>,
    /// With everything inside.
    pub whole: Option<Place>,
}

/// A file name in the text that can be opened.
#[derive(Clone, Debug)]
pub struct Link {
    pub line: usize,
    pub columns: [usize; 2],
    pub path: String,
}

pub struct Parsed {
    /// The byte where reading failed.
    pub error: Option<usize>,
    pub fields: Vec<Field>,
    pub links: Vec<Link>,
    /// Variables, modules and functions.
    pub names: [Vec<String>; 3],
}

/// How large what is shown is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Extent {
    pub size: [f64; 3],
    /// Two-dimensional
    pub flat: bool,
    /// Otherwise the design may be smaller.
    pub exact: bool,
}

fn extent(bounds: Bounds, flat: bool, exact: bool) -> Option<Extent> {
    (!bounds.is_empty()).then(|| Extent { size: [0, 1, 2].map(|i| bounds.max[i] - bounds.min[i]), flat, exact })
}

fn preview_extent(p: &csg::Preview) -> Option<Extent> {
    let mut all = Bounds::default();
    p.products.iter().for_each(|p| all.join(&p.bounds(false)));
    let whole = |p: &csg::Product| p.intersections.len() == 1 && p.subtractions.is_empty();
    let flat = p.products.iter().flat_map(|p| &p.intersections).all(|o| o.leaf.flat);
    extent(all, flat, p.products.iter().all(whole))
}

pub struct View {
    /// Made by running the design, not by showing the last result another way.
    pub fresh: bool,
    pub extent: Option<Extent>,
    pub mode: Mode,
    pub scene: Scene,
    pub traces: Vec<Vec<Step>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Result3d {
    pub dimension: u32,
    pub empty: bool,
}

pub enum Reply {
    /// Lines wait in the engine.
    Lines,
    Progress(f64),
    Parsed(Parsed),
    /// Set by the design's `$vp` variables.
    Camera(Camera),
    View(View),
    Rendered(Option<(Result3d, Shape)>),
    Text(String, String),
    Inspected(bool),
    /// Whether the file could be written.
    Exported(Format, String, bool),
    /// Ends every request.
    Done { action: Option<Action>, files: Vec<String>, time: Duration },
}

pub struct Engine {
    requests: Sender<Request>,
    cancel: Arc<AtomicBool>,
    lines: Arc<Mutex<Vec<Line>>>,
}

type Replies = Arc<dyn Fn(Reply) + Send + Sync>;

impl Engine {
    /// `reply` is called on the engine's thread.
    pub fn new(resources: Option<String>, reply: impl Fn(Reply) + Send + Sync + 'static) -> Engine {
        let (requests, todo) = channel::<Request>();
        let cancel = Arc::new(AtomicBool::new(false));
        let lines = Arc::new(Mutex::new(Vec::new()));
        let reply: Replies = Arc::new(reply);
        let (stop, log) = (cancel.clone(), lines.clone());
        std::thread::spawn(move || {
            let ended = stack::with_large_stack(move || {
                prepare(resources.as_deref(), &reply, log, &stop);
                let mut w = Worker { reply, stop, file: None, root: None, dir: String::new(), limit: csg::LIMIT, preview: None, geometry: None };
                while let Ok(request) = todo.recv() {
                    w.stop.store(false, Ordering::Relaxed);
                    let started = Instant::now();
                    let action = if let Request::Run(j) = &request { Some(j.action) } else { None };
                    let files = catch_unwind(AssertUnwindSafe(|| w.handle(request, started)));
                    if files.is_err() {
                        // As good as any error of the design itself.
                        let _ = log_plain(Group::Error, cat!("Internal error, please report this design"));
                    }
                    (w.reply)(Reply::Done { action, files: files.unwrap_or_default(), time: started.elapsed() });
                }
            });
            // Panics are caught for each request already.
            drop(ended);
        });
        Engine { requests, cancel, lines }
    }

    pub fn send(&self, request: Request) {
        // The thread ends only together with this.
        let _ = self.requests.send(request);
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    pub fn take_lines(&self) -> Vec<Line> {
        std::mem::take(&mut self.lines.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

fn line_of(m: &Message) -> Line {
    let place = !m.loc.is_none();
    Line {
        group: m.group,
        text: text(&m.text()),
        message: text(&m.msg),
        file: m.loc.path.to_string(),
        line: if place { m.loc.first_line.max(1) as usize } else { 0 },
    }
}

fn prepare(resources: Option<&str>, reply: &Replies, log: Arc<Mutex<Vec<Line>>>, stop: &Arc<AtomicBool>) {
    fileutils::set_library_path(fileutils::default_library_path(resources));
    if let Some(r) = resources {
        cygnus_fonts::set_bundled(&Path::new(r).join("fonts"));
    }
    let send = reply.clone();
    diag::set_sink(Some(Box::new(move |m| {
        let mut lines = log.lock().unwrap_or_else(|e| e.into_inner());
        lines.push(line_of(m));
        // Later ones are taken together with the first.
        if lines.len() == 1 {
            drop(lines);
            send(Reply::Lines);
        }
    })));
    let (send, stop) = (reply.clone(), stop.clone());
    let mut last = Instant::now();
    progress::set_hook(Some(Box::new(move |done, total| {
        if last.elapsed() > Duration::from_millis(100) {
            last = Instant::now();
            send(Reply::Progress(done as f64 / total.max(1) as f64));
        }
        !stop.load(Ordering::Relaxed)
    })));
}

fn configure(o: &Options) {
    diag::with_settings(|s| {
        s.hard_warnings = o.hard_warnings;
        s.trace_depth = o.trace_depth;
        s.trace_usermodule_parameters = o.trace_parameters;
        s.parameter_check = o.check_parameters;
        s.range_check = o.check_ranges;
    });
    let mut changed = false;
    for (feature, name) in features::ALL {
        let on = o.features.iter().any(|f| f == name);
        changed |= feature.enabled() != on;
        feature.enable(on);
    }
    if changed {
        evaluate::forget_results();
    }
    evaluate::set_backend(if o.cgal { Backend::Cgal } else { Backend::Manifold });
    // Shapes and results of operations are counted separately.
    evaluate::keep_results(o.cache / 2);
    solid::set_default_colors([o.scheme.face, o.scheme.cutout]);
}

fn value_text(input: &Input, default: bool) -> String {
    let pick = |v: &customizer::Item| match v {
        customizer::Item::Number(n) => stream(*n),
        customizer::Item::Text(t) => text(t),
    };
    match input {
        Input::Bool { value, default: d } => (if default { d } else { value }).to_string(),
        Input::Text { value, default: d, .. } => text(if default { d } else { value }),
        Input::Number { value, default: d, .. } => stream(if default { *d } else { *value }),
        Input::Vector { value, default: d, .. } => {
            let v = if default { d } else { value };
            format!("[{}]", v.iter().map(|n| stream(*n)).collect::<Vec<_>>().join(", "))
        }
        Input::Choice { value, default: d, items } => pick(&items[if default { *d } else { *value }].1),
    }
}

fn field(p: &customizer::Parameter) -> Field {
    let numbers = |l: &customizer::Limits, vector| Control::Numbers { min: l.min, max: l.max, step: l.step, vector };
    let control = match &p.input {
        Input::Bool { .. } => Control::Check,
        Input::Text { max_length, .. } => Control::Text { longest: *max_length },
        Input::Number { limits, .. } => numbers(limits, false),
        Input::Vector { limits, .. } => numbers(limits, true),
        Input::Choice { items, .. } => Control::Choice(
            items
                .iter()
                .map(|(label, v)| {
                    match v {
                        customizer::Item::Number(n) => (text(label), stream(*n), false),
                        customizer::Item::Text(t) => (text(label), text(t), true),
                    }
                })
                .collect(),
        ),
    };
    Field {
        name: p.name.to_string(),
        description: text(&p.description),
        group: text(&p.group),
        control,
        default: value_text(&p.input, true),
    }
}

fn place(l: &Location) -> Option<Place> {
    let n = |x: i32| x.max(1) as usize;
    (!l.is_none()).then(|| Place {
        file: l.path.to_string(),
        first: [n(l.first_line), n(l.first_col)],
        last: [n(l.last_line), n(l.last_col)],
    })
}

/// The place of a node and of everything in it, except inside of modules it calls.
fn whole(node: &NodeRef) -> Option<Place> {
    fn add(node: &NodeRef, depth: usize, out: &mut Option<Place>) {
        if let Some(p) = node.inst.as_ref().and_then(|i| place(&i.loc)).filter(|_| depth == 0) {
            match out {
                None => *out = Some(p),
                Some(o) if o.file == p.file => {
                    o.first = o.first.min(p.first);
                    o.last = o.last.max(p.last);
                }
                _ => {}
            }
        }
        let depth = depth + node.module.is_some() as usize;
        node.children.iter().for_each(|c| add(c, depth, out));
    }
    let mut out = None;
    add(node, 0, &mut out);
    out
}

fn steps(root: &NodeRef, wanted: &NodeRef) -> Vec<Step> {
    fn find(node: &NodeRef, wanted: &NodeRef, out: &mut Vec<Step>) -> bool {
        if !Rc::ptr_eq(node, wanted) && !node.children.iter().any(|c| find(c, wanted, out)) {
            return false;
        }
        if !matches!(node.kind, Kind::Root) {
            let name = node.module.as_ref().or(node.inst.as_ref().map(|i| &i.name));
            out.push(Step {
                name: name.map_or("?".into(), |n| n.to_string()),
                place: node.inst.as_ref().and_then(|i| place(&i.loc)),
                whole: whole(node),
            });
        }
        true
    }
    let mut out = Vec::new();
    find(root, wanted, &mut out);
    out
}

struct Worker {
    reply: Replies,
    stop: Arc<AtomicBool>,
    file: Option<Rc<SourceFile>>,
    /// The part of the tree that is shown.
    root: Option<NodeRef>,
    dir: String,
    limit: usize,
    preview: Option<csg::Preview>,
    geometry: Option<Geometry>,
}

/// Messages end only what they are about, so a failure here has been reported.
fn say(m: Vec<u8>) {
    let _ = log_plain(Group::None, m);
}

impl Worker {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Returns the files the design depends on.
    fn handle(&mut self, request: Request, started: Instant) -> Vec<String> {
        match request {
            Request::Run(job) => {
                configure(&job.options);
                self.limit = job.options.csg_limit;
                let mut files = Vec::new();
                match self.run(&job, started, &mut files) {
                    Err(HardWarning) if self.stopped() => say(match job.action {
                        Action::Preview => cat!("CSG generation cancelled."),
                        Action::Render => cat!("Rendering cancelled."),
                    }),
                    Err(HardWarning) => say(cat!("Execution aborted")),
                    Ok(()) => {}
                }
                return files;
            }
            Request::Show(mode, scheme) => {
                solid::set_default_colors([scheme.face, scheme.cutout]);
                // Nothing is evaluated, so there are no messages.
                let _ = self.show(mode, &scheme, false);
            }
            Request::Export { format, path, title, camera, settings } => {
                let name = fileutils::file_name(&title);
                let info = Info { title: &name, path: &title, camera: &camera, settings: &settings };
                let done = self.export(format, &path, &info);
                (self.reply)(Reply::Exported(format, path, done));
            }
            Request::Dump(d) => self.dump(d),
            Request::CheckValidity => match &self.geometry {
                None => say(cat!("Nothing to validate! Try building first (press F6).")),
                Some(g) if g.dimension() != 3 => say(cat!("Current top level object is not a 3D object.")),
                Some(g) => {
                    let valid = evaluate::to_solid(g).is_ok_and(|s| !s.is_empty());
                    say(cat!("Valid:      ", if valid { "   yes" } else { "    no" }));
                }
            },
            Request::Inspect => {
                let solid = self.geometry.as_ref().filter(|g| g.dimension() == 3);
                let closed = solid.is_some_and(|g| evaluate::to_solid(g).is_ok_and(|s| !s.is_empty()));
                (self.reply)(Reply::Inspected(closed));
            }
            Request::FlushCaches => {
                evaluate::forget_results();
                say(cat!("Caches Flushed"));
            }
        }
        Vec::new()
    }

    /// Runs a design in Python. What it shows is a design again.
    fn python(&self, job: &Job) -> Result<String, HardWarning> {
        let Some(environment) = &job.python else {
            log_plain(Group::Warning, cat!("Python is not enabled"))?;
            return Ok(String::new());
        };
        let folder = fileutils::parent(&job.path);
        let done = python::find(environment).and_then(|program| {
            let inside = !environment.is_empty() && program.starts_with(environment);
            let work = python::Job { source: &job.source, path: &job.path, time: job.time, python: &program, folder: Some(&folder) };
            python::run(&work, &|| self.stopped()).map(|r| (r, inside))
        });
        match done {
            Ok((r, inside)) => {
                if inside {
                    log_plain(Group::None, cat!("Running ", r.version, " in venv '", environment, "'."))?;
                } else {
                    if !environment.is_empty() {
                        log_plain(Group::Warning, cat!("There is no Python in the virtual environment '", environment, "'."))?;
                    }
                    log_plain(Group::None, cat!("Running ", r.version, " without venv."))?;
                }
                r.report(&job.path)?;
                Ok(r.design)
            }
            Err(_) if self.stopped() => Err(HardWarning),
            Err(e) => {
                log_plain(Group::Error, e.into_bytes())?;
                Ok(String::new())
            }
        }
    }

    fn run(&mut self, job: &Job, started: Instant, files: &mut Vec<String>) -> Result<(), HardWarning> {
        let before = (self.file.take(), self.root.take()).0;
        diag::reset_suppressed();
        log_plain(Group::None, cat!("Parsing design (AST generation)..."))?;
        files.push(job.path.clone());
        let made = if python::is_python(&job.path) { Some(self.python(job)?) } else { None };
        let mut file = match parse_design(made.as_ref().unwrap_or(&job.source).as_bytes(), b"", &job.path) {
            Ok(f) => f,
            Err(e) => {
                // A change to one of these may repair the design.
                let same = before.filter(|f| f.full_path() == job.path);
                files.extend(same.iter().flat_map(|f| f.dependencies.iter().cloned()));
                (self.reply)(Reply::Parsed(Parsed {
                    error: Some(e.position),
                    fields: Vec::new(),
                    links: Vec::new(),
                    names: Default::default(),
                }));
                log_plain(Group::Error, cat!("Compilation failed!"))?;
                return Ok(());
            }
        };
        let mut parameters = customizer::parameters(&file)?;
        let names = |v: Vec<&cygnus_core::Name>| v.into_iter().map(|n| n.to_string()).collect();
        let links = file.indicators.iter().map(|i| Link {
            line: i.loc.first_line.max(1) as usize,
            columns: [i.loc.first_col.max(1) as usize, i.loc.last_col.max(1) as usize],
            path: i.path.clone(),
        });
        (self.reply)(Reply::Parsed(Parsed {
            error: None,
            fields: parameters.iter().map(field).collect(),
            links: links.collect(),
            names: [
                names(file.scope.assignments.iter().map(|a| &a.name).collect()),
                names(file.scope.modules.iter().map(|m| &m.name).collect()),
                names(file.scope.functions.iter().map(|f| &f.name).collect()),
            ],
        }));
        if let Some(values) = &job.values {
            let values = values.iter().map(|(n, v)| (Rc::from(n.as_str()), v.as_bytes().into())).collect();
            customizer::import(&mut parameters, &ParameterSet { name: Rc::from(&b""[..]), values });
            customizer::apply(&parameters, &mut file);
        }
        let file = Rc::new(file);
        self.file = Some(file.clone());
        files.extend(file.dependencies.iter().cloned());
        self.dir = fileutils::parent(&job.path);

        let session = Session::new(self.dir.clone(), job.path.clone(), Vec::new());
        let result = self.instantiate(job, &session, &file);
        files.extend(session.dependencies.borrow().iter().cloned());
        result?;
        let Some(root) = self.root.clone() else { return Ok(()) };
        match job.action {
            Action::Preview => {
                log_plain(Group::None, cat!("Compiling design (CSG Products generation)..."))?;
                self.preview = None;
                self.preview = Some(csg::compile(&root, &self.dir, self.limit)?);
                self.show(job.mode, &job.options.scheme, true)?;
                log_plain(Group::None, cat!("Compile and preview finished."))?;
                summary::messages(|_| false, None, &job.camera, started.elapsed())?;
            }
            Action::Render => {
                let name = if job.options.cgal { "CGAL" } else { "Manifold" };
                log_plain(Group::None, cat!("Rendering Polygon Mesh using ", name, "..."))?;
                self.geometry = None;
                self.geometry = evaluate::evaluate(&root, &self.dir)?;
                if self.geometry.is_none() {
                    (self.reply)(Reply::Rendered(None));
                    if job.source.trim().is_empty() {
                        return Ok(());
                    }
                    return log_plain(Group::UiWarning, cat!("No top level geometry to render"));
                }
                self.show(Mode::Rendered, &job.options.scheme, true)?;
                if let Some(g) = &self.geometry {
                    let info = Result3d { dimension: g.dimension(), empty: g.is_empty() };
                    (self.reply)(Reply::Rendered(Some((info, Shape::of(g)))));
                    let wanted = |name: &str| job.options.summary.contains(&name);
                    summary::messages(wanted, Some(g), &job.camera, started.elapsed())?;
                }
                log_plain(Group::None, cat!("Rendering finished."))?;
            }
        }
        Ok(())
    }

    fn instantiate(&mut self, job: &Job, session: &Session, file: &Rc<SourceFile>) -> Result<(), HardWarning> {
        session.load_libraries(file)?;
        log_plain(Group::None, cat!("Compiling design (CSG Tree generation)..."))?;
        let variables = RenderVariables {
            preview: job.action == Action::Preview,
            time: job.time,
            camera: job.camera.clone(),
        };
        let builtins = session.builtin_context(&variables);
        let Ok((root, ctx)) = session.run(file, &builtins.ctx) else { return Err(HardWarning) };
        if let Some(ctx) = &ctx {
            let mut camera = job.camera.clone();
            if ["$vpr", "$vpt", "$vpd", "$vpf"].iter().any(|v| ctx.has_local(v)) && camera.update(ctx).is_ok() {
                (self.reply)(Reply::Camera(camera));
            }
        }
        let (tag, another) = root.find_root_tag();
        if let Some(loc) = another {
            session.log(Group::None, &loc, cat!("More than one Root Modifier (!)"))?;
        }
        let root = tag.unwrap_or(root);
        // Whoever has not written anything yet need not be told.
        if root.children.is_empty() && matches!(root.kind, Kind::Root) && !job.source.trim().is_empty() {
            log_plain(Group::UiWarning, cat!("No top level objects"))?;
        }
        self.root = Some(root);
        Ok(())
    }

    fn show(&self, mode: Mode, scheme: &Scheme, fresh: bool) -> Result<(), HardWarning> {
        let content = match (mode, &self.preview, &self.geometry) {
            (Mode::Preview, Some(p), _) => Content::Preview(p),
            (Mode::ThrownTogether, Some(p), _) => Content::ThrownTogether(p),
            (Mode::Rendered, _, Some(g)) => Content::Rendered(g),
            _ => return Ok(()),
        };
        let scene = Scene::new(&content, scheme)?;
        let traces = match (&content, &self.root) {
            (Content::Preview(p) | Content::ThrownTogether(p), Some(root)) => {
                Scene::nodes(p).iter().map(|n| steps(root, n)).collect()
            }
            _ => Vec::new(),
        };
        let extent = match &content {
            Content::Preview(p) | Content::ThrownTogether(p) => preview_extent(p),
            Content::Rendered(g) => extent(g.bounds(), g.dimension() == 2, true),
        };
        (self.reply)(Reply::View(View { fresh, extent, mode, scene, traces }));
        Ok(())
    }

    fn export(&self, format: Format, path: &str, info: &Info) -> bool {
        let data = if format == Format::Csg {
            let Some(root) = &self.root else { return false };
            Some([root.to_csg(), b"\n".to_vec()].concat())
        } else {
            let Some(g) = &self.geometry else { return false };
            export::export(g, format, info).ok().flatten()
        };
        let Some(data) = data else { return false };
        if let Err(e) = std::fs::write(path, data) {
            let m = cat!("Can't open file \"", path, "\" for export: ", e.to_string());
            let _ = log_plain(Group::ExportError, m);
            return false;
        }
        true
    }

    fn dump(&self, dump: Dump) {
        let (title, content) = match dump {
            Dump::Ast => ("AST", self.file.as_ref().map(|f| f.to_ast())),
            Dump::Csg => ("CSG", self.root.as_ref().map(|r| r.to_csg())),
            Dump::Products => {
                let old = diag::set_sink(Some(Box::new(|_| {})));
                let parts = self.root.as_ref().and_then(|r| csg::describe(r, &self.dir, self.limit).ok());
                diag::set_sink(old);
                ("CSG Products Dump", parts.map(String::into_bytes))
            }
        };
        let content = content.map(|c| text(&c)).filter(|c| !c.is_empty());
        let content = content.unwrap_or_else(|| format!("No {title} to dump. Please try compiling first..."));
        (self.reply)(Reply::Text(title.into(), content));
    }
}
