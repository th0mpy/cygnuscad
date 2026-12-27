mod export_options;
mod mcp;
mod options;
mod summary;

use cygnus_core::ast::SourceFile;
use cygnus_core::camera::{Camera, Projection, RenderVariables};
use cygnus_core::context::{parse_design, Session, Stop};
use cygnus_core::diag::{self, Group, HardWarning, Message};
use cygnus_core::features::{self, Feature};
use cygnus_core::format::Format;
use cygnus_core::{cat, version, customizer, fileutils, stack};
use cygnus_core::node::NodeRef;
use cygnus_geometry::export::{self, Info};
use cygnus_geometry::evaluate::Backend;
use cygnus_geometry::{csg, evaluate, mesh::Mesh, python, solid, Geometry};
use cygnus_render::scheme::{self, Scheme};
use cygnus_render::{Content, Extras, Renderer};
use options::Options;
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::rc::Rc;
use std::time::Instant;

/// Ends the run with an exit status; the reason has been printed.
struct Exit(u8);

impl From<HardWarning> for Exit {
    fn from(_: HardWarning) -> Self {
        Exit(1)
    }
}

impl From<Stop> for Exit {
    fn from(_: Stop) -> Self {
        Exit(1)
    }
}

type Outcome<T> = Result<T, Exit>;

fn say(text: Vec<u8>) -> Outcome<()> {
    Ok(diag::log_plain(Group::None, text)?)
}

fn error<T>(text: Vec<u8>) -> Outcome<T> {
    diag::log_plain(Group::Error, text)?;
    Err(Exit(1))
}

fn usage(failure: bool) -> Exit {
    let program = std::env::args().next().map_or("cygnus".into(), |a| fileutils::file_name(&a));
    // Nothing can fail here, and the program ends anyway.
    let _ = say(cat!("Usage: ", program, " [options] file.scad\n", options::help()));
    Exit(failure as u8)
}

fn flag(name: &str, text: &str) -> Outcome<bool> {
    match text.to_ascii_lowercase().as_str() {
        "1" | "on" | "true" => Ok(true),
        "0" | "off" | "false" => Ok(false),
        _ => error(cat!("Could not parse '--", name, " ", text, "' as flag")),
    }
}

fn whole<T: std::str::FromStr>(o: &Options, name: &str) -> Outcome<Option<T>> {
    let Some(text) = o.get(name) else { return Ok(None) };
    match text.parse() {
        Ok(n) => Ok(Some(n)),
        Err(_) => error(cat!("the argument ('", text, "') for option '--", name, "' is invalid")),
    }
}

fn camera(o: &Options) -> Outcome<Camera> {
    let mut c = Camera::default();
    if let Some(text) = o.get("camera") {
        let parts: Vec<&str> = text.split(',').collect();
        if !matches!(parts.len(), 6 | 7) {
            return error(cat!("Camera setup requires either 7 numbers for Gimbal Camera or 6 numbers for Vector Camera"));
        }
        let numbers: Result<Vec<f64>, _> = parts.iter().map(|p| p.parse()).collect();
        match numbers.as_deref() {
            Ok(&[a, b, d, e, f, g]) => c.set_vector([a, b, d, e, f, g]),
            Ok(&[a, b, d, e, f, g, h]) => c.set_gimbal([a, b, d, e, f, g, h]),
            _ => return error(cat!("Camera setup requires numbers as parameters")),
        }
    }
    c.view_all = !o.has("camera") || o.has("viewall");
    c.auto_center = !o.has("camera") || o.has("autocenter");
    c.projection = match o.get("projection") {
        None | Some("p" | "perspective") => Projection::Perspective,
        Some("o" | "ortho" | "orthogonal") => Projection::Orthogonal,
        Some(_) => return error(cat!("projection needs to be 'o' or 'p' for ortho or perspective")),
    };
    if let Some(size) = o.get("imgsize") {
        let size = size.split_once(',').and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)));
        let Some((w, h)) = size else { return error(cat!("Need 2 numbers for imgsize")) };
        (c.width, c.height) = (w, h);
    }
    Ok(c)
}

/// Which image `-o` makes of a design.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Show {
    Preview,
    ThrownTogether,
    Rendered,
}

fn extras(o: &Options) -> Outcome<Extras> {
    let mut e = Extras::default();
    for name in o.get("view").into_iter().flat_map(|v| v.split(',')) {
        match name {
            "axes" => e.axes = true,
            "scales" => e.scales = true,
            "edges" => e.edges = true,
            "crosshairs" => e.crosshairs = true,
            _ => say(cat!("Unknown --view option '", name, "' ignored. Use -h to list available options."))?,
        }
    }
    Ok(e)
}

fn color_scheme(o: &Options, resources: Option<&str>) -> Outcome<Scheme> {
    let Some(name) = o.get("colorscheme").filter(|n| !n.is_empty()) else { return Ok(Scheme::default()) };
    let own = std::env::var("HOME").ok().map(|h| h + "/Library/Application Support/OpenSCAD");
    let schemes = scheme::all(resources.map(String::from).into_iter().chain(own))?;
    match schemes.iter().find(|s| s.name == name) {
        Some(s) => Ok(s.clone()),
        None => {
            let names: Vec<&str> = schemes.iter().map(|s| s.name.as_str()).collect();
            say(names.join("\n").into_bytes())?;
            Err(Exit(1))
        }
    }
}

struct Animation {
    frames: u32,
    shard: u32,
    shards: u32,
}

fn animation(o: &Options) -> Outcome<Animation> {
    let mut a = Animation { frames: whole(o, "animate")?.unwrap_or(0), shard: 1, shards: 1 };
    let mut text = o.get("animate-sharding");
    if text.is_none() && o.has("animate_sharding") {
        diag::log_plain(Group::Deprecated, cat!("--animate_sharding is deprecated, use --animate-sharding instead"))?;
        text = o.get("animate_sharding");
    }
    if let Some(text) = text {
        let Some((shard, shards)) = text.split_once('/').filter(|(_, s)| !s.contains('/')) else {
            return error(cat!("--animate-sharding requires <shard>/<num_shards>"));
        };
        let (Ok(shard), Ok(shards)) = (shard.parse(), shards.parse()) else {
            return error(cat!("--animate-sharding parameters need to be positive integers"));
        };
        (a.shard, a.shards) = (shard, shards);
        if a.shard > a.shards || a.shard == 0 {
            return error(cat!("--animate-sharding: shard needs to be in range <1..num_shards>"));
        }
    }
    Ok(a)
}

/// Everything that is the same for all output files.
struct Run {
    options: Options,
    /// For the exporters, such as `export-svg/fill`.
    settings: HashMap<String, String>,
    commands: Vec<u8>,
    camera: Camera,
    animation: Animation,
    show: Show,
    extras: Extras,
    scheme: Scheme,
    /// How large the tree of a preview may become.
    csg_limit: usize,
    /// Set up when the first image is drawn.
    renderer: OnceCell<RefCell<Renderer>>,
    start_dir: String,
    stdin: RefCell<Option<Vec<u8>>>,
    /// What a design in Python made.
    design: OnceCell<Vec<u8>>,
    dependencies: RefCell<Vec<String>>,
}

fn change_dir(path: &str) -> Outcome<()> {
    if let Err(e) = std::env::set_current_dir(path) {
        let m = cat!("Could not change the working directory to '", path, "': ", e.to_string());
        diag::log_plain(Group::Warning, m)?;
    }
    Ok(())
}

fn write_output(output: &str, data: &[u8]) -> Outcome<()> {
    let done = if output == "-" {
        std::io::stdout().write_all(data)
    } else {
        std::fs::write(output, data)
    };
    if done.is_err() {
        say(cat!("Can't open file \"", output, "\" for export"))?;
    }
    Ok(())
}

impl Run {
    fn output_format(&self, output: &str) -> Outcome<Format> {
        if let Some(name) = self.options.get("export-format") {
            return match Format::by_name(name) {
                Some(f) => Ok(f),
                None => error(cat!("Unknown --export-format option '", name, "'.  Use -h to list available options.")),
            };
        }
        let suffix = fileutils::extension(output).to_ascii_lowercase();
        match Format::by_name(&suffix) {
            Some(f) => Ok(f),
            None => {
                say(cat!(
                    "Invalid suffix ", suffix,
                    ". Either add a valid suffix or specify one using the --export-format option."
                ))?;
                Err(Exit(1))
            }
        }
    }

    fn export(&self, input: &str, output: &str) -> Outcome<()> {
        let format = self.output_format(output)?;
        let dir = match fileutils::parent(output) {
            d if d.is_empty() => self.start_dir.clone(),
            d => d,
        };
        if !std::path::Path::new(&dir).is_dir() {
            return error(cat!("'", dir, "' is not a directory for output file ", output, " - Skipping"));
        }
        if format != Format::Echo {
            return self.evaluate(input, output, format);
        }
        let out: Box<dyn Write> = if output == "-" {
            Box::new(std::io::stdout())
        } else {
            match std::fs::File::create(output) {
                Ok(f) => Box::new(std::io::BufWriter::new(f)),
                Err(_) => {
                    say(cat!("Can't open file \"", output, "\" for export"))?;
                    return Err(Exit(1));
                }
            }
        };
        let mut out = out;
        let sink = move |m: &Message| {
            if m.group != Group::HtmlLink {
                let mut text = m.text();
                text.push(b'\n');
                // As in the original, a full disk goes unnoticed.
                let _ = out.write_all(&text);
            }
        };
        diag::set_sink(Some(Box::new(sink)));
        let result = self.evaluate(input, output, format);
        diag::set_sink(None);
        result
    }

    fn source(&self, input: &str) -> Outcome<Vec<u8>> {
        if input == "-" {
            let mut stdin = self.stdin.borrow_mut();
            if stdin.is_none() {
                let mut text = Vec::new();
                if std::io::stdin().read_to_end(&mut text).is_err() {
                    return error(cat!("Can't open input file '<stdin>'!"));
                }
                *stdin = Some(text);
            }
            return Ok(stdin.clone().unwrap_or_default());
        }
        match std::fs::read(input) {
            Ok(t) if python::is_python(input) => self.python(&t, input),
            Ok(t) => Ok(t),
            Err(_) => error(cat!("Can't open input file '", input, "'!")),
        }
    }

    /// Runs a design in Python once, however many files are written.
    fn python(&self, source: &[u8], input: &str) -> Outcome<Vec<u8>> {
        if !self.options.has("trust-python") {
            return error(cat!("Python is not enabled"));
        }
        if let Some(d) = self.design.get() {
            return Ok(d.clone());
        }
        let found = python::find("").and_then(|program| {
            let source = String::from_utf8_lossy(source);
            let job = python::Job { source: &source, path: input, time: 0.0, python: &program, folder: None };
            python::run(&job, &|| false)
        });
        match found {
            Ok(r) => {
                r.report(&fileutils::absolute(input))?;
                Ok(self.design.get_or_init(|| r.design.into_bytes()).clone())
            }
            Err(e) => error(e.into_bytes()),
        }
    }

    fn evaluate(&self, input: &str, output: &str, format: Format) -> Outcome<()> {
        let source = self.source(input)?;
        let name = if input == "-" { "<stdin>" } else { input };
        let Ok(mut file) = parse_design(&source, &self.commands, name) else {
            return error(cat!("Can't parse file '", name, "'!"));
        };
        self.apply_parameter_set(&mut file)?;
        let file = Rc::new(file);
        self.dependencies.borrow_mut().push(name.to_string());
        self.dependencies.borrow_mut().extend(file.dependencies.iter().cloned());

        let preview = format.can_preview() && self.show != Show::Rendered;
        let mut view = RenderVariables { preview, time: 0.0, camera: self.camera.clone() };
        let a = &self.animation;
        if a.frames == 0 {
            return self.export_frame(&file, name, output, format, &view);
        }
        let limit = |shard: u32| (shard as u64 * a.frames as u64 / a.shards as u64) as u32;
        for frame in limit(a.shard - 1)..limit(a.shard) {
            view.time = frame as f64 * (1.0 / a.frames as f64);
            let ext = fileutils::extension(output);
            let stem = output.strip_suffix(&ext).and_then(|s| s.strip_suffix('.')).unwrap_or(output);
            let dot = if ext.is_empty() { "" } else { "." };
            say(cat!("Exporting ", name, "..."))?;
            self.export_frame(&file, name, &format!("{stem}{frame:05}{dot}{ext}"), format, &view)?;
        }
        Ok(())
    }

    fn apply_parameter_set(&self, file: &mut SourceFile) -> Outcome<()> {
        let (path, name) = (self.options.get("p").unwrap_or(""), self.options.get("P").unwrap_or(""));
        if path.is_empty() && name.is_empty() {
            return Ok(());
        }
        if path.is_empty() || name.is_empty() {
            let unused = if path.is_empty() { "-P" } else { "-p" };
            let m = cat!("Ignoring ", unused, ": a parameter set needs both -p <file> and -P <set name>");
            return Ok(diag::log_plain(Group::Warning, m)?);
        }
        let mut parameters = customizer::parameters(file)?;
        let sets = customizer::read_sets(path).ok_or(Exit(1))?;
        if let Some(set) = customizer::find_set(&sets, name) {
            customizer::import(&mut parameters, set);
            customizer::apply(&parameters, file);
        } else {
            let m = cat!("Parameter set '", name, "' not found in '", path, "', using the default values");
            diag::log_plain(Group::Warning, m)?;
        }
        Ok(())
    }

    fn export_frame(&self, file: &Rc<SourceFile>, name: &str, output: &str, format: Format, view: &RenderVariables) -> Outcome<()> {
        let path = fileutils::absolute(name);
        let dir = fileutils::parent(&path);
        let session = Session::new(dir.clone(), path.clone(), self.commands.clone());
        session.load_libraries(file)?;
        change_dir(&dir)?;
        let builtins = session.builtin_context(view);
        let (root, ctx) = session.run(file, &builtins.ctx)?;
        self.dependencies.borrow_mut().extend(session.dependencies.borrow().iter().cloned());
        let mut camera = view.camera.clone();
        if let Some(ctx) = &ctx {
            camera.update(ctx)?;
        }
        let (tag, another) = root.find_root_tag();
        if let Some(loc) = another {
            session.log(Group::Warning, &loc, cat!("More than one Root Modifier (!)"))?;
        }
        let node = tag.unwrap_or(root);
        // Paths in these are relative to the design.
        let data = match format {
            Format::Csg => {
                let mut text = node.to_csg();
                text.push(b'\n');
                Some(text)
            }
            Format::Ast => Some(file.to_ast()),
            Format::Param => Some(customizer::export(&customizer::parameters(file)?, &path)),
            // The original has no geometry at this point either.
            Format::Term => Some(b"No top-level CSG object\n".to_vec()),
            Format::Echo => None,
            _ => {
                change_dir(&self.start_dir)?;
                return self.export_geometry(&node, &dir, name, output, format, &camera);
            }
        };
        change_dir(&self.start_dir)?;
        data.map_or(Ok(()), |d| write_output(output, &d))
    }

    fn export_geometry(
        &self, node: &NodeRef, dir: &str, name: &str, output: &str, format: Format, camera: &Camera,
    ) -> Outcome<()> {
        let started = Instant::now();
        if format == Format::Png && self.show != Show::Rendered {
            let preview = csg::compile(node, dir, self.csg_limit)?;
            let content = match self.show {
                Show::ThrownTogether => Content::ThrownTogether(&preview),
                _ => Content::Preview(&preview),
            };
            let camera = self.write_image(&content, camera, output)?;
            return summary::print(&self.options, None, &camera, started.elapsed());
        }
        let mut geometry = evaluate::evaluate(node, dir)?.unwrap_or_else(|| Mesh::default().into());
        let forced = matches!(self.options.get("render"), Some("force" | "cgal"));
        if forced && self.show == Show::Rendered && geometry.dimension() == 3 {
            geometry = match &geometry {
                Geometry::List(l) => {
                    let solids = l.iter().map(evaluate::to_solid).collect::<Result<Vec<_>, _>>()?;
                    Geometry::List(Rc::new(solids.into_iter().map(Into::into).collect()))
                }
                g => evaluate::to_solid(g)?.into(),
            };
            say(cat!("Converted to backend-specific geometry"))?;
        }
        if format == Format::Png {
            let camera = self.write_image(&Content::Rendered(&geometry), camera, output)?;
            return summary::print(&self.options, Some(&geometry), &camera, started.elapsed());
        }
        let dimension = if export::is_3d(format) { 3 } else { 2 };
        if geometry.dimension() != dimension {
            return error(cat!("Current top level object is not a ", dimension, "D object."));
        }
        if geometry.is_empty() {
            return error(cat!("Current top level object is empty."));
        }
        let title = fileutils::file_name(name);
        let info = Info { title: &title, path: name, camera: &self.camera, settings: &self.settings };
        let Some(data) = export::export(&geometry, format, &info)? else {
            return error(cat!("The object cannot be written in this file format"));
        };
        write_output(output, &data)?;
        summary::print(&self.options, Some(&geometry), camera, started.elapsed())
    }

    /// Returns the camera as it was used.
    fn write_image(&self, content: &Content, camera: &Camera, output: &str) -> Outcome<Camera> {
        if self.renderer.get().is_none() {
            match Renderer::new() {
                Ok(r) => self.renderer.set(RefCell::new(r)).unwrap_or(()),
                Err(e) => return error(cat!("Can't draw images: ", e)),
            }
        }
        let Some(renderer) = self.renderer.get() else { return Err(Exit(1)) };
        let mut camera = camera.clone();
        let image = match renderer.borrow_mut().draw(content, &mut camera, &self.scheme, self.extras) {
            Ok(i) => i,
            Err(cygnus_render::Error::Stopped(w)) => return Err(w.into()),
            Err(cygnus_render::Error::Failed(e)) => return error(cat!("Can't draw the image: ", e)),
        };
        match image.to_png() {
            Ok(data) => write_output(output, &data)?,
            Err(e) => return error(cat!("Can't write the image: ", e.to_string())),
        }
        Ok(camera)
    }

    fn write_dependencies(&self, path: &str, outputs: &[String]) -> Outcome<()> {
        let mut text = outputs.join(" ") + ":";
        let mut seen = Vec::new();
        for d in self.dependencies.borrow().iter() {
            let d = fileutils::absolute(d).replace(' ', "\\ ");
            if !seen.contains(&d) {
                text += &format!(" \\\n\t{d}");
                seen.push(d);
            }
        }
        text.push('\n');
        if std::fs::write(path, text).is_err() {
            return error(cat!("Error writing deps"));
        }
        Ok(())
    }
}

fn configure(o: &Options) -> Outcome<()> {
    let depth: Option<u32> = whole(o, "trace-depth")?;
    diag::with_settings(|s| {
        s.quiet = o.has("quiet");
        s.hard_warnings = o.has("hardwarnings");
        s.trace_depth = depth.map_or(s.trace_depth, |d| d.min(i32::MAX as u32) as i32);
    });
    let switch = |name: &str| o.get(name).map(|t| flag(name, t)).transpose();
    let trace = switch("trace-usermodule-parameters")?;
    let check = switch("check-parameters")?;
    let ranges = switch("check-parameter-ranges")?;
    diag::with_settings(|s| {
        s.trace_usermodule_parameters = trace.unwrap_or(s.trace_usermodule_parameters);
        s.parameter_check = check.unwrap_or(s.parameter_check);
        s.range_check = ranges.unwrap_or(s.range_check);
    });
    for name in o.all("enable") {
        if name == "all" {
            features::ALL.iter().for_each(|f| f.0.enable(true));
        } else if let Some(f) = Feature::by_name(name) {
            f.enable(true);
        } else {
            diag::log_plain(Group::Warning, cat!("Ignoring request to enable unknown feature '", name, "'."))?;
        }
    }
    Ok(())
}

fn run() -> Outcome<()> {
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let options = match Options::parse(&args) {
        Ok(o) => o,
        Err(e) => {
            diag::log_plain(Group::Error, e.into_bytes())?;
            return Err(usage(true));
        }
    };
    configure(&options)?;
    if options.has("help") {
        return Err(usage(false));
    }
    if options.has("version") {
        return say(cat!("OpenSCAD version ", version()));
    }
    if options.has("help-export") {
        return export_options::help();
    }
    fileutils::set_make_command(options.get("m").map(String::from));
    if options.has("info") {
        println!("{}\n", cygnus_core::info::describe("", fileutils::resource_dir().as_deref()));
        return match cygnus_render::Renderer::new() {
            Ok(r) => {
                println!("Graphics: {}", r.name());
                Ok(())
            }
            Err(e) => error(cat!("Can't use the graphics hardware: ", e)),
        };
    }
    if let Some(module) = options.get("python-module") {
        let ended = python::find("").and_then(|p| python::run_module(&p, module, &options.inputs));
        return match ended {
            Ok(0) => Ok(()),
            Ok(code) => Err(Exit(code.clamp(1, 255) as u8)),
            Err(e) => error(e.into_bytes()),
        };
    }
    let mut outputs: Vec<String> = options.all("o").map(String::from).collect();
    let animation = animation(&options)?;
    if animation.frames > 0 {
        if outputs.iter().any(|o| o == "-") {
            return error(cat!("Option --animate is not supported when exporting to stdout."));
        }
        if outputs.is_empty() {
            outputs.push("frame.png".into());
        }
    }
    if outputs.is_empty() {
        return error(cat!("The user interface is not available yet in the Rust port. Use -o to export a file."));
    }
    let [input] = options.inputs.as_slice() else { return Err(usage(true)) };
    let input = input.clone();
    let Ok(start_dir) = std::env::current_dir() else {
        return error(cat!("Can't access the current directory"));
    };
    let resources = fileutils::resource_dir();
    fileutils::set_library_path(fileutils::default_library_path(resources.as_deref()));
    if let Some(r) = &resources {
        cygnus_fonts::set_bundled(&Path::new(r).join("fonts"));
    }

    let mut commands = Vec::new();
    options.all("D").for_each(|d| commands.extend(cat!(d, ";\n")));
    let camera = camera(&options)?;
    let settings = export_options::parse(options.all("O"))?;
    let show = match options.get("preview") {
        Some("throwntogether") => Show::ThrownTogether,
        None if options.has("render") => Show::Rendered,
        _ => Show::Preview,
    };
    if let Some(name) = options.get("backend") {
        evaluate::set_backend(match name.to_lowercase().as_str() {
            "cgal" => Backend::Cgal,
            "manifold" => Backend::Manifold,
            _ => return error(cat!("Unknown rendering backend '", name, "'.")),
        });
    }
    // As much as the original keeps for each kind.
    evaluate::keep_results(100 << 20);
    let extras = extras(&options)?;
    let scheme = color_scheme(&options, resources.as_deref())?;
    solid::set_default_colors([scheme.face, scheme.cutout]);
    let csg_limit = whole(&options, "csglimit")?.unwrap_or(csg::LIMIT);
    let start_dir = start_dir.to_string_lossy().into_owned();
    let dependencies = RefCell::default();
    let run = Run {
        options,
        settings,
        commands,
        camera,
        animation,
        show,
        extras,
        scheme,
        csg_limit,
        renderer: OnceCell::new(),
        start_dir,
        stdin: RefCell::default(),
        design: OnceCell::new(),
        dependencies,
    };
    let mut status = Ok(());
    for output in &outputs {
        if let Err(e) = run.export(&input, output) {
            status = Err(e);
        }
    }
    if let Some(path) = run.options.get("d") {
        run.write_dependencies(path, &outputs)?;
    }
    status
}

fn main() -> ExitCode {
    // For assistants, which start it this way and then talk to it.
    if std::env::args().skip(1).eq(["mcp"]) {
        mcp::run();
        return ExitCode::SUCCESS;
    }
    match stack::with_large_stack(run) {
        Ok(Ok(())) => ExitCode::SUCCESS,
        Ok(Err(Exit(status))) => ExitCode::from(status),
        Err(_) => ExitCode::FAILURE,
    }
}
