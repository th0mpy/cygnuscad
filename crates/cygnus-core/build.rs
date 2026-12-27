//! Finds out which versions of other libraries are built in.

use std::fmt::Write;

/// Name of the package and how it is shown.
const SHOWN: [(&str, &str); 16] = [
    ("manifold-rust", "manifold-rust (solids)"),
    ("clipper2-rust", "clipper2-rust (polygons)"),
    ("tess2-rust", "tess2-rust (faces)"),
    ("boostvoronoi", "boostvoronoi (roofs)"),
    ("dashu-int", "dashu-int (whole numbers)"),
    ("harfrust", "harfrust (text layout)"),
    ("skrifa", "skrifa (fonts)"),
    ("wgpu", "wgpu (graphics)"),
    ("png", "png"),
    ("zip", "zip"),
    ("quick-xml", "quick-xml"),
    ("roxmltree", "roxmltree"),
    ("objc2", "objc2"),
    ("objc2-app-kit", "objc2-app-kit (interface)"),
    ("hidapi", "HIDAPI"),
    ("pyo3", "pyo3 (Python)"),
];

fn main() {
    let lock = "../../Cargo.lock";
    println!("cargo:rerun-if-changed={lock}");
    let text = std::fs::read_to_string(lock).unwrap_or_default();
    let mut list = String::new();
    for (name, shown) in SHOWN {
        let start = format!("name = \"{name}\"\nversion = \"");
        if let Some(i) = text.find(&start) {
            let version = text[i + start.len()..].split('"').next().unwrap_or_default();
            _ = writeln!(list, "{shown} version: {version}");
        }
    }
    println!("cargo:rustc-env=COMPILER={}", output(&std::env::var("RUSTC").unwrap_or_default(), &["--version"]));
    let folder = std::env::var("OUT_DIR").expect("cargo sets this");
    std::fs::write(format!("{folder}/libraries.txt"), list).expect("the folder can be written");
}

fn output(program: &str, args: &[&str]) -> String {
    let output = std::process::Command::new(program).args(args).output();
    output.map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}
