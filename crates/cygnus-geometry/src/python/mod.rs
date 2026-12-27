//! Designs written in Python. The Python of the user runs them in a process of
//! its own, and hands back a design in OpenSCAD's language.

use crate::evaluate::evaluate;
use crate::{tessellate, Geometry};
use cygnus_core::camera::{Camera, RenderVariables};
use cygnus_core::context::{parse_design, Session};
use cygnus_core::diag::{log, log_plain, Group, HardWarning};
use cygnus_core::json::{self, Json};
use cygnus_core::location::Location;
use cygnus_core::value::Value;
use cygnus_core::fileutils;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::time::{Duration, Instant};

const START: &str = include_str!("start.py");
const MODULE: &str = include_str!("openscad.py");
const MISSING: &str = "Python not found. Is it installed ?";

/// Whether a file name is that of a design in Python.
pub fn is_python(path: &str) -> bool {
    path.ends_with(".py")
}

/// The Python of this virtual environment, or else the first one there is.
pub fn find(environment: &str) -> Result<PathBuf, String> {
    let bin = Path::new(environment).join("bin/python3");
    if !environment.is_empty() && bin.is_file() {
        return Ok(bin);
    }
    let path = std::env::var_os("PATH").unwrap_or_default();
    let mut folders: Vec<PathBuf> = std::env::split_paths(&path).collect();
    // Programs that are not started from a terminal have a short path.
    let usual = ["/opt/homebrew/bin", "/usr/local/bin", "/Library/Frameworks/Python.framework/Versions/Current/bin", "/usr/bin"];
    folders.extend(usual.iter().map(PathBuf::from));
    // Without these tools the one of macOS only asks to install them.
    let tools = ["/Library/Developer/CommandLineTools/usr/bin/python3", "/Applications/Xcode.app"];
    let system = !cfg!(target_os = "macos") || tools.iter().any(|t| Path::new(t).exists());
    let found = folders.into_iter().map(|f| f.join("python3")).find(|p| p.is_file() && (system || !p.starts_with("/usr/bin")));
    found.ok_or_else(|| MISSING.into())
}

/// Runs a module such as `pip`, with the input and output of this program.
pub fn run_module(python: &Path, module: &str, arguments: &[String]) -> Result<i32, String> {
    let status = Command::new(python).arg("-m").arg(module).args(arguments).status().map_err(|e| e.to_string())?;
    Ok(status.code().unwrap_or(1))
}

/// Makes a virtual environment in an empty folder.
pub fn create_environment(python: &Path, folder: &str) -> Result<(), String> {
    let done = Command::new(python).args(["-m", "venv", folder]).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if done.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&done.stderr).into_owned()) }
}

pub struct Job<'a> {
    pub source: &'a str,
    pub path: &'a str,
    pub time: f64,
    pub python: &'a Path,
    /// Where it runs, if not here.
    pub folder: Option<&'a str>,
}

/// What came of it. If there are errors, there may be a design nevertheless.
#[derive(Debug, Default)]
pub struct Outcome {
    pub version: String,
    pub design: String,
    pub printed: String,
    /// Written to where errors go, and the calls that led to one.
    pub warned: String,
    pub error: String,
    /// Where the error is, counting from 1, or 0.
    pub line: usize,
}

impl Outcome {
    /// Tells what it printed and what went wrong.
    pub fn report(&self, path: &str) -> Result<(), HardWarning> {
        for t in [&self.printed, &self.warned].map(|t| t.trim_end()).into_iter().filter(|t| !t.is_empty()) {
            log_plain(Group::None, t.as_bytes().to_vec())?;
        }
        if self.error.is_empty() {
            return Ok(());
        }
        let line = self.line as i32;
        let place = if line > 0 { Location::new(line, 1, line, 1, Rc::from(path)) } else { Location::none() };
        log(Group::Error, &place, &fileutils::parent(path), self.error.as_bytes().to_vec())
    }
}

/// Ends the process however the work here ends.
struct Process(Child);

impl Process {
    /// Gives it a moment to end by itself.
    fn end(&mut self) {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            if !matches!(self.0.try_wait(), Ok(None)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // It fails if the process has ended, which is as good.
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn text(s: &str) -> Json {
    Json::string(s.as_bytes())
}

fn string(j: &Json, key: &str) -> Option<String> {
    match j.get(key) {
        Some(Json::String(s)) => Some(String::from_utf8_lossy(s).into_owned()),
        _ => None,
    }
}

fn object(fields: Vec<(&str, Json)>) -> Json {
    Json::Object(fields.into_iter().map(|(k, v)| (k.as_bytes().into(), v)).collect())
}

/// Runs a design. `stopped` is asked again and again whether to give up.
pub fn run(job: &Job, stopped: &dyn Fn() -> bool) -> Result<Outcome, String> {
    let mut command = Command::new(job.python);
    command.args(["-c", START]).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // No folders with compiled files next to the designs.
    command.env("PYTHONDONTWRITEBYTECODE", "1").env("PYTHONIOENCODING", "utf-8");
    if let Some(f) = job.folder.filter(|f| Path::new(f).is_dir()) {
        command.current_dir(f);
    }
    let child = command.spawn().map_err(|e| format!("{}: {e}", job.python.display()))?;
    let mut child = Process(child);
    let (Some(mut input), Some(output), Some(mut errors)) = (child.0.stdin.take(), child.0.stdout.take(), child.0.stderr.take()) else {
        return Err(MISSING.into());
    };
    let (send, lines) = channel();
    std::thread::spawn(move || {
        for line in BufReader::new(output).split(b'\n').map_while(Result::ok) {
            if send.send(line).is_err() {
                break;
            }
        }
    });
    // Whatever other programs print that the design starts.
    let others = std::thread::spawn(move || {
        let mut all = Vec::new();
        let _ = errors.read_to_end(&mut all);
        String::from_utf8_lossy(&all).into_owned()
    });
    let mut folders: Vec<Json> = Vec::new();
    folders.push(text(&fileutils::parent(&fileutils::absolute(job.path))));
    folders.push(text(&fileutils::user_library_path()));
    let mut first = Some(object(vec![
        ("module", text(MODULE)),
        ("source", text(job.source)),
        ("path", text(job.path)),
        ("time", Json::number(job.time)),
        ("folders", Json::Array(folders)),
    ]));
    let mut out = Outcome::default();
    loop {
        let line = match lines.recv_timeout(Duration::from_millis(50)) {
            Ok(l) => l,
            Err(RecvTimeoutError::Timeout) if stopped() => return Err(String::new()),
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                child.end();
                drop(child);
                let said = others.join().unwrap_or_default();
                return Err(if said.trim().is_empty() { "Python ended early".into() } else { said });
            }
        };
        let Ok(j) = json::parse(&line) else { continue };
        let answer = if let Some(v) = string(&j, "version") {
            out.version = v;
            first.take()
        } else if let Some(design) = string(&j, "mesh") {
            Some(reply(mesh(&design, job.path, j.get("triangulate") == Some(&Json::Bool(true)))))
        } else if let Some(v) = string(&j, "value") {
            Some(reply(value(&v, job.path)))
        } else {
            // On one line, as the lines would not be those of the file.
            out.design = string(&j, "design").unwrap_or_default().replace('\n', " ");
            out.warned = string(&j, "warned").unwrap_or_default();
            if let Some(Json::Number(n, _)) = j.get("line") {
                out.line = *n as usize;
            }
            out.printed = string(&j, "printed").unwrap_or_default();
            out.error = string(&j, "error").unwrap_or_default();
            drop(input);
            child.end();
            drop(child);
            // A program in the background may hold on to it for long.
            if others.is_finished() {
                out.warned += &others.join().unwrap_or_default();
            }
            return Ok(out);
        };
        if let Some(a) = answer {
            let mut line = Vec::new();
            a.write(&mut line, 0);
            line.push(b'\n');
            // If it has ended, the next message says so.
            let _ = input.write_all(&line).and_then(|()| input.flush());
        }
    }
}

fn reply(r: Result<Json, String>) -> Json {
    match r {
        Ok(v) => object(vec![("result", v)]),
        Err(e) => object(vec![("error", text(&e))]),
    }
}

fn variables() -> RenderVariables {
    RenderVariables { preview: false, time: 0.0, camera: Camera::default() }
}

/// Runs a small design in between.
fn with_design<T>(design: &str, path: &str, then: impl FnOnce(&Session, Rc<cygnus_core::ast::SourceFile>, &str) -> Option<T>) -> Result<T, String> {
    let failed = || String::from("OpenSCAD could not evaluate this");
    let file = Rc::new(parse_design(design.as_bytes(), b"", path).map_err(|_| failed())?);
    let path = fileutils::absolute(path);
    let folder = fileutils::parent(&path);
    let session = Session::new(folder.clone(), path, Vec::new());
    then(&session, file, &folder).ok_or_else(failed)
}

fn mesh(design: &str, path: &str, triangulate: bool) -> Result<Json, String> {
    with_design(design, path, |session, file, folder| {
        let builtins = session.builtin_context(&variables());
        let (root, _) = session.run(&file, &builtins.ctx).ok()?;
        let numbers = |p: &[f64]| Json::Array(p.iter().map(|x| Json::number(*x)).collect());
        Some(match evaluate(&root, folder).ok()? {
            None => Json::Null,
            Some(Geometry::Polygon(p)) => {
                let outlines = p.outlines.iter().map(|o| Json::Array(o.points.iter().map(|p| numbers(p)).collect()));
                Json::Array(vec![Json::Array(outlines.collect()), Json::Null, Json::Bool(false)])
            }
            Some(g) => {
                let m = g.to_mesh();
                let mut faces: Vec<Vec<u32>> = m.faces.clone();
                if triangulate && !m.triangular {
                    let points: Vec<[f32; 3]> = m.vertices.iter().map(|v| v.map(|x| x as f32)).collect();
                    faces = faces.iter().flat_map(|f| tessellate::face(&points, f)).map(|t| t.to_vec()).collect();
                }
                let points = Json::Array(m.vertices.iter().map(|v| numbers(v)).collect());
                let whole = |i: &u32| Json::Number(f64::from(*i), i.to_string());
                let faces = Json::Array(faces.iter().map(|f| Json::Array(f.iter().map(whole).collect())).collect());
                Json::Array(vec![points, faces, Json::Bool(true)])
            }
        })
    })
}

fn value(expression: &str, path: &str) -> Result<Json, String> {
    fn convert(v: &Value) -> Json {
        match v {
            Value::Number(n) => Json::number(*n),
            Value::Vector(l) => Json::Array(l.iter().map(convert).collect()),
            _ => Json::Null,
        }
    }
    with_design(&format!("answer={expression};"), path, |session, file, _| {
        let builtins = session.builtin_context(&variables());
        let (_, ctx) = session.run(&file, &builtins.ctx).ok()?;
        Some(convert(&ctx?.local("answer")?))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn python(source: &str) -> Outcome {
        let python = find("").expect("Python is needed for this test");
        run(&Job { source, path: "/tmp/test.py", time: 0.25, python: &python, folder: None }, &|| false).unwrap()
    }

    #[test]
    fn makes_designs() {
        let r = python("from openscad import *\nfn=20\ns = sphere(r=5) - cube([1,2,3], center=True)\ns.top = [[1,0,0,0],[0,1,0,0],[0,0,1,5],[0,0,0,1]]\ns = s + [1,2,3]\nprint(s.top[2], t)\nshow(s.color('red') | circle(d=4).linear_extrude(height=3))\n");
        assert_eq!((r.error.as_str(), r.printed.as_str()), ("", "[0.0, 0.0, 1.0, 8.0] 0.25\n"));
        let expected = "union(){\ncolor(c=\"red\",alpha=1.0)\nmultmatrix([[1,0,0,1],[0,1,0,2],[0,0,1,3],[0,0,0,1]])\ndifference(){\nsphere(r=5,$fn=20,$fa=12,$fs=2);\ncube(size=[1,2,3],center=true);\n}\nlinear_extrude(height=3,convexity=1,center=false,$fn=20,$fa=12,$fs=2)\ncircle(r=2.0,$fn=20,$fa=12,$fs=2);\n}\n";
        assert_eq!(r.design, expected.replace('\n', " "));
    }

    #[test]
    fn answers_questions() {
        let r = python("from openscad import *\np, f = (cube(2) | cube(2) + [1, 0, 0]).mesh(True)\nprint(len(p) >= 8, min(len(x) for x in f), max(x[0] for x in p))\nprint([sorted(o) for o in square(3).mesh()])\nprint(sorted(cube(1).mesh()[0])[0])\n");
        assert_eq!(r.error, "");
        assert_eq!(r.printed, "True 3 3.0\n[[[0.0, 0.0], [0.0, 3.0], [3.0, 0.0], [3.0, 3.0]]]\n[0.0, 0.0, 0.0]\n");
    }

    #[test]
    fn reports_errors() {
        let r = python("from openscad import *\nshow(cube(1))\ncube(-1)\n");
        assert_eq!((r.error.as_str(), r.line, r.warned.as_str()), ("TypeError: Cube Dimensions must be positive", 3, ""));
        assert!(r.design.starts_with("cube("));
        let r = python("def f():\n  return 1 / 0\nf()");
        assert_eq!((r.error.as_str(), r.line), ("ZeroDivisionError: division by zero", 2));
        assert!(r.warned.contains("line 3") && !r.warned.contains("<string>"), "{}", r.warned);
        let r = python("\nx = (");
        assert!(r.error.starts_with("SyntaxError: ") && r.line == 2, "{r:?}");
        assert_eq!(python("import sys, os\nos.system('echo hi')\nsys.exit(0)").error, "");
    }

    #[test]
    fn can_be_stopped() {
        let python = find("").unwrap();
        let job = Job { source: "while True: pass", path: "/tmp/test.py", time: 0.0, python: &python, folder: None };
        let start = Instant::now();
        assert_eq!(run(&job, &|| start.elapsed() > Duration::from_millis(300)).unwrap_err(), "");
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn uses_virtual_environments() {
        let folder = std::env::temp_dir().join(format!("cygnus-venv-{}", std::process::id()));
        std::fs::create_dir(&folder).unwrap();
        let path = folder.to_str().unwrap();
        create_environment(&find("").unwrap(), path).unwrap();
        let python = find(path).unwrap();
        let r = run(&Job { source: "import sys\nprint(sys.prefix)", path: "/tmp/test.py", time: 0.0, python: &python, folder: None }, &|| false);
        std::fs::remove_dir_all(&folder).unwrap();
        assert!(python.starts_with(path));
        assert!(r.unwrap().printed.trim().ends_with(folder.file_name().unwrap().to_str().unwrap()));
    }

    #[test]
    fn deep_objects_work() {
        let r = python("from openscad import *\no = cube(1)\nfor i in range(3000): o = o | cube(1)\nshow(o)");
        assert_eq!((r.error.as_str(), r.design.matches("cube").count()), ("", 3001));
    }
}
