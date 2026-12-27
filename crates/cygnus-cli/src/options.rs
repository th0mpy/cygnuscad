//! Command line syntax, following that of the original.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Takes {
    Nothing,
    Value,
    /// Only these words, or a value attached with `=`.
    Maybe(&'static [&'static str]),
}

pub struct Spec {
    pub name: &'static str,
    pub short: Option<char>,
    takes: Takes,
    /// Empty for options that are not listed.
    help: &'static str,
}

const fn opt(name: &'static str, short: Option<char>, takes: Takes, help: &'static str) -> Spec {
    Spec { name, short, takes, help }
}

use Takes::{Maybe, Nothing, Value};

pub const OPTIONS: &[Spec] = &[
    opt("export-format", None, Value, "overrides format of exported scad file when using option '-o', arg can be any of its supported file extensions.  For ASCII stl export, specify 'asciistl', and for binary stl export, specify 'binstl'.  ASCII export is the current stl default, but binary stl is planned as the future default so asciistl should be explicitly specified in scripts when needed."),
    opt("o", Some('o'), Value, "output specified file instead of running the GUI. The file extension specifies the type: stl, off, obj, wrl, 3mf, csg, dxf, svg, pdf, png, echo, ast, term, nef3, nefdbg, param, pov. May be used multiple times for different exports. Use '-' for stdout"),
    opt("O", Some('O'), Value, "pass settings value to the file export using the format section/key=value, e.g export-pdf/paper-size=a3. Use --help-export to list all available settings."),
    opt("D", Some('D'), Value, "var=val -pre-define variables"),
    opt("p", Some('p'), Value, "customizer parameter file"),
    opt("P", Some('P'), Value, "customizer parameter set"),
    opt("enable", None, Value, "enable experimental features (specify 'all' for enabling all available features): roof | input-driver-dbus | lazy-union | vertex-object-renderers-indexing | vector-swizzle | discretization-by-error | ai-features | python-engine"),
    opt("help", Some('h'), Nothing, "print this help message and exit"),
    opt("help-export", None, Nothing, "print list of export parameters and values that can be set via -O"),
    opt("version", Some('v'), Nothing, "print the version"),
    opt("info", None, Nothing, "print information about the build process"),
    opt("camera", None, Value, "camera parameters when exporting png: =translate_x,y,z,rot_x,y,z,dist or =eye_x,y,z,center_x,y,z"),
    opt("autocenter", None, Nothing, "adjust camera to look at object's center"),
    opt("viewall", None, Nothing, "adjust camera to fit object"),
    opt("backend", None, Value, "3D rendering backend to use: 'CGAL' (old/slow) or 'Manifold' (new/fast) [default]"),
    opt("imgsize", None, Value, "=width,height of exported png"),
    opt("render", None, Maybe(&["force", "cgal"]), "for full geometry evaluation when exporting png"),
    opt("preview", None, Maybe(&["throwntogether"]), "[=throwntogether] -for ThrownTogether preview png"),
    opt("animate", None, Value, "export N animated frames"),
    opt("animate-sharding", None, Value, "Parameter <shard>/<num_shards> - Divide work into <num_shards> and only output frames for <shard>. E.g. 2/5 only outputs the second 1/5 of frames. Use to parallelize work on multiple cores or machines."),
    opt("view", None, Value, "=view options: axes | crosshairs | edges | scales"),
    opt("projection", None, Value, "=(o)rtho or (p)erspective when exporting png"),
    opt("csglimit", None, Value, "=n -stop rendering at n CSG elements when exporting png"),
    opt("summary", None, Value, "enable additional render summary and statistics: all | cache | time | camera | geometry | bounding-box | area"),
    opt("summary-file", None, Value, "output summary information in JSON format to the given file, using '-' outputs to stdout"),
    opt("colorscheme", None, Value, "=colorscheme"),
    opt("d", Some('d'), Value, "deps_file -generate a dependency file for make"),
    opt("m", Some('m'), Value, "make_cmd -runs make_cmd file if file is missing"),
    opt("trust-python", None, Nothing, "Trust python"),
    opt("python-module", None, Value, "=module Call pip python module"),
    opt("quiet", Some('q'), Nothing, "quiet mode (don't print anything *except* errors)"),
    opt("reset-window-settings", None, Nothing, "Reset GUI settings for window placement and fonts."),
    opt("hardwarnings", None, Nothing, "Stop on the first warning"),
    opt("import-unlimit", None, Value, "=Remove specific import limitations, never use with untrusted files: svg-use"),
    opt("trace-depth", None, Value, "=n, maximum number of trace messages"),
    opt("trace-usermodule-parameters", None, Value, "=true/false, configure the output of user module parameters in a trace"),
    opt("check-parameters", None, Value, "=true/false, configure the parameter check for user modules and functions"),
    opt("check-parameter-ranges", None, Value, "=true/false, configure the parameter range check for builtin modules"),
    opt("debug", None, Value, "special debug info - specify 'all' or a set of source file names"),
    opt("animate_sharding", None, Value, ""),
];

pub struct Options {
    given: Vec<(&'static str, String)>,
    pub inputs: Vec<String>,
}

impl Options {
    pub fn has(&self, name: &str) -> bool {
        self.get(name).is_some()
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.given.iter().find(|g| g.0 == name).map(|g| g.1.as_str())
    }

    pub fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        self.given.iter().filter(move |g| g.0 == name).map(|g| g.1.as_str())
    }

    pub fn parse(args: &[String]) -> Result<Options, String> {
        let mut out = Options { given: Vec::new(), inputs: Vec::new() };
        let mut args = args.iter().peekable();
        while let Some(arg) = args.next() {
            if arg == "--" {
                out.inputs.extend(args.by_ref().cloned());
            } else if let Some(long) = arg.strip_prefix("--") {
                let (name, attached) = match long.split_once('=') {
                    Some((n, v)) => (n, Some(v.to_string())),
                    None => (long, None),
                };
                let spec = find(name)?;
                let value = match (spec.takes, attached) {
                    (Nothing, None) => String::new(),
                    (Nothing, Some(_)) => {
                        return Err(format!("option '--{name}' does not take any arguments"));
                    }
                    (_, Some(v)) => v,
                    (Maybe(words), None) => args.next_if(|a| words.contains(&a.as_str())).cloned().unwrap_or_default(),
                    (Value, None) => next_value(&mut args).ok_or_else(|| missing(&format!("--{}", spec.name)))?,
                };
                out.given.push((spec.name, value));
            } else if arg.len() > 1 && arg.starts_with('-') {
                let mut rest = &arg[1..];
                while let Some(c) = rest.chars().next() {
                    rest = &rest[c.len_utf8()..];
                    let spec = OPTIONS.iter().find(|o| o.short == Some(c));
                    let spec = spec.ok_or_else(|| format!("unrecognised option '-{c}'"))?;
                    if spec.takes == Nothing {
                        out.given.push((spec.name, String::new()));
                        continue;
                    }
                    let value = if rest.is_empty() { next_value(&mut args) } else { Some(rest.to_string()) };
                    out.given.push((spec.name, value.ok_or_else(|| missing(&format!("-{c}")))?));
                    break;
                }
            } else {
                out.inputs.push(arg.clone());
            }
        }
        for once in OPTIONS.iter().filter(|o| !matches!(o.name, "o" | "O" | "D" | "enable" | "summary")) {
            if out.all(once.name).count() > 1 {
                return Err(format!("option '--{}' cannot be specified more than once", once.name));
            }
        }
        Ok(out)
    }
}

fn missing(option: &str) -> String {
    format!("the required argument for option '{option}' is missing")
}

fn next_value<'a>(args: &mut std::iter::Peekable<impl Iterator<Item = &'a String>>) -> Option<String> {
    args.next_if(|a| !is_option(a)).cloned()
}

/// A lone `-` stands for standard input or output, and numbers may be negative.
fn is_option(arg: &str) -> bool {
    arg.len() > 1 && arg.starts_with('-') && !arg[1..].starts_with(|c: char| c.is_ascii_digit() || c == '.')
}

/// Long options can be shortened as long as they stay unique.
fn find(name: &str) -> Result<&'static Spec, String> {
    if let Some(o) = OPTIONS.iter().find(|o| o.name == name && name.len() > 1) {
        return Ok(o);
    }
    let mut matching = OPTIONS.iter().filter(|o| o.name.len() > 1 && o.name.starts_with(name));
    match (matching.next(), matching.next()) {
        (Some(o), None) => Ok(o),
        (Some(_), Some(_)) => Err(format!("option '--{name}' is ambiguous")),
        _ => Err(format!("unrecognised option '--{name}'")),
    }
}

pub fn help() -> String {
    const COLUMN: usize = 34;
    let mut out = String::from("Allowed options:\n");
    for o in OPTIONS.iter().filter(|o| !o.help.is_empty()) {
        let mut head = match (o.short, o.name.len()) {
            (Some(c), 1) => format!("  -{c}"),
            (Some(c), _) => format!("  -{c} [ --{} ]", o.name),
            (None, _) => format!("  --{}", o.name),
        };
        head += match o.takes {
            Nothing => "",
            Value => " arg",
            Maybe(_) => " [=arg(=)]",
        };
        out += &format!("{head:COLUMN$} ");
        let mut width = 0;
        for word in o.help.split(' ') {
            if width > 0 && width + word.len() > 78 - COLUMN {
                out += &format!("\n{:COLUMN$} ", "");
                width = 0;
            }
            if width > 0 {
                out.push(' ');
            }
            out += word;
            width += word.len() + 1;
        }
        out.push('\n');
    }
    out
}
