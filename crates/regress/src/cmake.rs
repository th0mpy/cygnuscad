//! Reads the test definitions from the original's `tests/CMakeLists.txt`.
//!
//! Only what that file uses for its lists is understood. All branches of
//! conditions are taken, except the part for builds without Manifold.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;

pub struct Test {
    pub suite: String,
    pub suffix: String,
    pub expected_dir: String,
    pub input: String,
    pub args: Vec<String>,
    /// The design is given on standard input.
    pub stdin: bool,
    /// Exports to this format first, and imports the result.
    pub through: Option<String>,
    /// Has to fail with status 1; there is no expected output.
    pub fails: bool,
    /// The original does not run it because of a known problem.
    pub disabled: bool,
    /// The original lists it among its bugs.
    pub bug: bool,
}

impl Test {
    /// The name of the design.
    pub fn design(&self) -> String {
        design(&self.input)
    }

    pub fn name(&self) -> String {
        format!("{}_{}", self.suite, self.design())
    }
}

fn design(path: &str) -> String {
    Path::new(path).file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

type Variables = BTreeMap<String, Vec<String>>;

#[derive(Clone, Copy, PartialEq)]
enum Section {
    None,
    Suffix,
    ExpectedDir,
    Script,
    Files,
    Args,
}

/// Splits into command names and arguments.
fn commands(text: &str) -> Vec<(String, Vec<(String, bool)>)> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    let mut word = String::new();
    while let Some(c) = chars.next() {
        match c {
            '#' => while chars.next_if(|c| *c != '\n').is_some() {},
            '(' => {
                out.push((std::mem::take(&mut word).trim().to_string(), arguments(&mut chars)));
            }
            '\n' => word.clear(),
            _ => word.push(c),
        }
    }
    out
}

/// Reads to the closing parenthesis. The flag tells quoted arguments.
fn arguments(chars: &mut std::iter::Peekable<std::str::Chars>) -> Vec<(String, bool)> {
    let mut args: Vec<(String, bool)> = Vec::new();
    let mut depth = 0;
    while let Some(c) = chars.next() {
        match c {
            '#' => while chars.next_if(|c| *c != '\n').is_some() {},
            '"' => {
                let mut s = String::new();
                while let Some(c) = chars.next().filter(|c| *c != '"') {
                    s.push(if c == '\\' { chars.next().unwrap_or(c) } else { c });
                }
                args.push((s, true));
            }
            '(' => depth += 1,
            ')' if depth == 0 => break,
            ')' => depth -= 1,
            c if c.is_whitespace() => {}
            c => {
                let mut s = String::from(c);
                while let Some(c) = chars.next_if(|c| !c.is_whitespace() && !"()\"".contains(*c)) {
                    s.push(c);
                }
                args.push((s, false));
            }
        }
    }
    args
}

fn expand(args: &[(String, bool)], vars: &Variables) -> Vec<String> {
    let mut out = Vec::new();
    for (arg, quoted) in args {
        if let Some(name) = arg.strip_prefix("${").and_then(|a| a.strip_suffix('}')).filter(|n| !n.contains('$')) {
            out.extend(vars.get(name).into_iter().flatten().cloned());
            continue;
        }
        let mut text = arg.replace("$<SEMICOLON>", ";");
        while let Some(start) = text.find("${") {
            let Some(len) = text[start..].find('}') else { break };
            let value = vars.get(&text[start + 2..start + len]).map(|v| v.join(";")).unwrap_or_default();
            text.replace_range(start..=start + len, &value);
        }
        if *quoted || !text.is_empty() {
            out.push(text);
        }
    }
    out
}

/// Only patterns with one star in the file name are used.
fn glob(pattern: &str, recurse: bool, out: &mut BTreeSet<String>) {
    let split = pattern.split_once('*').and_then(|(start, tail)| {
        let (dir, head) = start.rsplit_once('/')?;
        Some((dir, head, tail))
    });
    let Some((dir, head, tail)) = split else {
        if Path::new(pattern).exists() {
            out.insert(pattern.into());
        }
        return;
    };
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path().to_string_lossy().into_owned();
        if e.path().is_dir() {
            if recurse {
                glob(&format!("{path}/{head}*{tail}"), true, out);
            }
        } else if path.ends_with(tail) && e.file_name().to_string_lossy().starts_with(head) {
            out.insert(path);
        }
    }
}

/// `tests` and `examples` are where the designs are found.
pub fn read(text: &str, tests: &str, examples: &str) -> Vec<Test> {
    let mut vars = Variables::new();
    let fixed = [("CCSD", tests.to_string()), ("CCBD", tests.to_string()), ("EXAMPLES_DIR", examples.to_string())];
    let names = fixed.each_ref().map(|f| f.0);
    vars.extend(fixed.map(|(k, v)| (k.to_string(), vec![v])));
    let mut out = Vec::new();
    let mut bugs = Vec::new();
    let mut in_function = false;
    // Nested conditions in a part that is only for builds without Manifold.
    let mut skipped = 0;
    // Loops become a list of their commands for each value.
    let mut todo: VecDeque<_> = commands(text).into();
    while let Some((name, raw)) = todo.pop_front() {
        match name.as_str() {
            "function" | "macro" => in_function = true,
            "endfunction" | "endmacro" => in_function = false,
            _ if in_function => {}
            "if" if skipped > 0 || raw.iter().map(|a| a.0.as_str()).eq(["NOT", "ENABLE_MANIFOLD"]) => skipped += 1,
            "endif" if skipped > 0 => skipped -= 1,
            _ if skipped > 0 => {}
            "foreach" => {
                let Some(end) = todo.iter().position(|c| c.0 == "endforeach") else { break };
                let body: Vec<_> = todo.drain(..=end).take(end).collect();
                let values = expand(&raw, &vars);
                let Some((variable, values)) = values.split_first() else { continue };
                for v in values.iter().rev() {
                    body.iter().rev().for_each(|c| todo.push_front(c.clone()));
                    todo.push_front(("set".into(), vec![(variable.clone(), true), (v.clone(), true)]));
                }
            }
            "set_test_config" | "remove_test_config" => {
                let words = expand(&raw, &vars);
                let [config, _files, words @ ..] = words.as_slice() else { continue };
                if config == "Bugs" {
                    let mut parts = words.split(|w| w == "PREFIXES");
                    let files = parts.next().unwrap_or_default();
                    let prefixes = parts.next().unwrap_or_default();
                    let named = |f: &String| prefixes.iter().map(|p| format!("{p}_{}", design(f))).collect();
                    let names: Vec<String> =
                        if prefixes.is_empty() { files.to_vec() } else { files.iter().flat_map(|f| -> Vec<String> { named(f) }).collect() };
                    if name == "set_test_config" {
                        bugs.extend(names);
                    } else {
                        bugs.retain(|b| !names.contains(b));
                    }
                }
            }
            "disable_tests_safe" => {
                let names = expand(&raw, &vars);
                out.iter_mut().filter(|t: &&mut Test| names.contains(&t.name())).for_each(|t| t.disabled = true);
            }
            "set" => {
                let mut a = expand(&raw, &vars);
                if !a.is_empty() && !names.contains(&a[0].as_str()) {
                    vars.insert(a.remove(0), a);
                }
            }
            "list" => {
                let a = expand(&raw, &vars);
                if let [action, name, items @ ..] = a.as_slice() {
                    let list = vars.entry(name.clone()).or_default();
                    match action.as_str() {
                        "APPEND" => list.extend(items.iter().cloned()),
                        "REMOVE_ITEM" => list.retain(|i| !items.contains(i)),
                        _ => {}
                    }
                }
            }
            "file" => {
                let a = expand(&raw, &vars);
                if let [action, name, patterns @ ..] = a.as_slice() {
                    if action.starts_with("GLOB") {
                        let mut found = BTreeSet::new();
                        patterns.iter().for_each(|p| glob(p, action == "GLOB_RECURSE", &mut found));
                        vars.insert(name.clone(), found.into_iter().collect());
                    }
                }
            }
            "add_cmdline_test" | "add_failing_test" => {
                let flat = vars.get("ALL_2D_FILES").map_or(&[][..], |v| v);
                test(&expand(&raw, &vars), name == "add_failing_test", flat, &mut out)
            }
            _ => {}
        }
    }
    out.iter_mut().for_each(|t| t.bug = bugs.contains(&t.name()));
    out
}

/// The designs in `flat` are shown from above.
fn test(words: &[String], fails: bool, flat: &[String], out: &mut Vec<Test>) {
    let Some((suite, words)) = words.split_first() else { return };
    let mut section = Section::None;
    let (mut suffix, mut dir, mut stdin, mut script) = (String::new(), suite.clone(), false, false);
    let (mut files, mut args) = (Vec::new(), Vec::new());
    for w in words {
        section = match w.as_str() {
            "OPENSCAD" | "EXPERIMENTAL" => Section::None,
            "STDIO" => {
                stdin = true;
                Section::None
            }
            // How blurred the original compares images.
            "KERNEL" => Section::None,
            "SCRIPT" => Section::Script,
            "SUFFIX" => Section::Suffix,
            "EXPECTEDDIR" => Section::ExpectedDir,
            "FILES" => Section::Files,
            "ARGS" => Section::Args,
            _ => {
                match section {
                    Section::Suffix => suffix = w.clone(),
                    Section::ExpectedDir => dir = w.clone(),
                    Section::Files => files.push(w.clone()),
                    Section::Args if !w.starts_with("--retval") => args.push(w.clone()),
                    Section::Script => script = true,
                    _ => {}
                }
                section
            }
        };
    }
    let mut through = None;
    if script {
        // Of the scripts, only the one for exporting and importing again is known.
        let Some(format) = args.iter().find_map(|a| a.strip_prefix("--format=")) else { return };
        through = Some(format.to_lowercase());
        args.retain(|a| !a.starts_with("--format=") && !a.starts_with("--openscad="));
    }
    for input in files {
        let mut args = args.clone();
        if !fails && flat.contains(&input) {
            let camera = ["--camera=0,0,100,0,0,0", "--viewall", "--autocenter", "--projection=ortho"];
            args.splice(0..0, camera.map(String::from));
        }
        let (suite, suffix, expected_dir) = (suite.clone(), suffix.clone(), dir.clone());
        out.push(Test { suite, suffix, expected_dir, input, args, stdin, through: through.clone(), fails, disabled: false, bug: false });
    }
}
