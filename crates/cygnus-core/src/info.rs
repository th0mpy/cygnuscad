//! Facts about this program and the computer, for reports about problems.

use crate::features;
use crate::fileutils;

fn output(program: &str, args: &[&str]) -> String {
    let output = std::process::Command::new(program).args(args).output();
    output.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

/// The system, and with `extended` also processors and memory.
pub fn system(extended: bool) -> String {
    if !cfg!(target_os = "macos") {
        return format!("{} {}", std::env::consts::OS, std::env::consts::ARCH);
    }
    let fact = |name| output("/usr/sbin/sysctl", &["-n", name]);
    let version = output("/usr/bin/sw_vers", &["-productVersion"]);
    let mut result = format!("macOS {version} {} {}", output("/usr/bin/uname", &["-m"]), fact("hw.model"));
    if extended {
        let count = fact("hw.physicalcpu");
        let plural = if count == "1" { "" } else { "s" };
        let memory = fact("hw.memsize").parse().unwrap_or(0.0) / f64::from(1 << 30);
        result += &format!(" {count} CPU{plural} {memory:.2} GB RAM");
    }
    result
}

fn variable(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| "<not set>".into())
}

/// `more` has lines that only the caller knows.
pub fn describe(more: &str, resources: Option<&str>) -> String {
    let version = crate::version();
    let features: Vec<String> =
        features::ALL.iter().map(|(f, name)| format!("{name}{}", if f.enabled() { "*" } else { "" })).collect();
    let program = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.display().to_string()));
    let library = fileutils::user_library_path();
    let list = |paths: Vec<String>| paths.iter().map(|p| format!("  {p}\n")).collect::<String>();
    let own_fonts = resources.map(|r| fileutils::join(r, "fonts"));
    let fonts = std::env::var("OPENSCAD_FONT_PATH").unwrap_or_default();
    let fonts = fonts.split(':').filter(|p| !p.is_empty()).map(String::from).chain(own_fonts).collect();
    let config = format!("{}/Library/Application Support/OpenSCAD", std::env::var("HOME").unwrap_or_default());
    format!(
        "OpenSCAD Version: {version} (Rust)\nSystem information: {}\nUser Agent: OpenSCAD/{version} ({})\n\
         Compiler: {}\nDebug build: {}\n{}{more}Features: {}\nApplication Path: {}\nDocuments Path: {}\n\
         Resource Path: {}\nUser Library Path: {library}\nUser Config Path: {config}\nOPENSCADPATH: {}\n\
         OpenSCAD library path:\n{}\nOPENSCAD_FONT_PATH: {}\nOpenSCAD font path:\n{}",
        system(true), system(false), env!("COMPILER"), if cfg!(debug_assertions) { "Yes" } else { "No" },
        include_str!(concat!(env!("OUT_DIR"), "/libraries.txt")), features.join(", "), program.unwrap_or_default(),
        fileutils::parent(&fileutils::parent(&library)), resources.unwrap_or("<not found>"),
        variable("OPENSCADPATH"), list(fileutils::default_library_path(resources)), variable("OPENSCAD_FONT_PATH"), list(fonts),
    )
}
