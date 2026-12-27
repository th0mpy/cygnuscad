//! Runs the original's regression suites against the `cygnus` command.
//!
//!     cargo run -p regress -- [--source DIR] [--diff] [--filter TEXT] [SUITE...]
//!
//! The original source tree is only read. Its test data is copied below
//! `target/regress`, where the generated inputs are added.

mod cmake;
mod image;
mod pdf;

use cmake::Test;
use cygnus_core::json::{self, Json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(120);

/// Expected messages name designs relative to a directory two levels down.
const BUILD_DIR: &str = "build/tests";
/// The kinds of output that can be compared so far.
const SUFFIXES: &[&str] = &["3mf", "ast", "csg", "echo", "json", "obj", "off", "png", "pov", "stl", "svg", "term", "wrl"];

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let target = to.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Copies the test data and creates the inputs the original's build generates.
fn prepare(source: &Path, work: &Path) -> std::io::Result<()> {
    // The number changes when there is more to prepare.
    let ready = work.join("ready-2");
    if ready.exists() {
        return Ok(());
    }
    if work.exists() {
        std::fs::remove_dir_all(work)?;
    }
    copy_tree(&source.join("tests/data"), &work.join("tests/data"))?;
    copy_tree(&source.join("examples"), &work.join("examples"))?;
    std::fs::create_dir_all(work.join("output"))?;
    std::fs::create_dir_all(work.join(BUILD_DIR))?;
    let scad = work.join("tests/data/scad");
    for (template, target) in [
        ("include-tests", "misc"),
        ("use-tests", "misc"),
        ("import_stl-tests", "3D/features"),
        ("import_3mf-tests", "3D/features"),
        ("import_dxf-tests", "2D/features"),
    ] {
        let text = std::fs::read_to_string(scad.join(format!("templates/{template}-template.scad")))?;
        let tests = work.join("tests").canonicalize()?;
        let text = text.replace("@CMAKE_CURRENT_SOURCE_DIR@", &tests.to_string_lossy());
        std::fs::write(scad.join(target).join(format!("{template}.scad")), text)?;
    }
    let mut big = String::new();
    for x in 1..100 {
        for y in 1..100 {
            for z in 1..10 {
                big += &format!("translate([{x}, {y}, {z}])\n  cube(0.5);\n");
            }
        }
    }
    big += "echo(\"100000 elements processed\");\n";
    std::fs::write(work.join("tests/data/scad/issues/issue2342.scad"), big)?;
    let viewbox = work.join("tests/data/svg/viewbox");
    let template = std::fs::read_to_string(viewbox.join("viewbox-tests.svg.in"))?;
    let write = |width: u32, height: u32, aspect: &str| {
        let text = template
            .replace("__VIEWBOX__", &format!("viewBox=\"0 0 {width} {height}\""))
            .replace("__PRESERVE_ASPECT_RATIO__", &format!("preserveAspectRatio=\"{aspect}\""));
        let name: Vec<&str> = aspect.split(' ').rev().collect();
        std::fs::write(viewbox.join(format!("viewbox_{width}x{height}_{}.svg", name.join("_"))), text)
    };
    write(300, 400, "none")?;
    write(600, 200, "none")?;
    for (width, height, fit, aligned) in [
        (300, 400, "meet", ["xMinYMin", "xMidYMin", "xMaxYMin"]),
        (600, 200, "meet", ["xMinYMin", "xMinYMid", "xMinYMax"]),
        (600, 200, "slice", ["xMinYMin", "xMidYMin", "xMaxYMin"]),
        (600, 600, "slice", ["xMinYMin", "xMinYMid", "xMinYMax"]),
    ] {
        for align in aligned {
            write(width, height, &format!("{align} {fit}"))?;
        }
    }
    std::fs::write(ready, "")
}

fn normalize(text: &[u8]) -> String {
    let text = match std::str::from_utf8(text) {
        Ok(t) => t.to_string(),
        Err(_) => text.iter().map(|b| *b as char).collect(),
    };
    let text = text.replace("\r\n", "\n");
    let mut lines = Vec::new();
    for line in text.trim_matches(['\r', '\n']).split('\n') {
        let trace = line.strip_prefix("TRACE:").map(str::trim);
        if trace.is_some_and(|t| t.starts_with("*** Excluding ") && t.ends_with(" frames ***")) {
            continue;
        }
        // Files are stamped with their modification time, which copying changes.
        let mut line = line.to_string();
        if let Some(i) = line.find(", timestamp = ") {
            // The C++ library may count from a later year, giving negative numbers.
            let digits = line[i + 14..].chars().take_while(|c| c.is_ascii_digit() || *c == '-').count();
            line.replace_range(i..i + 14 + digits, "");
        }
        lines.push(line);
    }
    lines.join("\n")
}

/// Removes every match of `start`, anything but quotes, and a quote.
fn without_attributes(mut text: &str, start: &str) -> String {
    let mut out = String::new();
    while let Some(i) = text.find(start) {
        let rest = &text[i + start.len()..];
        let Some(end) = rest.match_indices('"').nth(1).map(|m| m.0) else { break };
        out += text[..i].trim_end();
        text = &rest[end + 1..];
    }
    out + text
}

/// The model in a 3MF file, without what differs each time. The expected files
/// contain only the model.
fn model(data: &[u8]) -> Result<String, String> {
    let mut text = String::new();
    if data.starts_with(b"PK") {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|e| e.to_string())?;
        let mut file = zip.by_name("3D/3dmodel.model").map_err(|e| e.to_string())?;
        std::io::Read::read_to_string(&mut file, &mut text).map_err(|e| e.to_string())?;
    } else {
        text = String::from_utf8_lossy(data).into_owned();
    }
    for name in [" p:UUID=", " preserve=", " xmlns:"] {
        text = without_attributes(&text, name);
    }
    let undated = |l: &str| if l.contains("CreationDate") { "CreationDate".into() } else { l.replace("\" />", "\"/>") };
    Ok(text.trim_end().lines().map(undated).collect::<Vec<_>>().join("\n"))
}

/// JSON is compared by content, with whole numbers told apart from others.
fn same_layout(text: &[u8]) -> Result<String, String> {
    fn sort(j: &mut Json) {
        match j {
            Json::Array(items) => items.iter_mut().for_each(sort),
            Json::Object(items) => {
                items.sort_by(|a, b| a.0.cmp(&b.0));
                items.iter_mut().for_each(|i| sort(&mut i.1));
            }
            _ => {}
        }
    }
    let mut j = json::parse(text)?;
    sort(&mut j);
    let mut out = Vec::new();
    j.write(&mut out, 1);
    Ok(String::from_utf8_lossy(&out).into_owned())
}

struct Setup {
    openscad: PathBuf,
    regression: PathBuf,
    work: PathBuf,
}

/// Runs OpenSCAD once.
fn convert(setup: &Setup, args: &[String], input: Option<&Path>, output: &Path, stdin: Stdio) -> Result<ExitStatus, String> {
    let _ = std::fs::remove_file(output);
    let mut child = Command::new(&setup.openscad)
        .args(args)
        .arg(input.unwrap_or(Path::new("-")))
        .arg("-o")
        .arg(output)
        .current_dir(setup.work.join(BUILD_DIR))
        .env("OPENSCADPATH", setup.work.join("tests/data/libraries"))
        .env("OPENSCAD_FONT_PATH", setup.work.join("tests/data/ttf"))
        .stdin(stdin)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    let start = Instant::now();
    loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok(s);
        }
        if start.elapsed() > TIMEOUT {
            let _ = child.kill();
            let _ = child.wait();
            return Err("timed out".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn run(case: &Test, name: &str, setup: &Setup) -> Result<(), String> {
    let output = setup.work.join("output").join(format!("{}-{name}.{}", case.suite, case.suffix));
    let mut input = PathBuf::from(&case.input);
    let write = |path: &Path, text: String| std::fs::write(path, text).map_err(|e| e.to_string());
    let import = |path: &Path| format!("import({:?});", path.to_string_lossy());
    let mut exported = None;
    if let Some(format) = &case.through {
        let scratch = |ext: &str| output.with_file_name(format!("{}-{name}-{ext}", case.suite));
        if !case.input.ends_with(".scad") && !case.input.ends_with(".csg") {
            let design = scratch("input.scad");
            write(&design, import(&input))?;
            input = design;
        }
        // Paths in this format are relative to the design.
        let target = match format.as_str() {
            "csg" => input.with_file_name(format!("{name}-{}.csg", case.suite)),
            _ => scratch(&format!("exported.{format}")),
        };
        let force = |a: &String| if a.starts_with("--render") { "--render=force".into() } else { a.clone() };
        let args: Vec<String> = case.args.iter().map(force).collect();
        let status = convert(setup, &args, Some(&input), &target, Stdio::null())?;
        if !status.success() {
            return Err(format!("first export: {status}"));
        }
        if format == "pdf" {
            // Files in this format cannot be imported.
            pdf::to_png(&target, &output)?;
            let expected = setup.regression.join(&case.expected_dir).join(format!("{name}-expected.png"));
            return image::compare(&expected, &output);
        }
        if format == "csg" {
            input = target.clone();
            exported = Some(target);
        } else {
            input = target.with_extension("scad");
            write(&input, import(&target))?;
        }
    }
    let status = if case.stdin {
        let file = std::fs::File::open(&input).map_err(|e| e.to_string())?;
        convert(setup, &case.args, None, &output, file.into())?
    } else {
        convert(setup, &case.args, Some(&input), &output, Stdio::null())?
    };
    if let Some(path) = exported {
        // It was put next to the design.
        std::fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    if case.fails {
        return if status.code() == Some(1) { Ok(()) } else { Err(format!("should fail, but: {status}")) };
    }
    if !status.success() {
        return Err(format!("exit status: {status}"));
    }
    let expected = setup.regression.join(&case.expected_dir).join(format!("{name}-expected.{}", case.suffix));
    if case.suffix == "png" {
        return image::compare(&expected, &output);
    }
    let comparable = |path: &Path| -> Result<String, String> {
        let text = std::fs::read(path).map_err(|e| e.to_string())?;
        match case.suffix.as_str() {
            "json" => same_layout(&text),
            "3mf" => model(&text),
            _ => Ok(normalize(&text)),
        }
    };
    let (expected, actual) = (comparable(&expected)?, comparable(&output)?);
    if expected == actual {
        return Ok(());
    }
    let (e, a): (Vec<_>, Vec<_>) = (expected.split('\n').collect(), actual.split('\n').collect());
    let i = e.iter().zip(&a).take_while(|(x, y)| x == y).count();
    let show = |l: &[&str]| l.get(i).map_or("<end>".into(), |s| s.chars().take(300).collect::<String>());
    Err(format!("line {}\n      want {}\n      got  {}", i + 1, show(&e), show(&a)))
}

fn main() -> ExitCode {
    let mut source = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join("Downloads/openscad-master");
    let mut filter = String::new();
    let mut show = false;
    let mut wanted = Vec::new();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--source" => source = args.next().unwrap_or_default().into(),
            "--filter" => filter = args.next().unwrap_or_default(),
            "--diff" => show = true,
            _ => wanted.push(a),
        }
    }
    let exe = std::env::current_exe().expect("the running program has a path");
    let bin = exe.parent().expect("the program is in a directory");
    let openscad = bin.join("cygnus");
    if !openscad.exists() {
        eprintln!("Build the port first: {} does not exist", openscad.display());
        return ExitCode::FAILURE;
    }
    let work = bin.parent().expect("target/PROFILE").join("regress");
    if let Err(e) = prepare(&source, &work) {
        eprintln!("Cannot prepare test data from {}: {e}", source.display());
        return ExitCode::FAILURE;
    }
    let definitions = match std::fs::read_to_string(source.join("tests/CMakeLists.txt")) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("Cannot read the test definitions: {e}");
            return ExitCode::FAILURE;
        }
    };
    let path = |dir: &str| work.join(dir).to_string_lossy().into_owned();
    let mut cases = cmake::read(&definitions, &path("tests"), &path("examples"));
    cases.retain(|c| {
        SUFFIXES.contains(&c.suffix.as_str())
            && c.design().contains(&filter)
            && (wanted.is_empty() || wanted.contains(&c.suite))
    });
    let all = cases.len();
    cases.retain(|c| !c.disabled);
    let disabled = all - cases.len();
    let setup = Setup { openscad, regression: source.join("tests/regression"), work };

    let next = AtomicUsize::new(0);
    let results = Mutex::new(BTreeMap::new());
    // Most of the time goes to waiting for the graphics driver, so more than one
    // for each core.
    let workers = 2 * std::thread::available_parallelism().map_or(4, |n| n.get());
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(case) = cases.get(i) else { break };
                let r = run(case, &case.design(), &setup);
                results.lock().expect("no worker panics while holding it").insert(i, r);
            });
        }
    });

    let results = results.into_inner().expect("all workers have finished");
    let mut totals: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut bugs = 0;
    for (i, r) in &results {
        let c = &cases[*i];
        let t = totals.entry(&c.suite).or_default();
        if c.bug && r.is_err() {
            bugs += 1;
        } else {
            t.1 += 1;
        }
        match r {
            Ok(()) => t.0 += 1,
            Err(e) => {
                let detail = if show { e.as_str() } else { e.lines().next().unwrap_or_default() };
                let kind = if c.bug { "KNOWN BUG" } else { "FAIL     " };
                println!("{kind} {}/{}: {detail}", c.suite, c.design());
            }
        }
    }
    for (suite, (ok, all)) in &totals {
        println!("{suite}: {ok} of {all} passed");
    }
    let (ok, run) = totals.values().fold((0, 0), |sum, t| (sum.0 + t.0, sum.1 + t.1));
    println!("Total: {ok} of {run} passed. Not counted: {bugs} known bugs of the original, {disabled} it has turned off");
    if !totals.is_empty() && totals.values().all(|(ok, all)| ok == all) { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}
