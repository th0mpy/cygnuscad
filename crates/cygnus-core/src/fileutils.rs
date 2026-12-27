//! Path handling and the library search path.

use std::cell::RefCell;
use std::path::{Component, Path, PathBuf};

thread_local! {
    static LIBRARY_PATH: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn text(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

pub fn absolute(p: &str) -> String {
    if p.starts_with('/') {
        return p.to_string();
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    format!("{}/{}", text(&cwd).trim_end_matches('/'), p)
}

pub fn join(dir: &str, name: &str) -> String {
    text(&Path::new(dir).join(name))
}

pub fn parent(p: &str) -> String {
    match p.rfind('/') {
        Some(0) => "/".into(),
        Some(i) => p[..i].trim_end_matches('/').into(),
        None => String::new(),
    }
}

pub fn file_name(p: &str) -> String {
    p.rsplit('/').next().unwrap_or_default().into()
}

pub fn extension(p: &str) -> String {
    Path::new(p).extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default()
}

fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if matches!(out.components().next_back(), Some(Component::Normal(_))) => {
                out.pop();
            }
            Component::ParentDir if out.has_root() => {}
            c => out.push(c),
        }
    }
    out
}

/// Resolves symbolic links in the part of the path that exists.
fn weakly_canonical(p: &str) -> PathBuf {
    let p = PathBuf::from(absolute(p));
    for base in p.ancestors() {
        if let Ok(real) = base.canonicalize() {
            let rest = p.strip_prefix(base).unwrap_or(Path::new(""));
            return normalize(&real.join(rest));
        }
    }
    normalize(&p)
}

/// The path relative to `base`, or to the working directory if `base` is empty.
pub fn uncomplete(p: &str, base: &str) -> String {
    if p.is_empty() {
        return String::new();
    }
    let path = weakly_canonical(p);
    let base = weakly_canonical(if base.is_empty() { "." } else { base });
    let a: Vec<_> = path.components().collect();
    let b: Vec<_> = base.components().collect();
    let common = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let mut out = PathBuf::new();
    for _ in common..b.len() {
        out.push("..");
    }
    out.extend(&a[common..]);
    if out.as_os_str().is_empty() { ".".into() } else { text(&out) }
}

pub fn set_library_path(dirs: Vec<String>) {
    LIBRARY_PATH.with(|l| *l.borrow_mut() = dirs);
}

pub fn library_path() -> Vec<String> {
    LIBRARY_PATH.with(|l| l.borrow().clone())
}

/// Where the fonts and libraries that come with OpenSCAD are: in the
/// application, an installation, or the project while it is being developed.
pub fn resource_dir() -> Option<String> {
    let program = std::env::current_exe().ok()?.canonicalize().ok()?;
    let folder = program.parent()?;
    let candidates = ["../Resources", "../share/openscad", "../.."].iter().map(|c| folder.join(c));
    let found = candidates.filter(|c| c.join("fonts").is_dir()).find_map(|c| c.canonicalize().ok())?;
    Some(found.to_string_lossy().into_owned())
}

/// `OPENSCADPATH`, then the user's library folder, then the bundled libraries.
pub fn default_library_path(resources: Option<&str>) -> Vec<String> {
    let mut dirs = Vec::new();
    if let Ok(paths) = std::env::var("OPENSCADPATH") {
        dirs.extend(paths.split(':').map(|p| if p.is_empty() { absolute(".") } else { absolute(p) }));
    }
    dirs.push(user_library_path());
    if let Some(r) = resources {
        dirs.push(join(r, "libraries"));
    }
    dirs
}

/// Where the user keeps libraries, whether or not the folder exists.
pub fn user_library_path() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    let documents = if cfg!(target_os = "macos") {
        join(&home, "Documents")
    } else {
        std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| join(&home, ".local/share"))
    };
    match Path::new(&documents).canonicalize() {
        Ok(d) => text(&d.join("OpenSCAD/libraries")),
        Err(_) => String::new(),
    }
}

thread_local!(static MAKE: RefCell<Option<String>> = const { RefCell::new(None) });

/// Sets a command that can create files which are missing.
/// Where the program with this identifier listens for assistants. System calls take no more than
/// 103 bytes for such a path, so its names are short.
pub fn assistant_socket(id: &str) -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_default();
    Path::new(&home).join("Library/Caches").join(id).join("ai/link")
}

pub fn set_make_command(command: Option<String>) {
    MAKE.with(|m| *m.borrow_mut() = command);
}

/// Runs the command from the command line for a file that does not exist.
pub fn make_missing(path: &str) {
    let Some(make) = MAKE.with(|m| m.borrow().clone()) else { return };
    if path.is_empty() || Path::new(path).exists() {
        return;
    }
    let command = format!("{make} '{}'", path.replace('\'', r"'\''"));
    match std::process::Command::new("/bin/sh").args(["-c", &command]).status() {
        Err(e) => eprintln!("ERROR: system(make_cmd) failed: {e}"),
        Ok(s) if s.success() => {}
        Ok(s) => match s.code() {
            Some(code) => eprintln!("ERROR: {command}: Exit status {code}"),
            None => eprintln!("ERROR: {command}: Process terminated abnormally!"),
        },
    }
}

/// Where a data file named in the source file `source` is.
pub fn lookup(name: &str, source: &str) -> String {
    let dir = parent(source);
    if name.is_empty() || name.starts_with('/') {
        name.into()
    } else if dir.is_empty() {
        String::new()
    } else {
        join(&dir, name)
    }
}

fn usable(p: &str, open_files: &[String]) -> bool {
    Path::new(p).is_file_like() && !open_files.iter().any(|f| f == p)
}

trait FileLike {
    fn is_file_like(&self) -> bool;
}

impl FileLike for Path {
    /// Anything that exists and is not a directory, such as a pipe.
    fn is_file_like(&self) -> bool {
        self.metadata().is_ok_and(|m| !m.is_dir())
    }
}

/// Finds a file named in the source, next to it or on the library path. Files
/// already open are refused so that includes cannot be circular.
pub fn find_valid_path(source_dir: &str, local: &str, open_files: &[String]) -> Option<String> {
    let canonical = |p: &str| Path::new(p).canonicalize().map(|p| text(&p));
    if local.starts_with('/') {
        return if usable(local, open_files) { canonical(local).ok() } else { None };
    }
    let near = join(source_dir, local);
    let near = canonical(&near).unwrap_or(near);
    if near.contains('/') && usable(&near, open_files) {
        return Some(near);
    }
    let found = library_path().into_iter().map(|d| join(&d, local)).find(|p| Path::new(p).is_file_like())?;
    usable(&found, open_files).then_some(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_paths() {
        assert_eq!(uncomplete("/nowhere/a/b.scad", "/nowhere/a"), "b.scad");
        assert_eq!(uncomplete("/nowhere/a/b.scad", "/nowhere/c/d"), "../../a/b.scad");
        assert_eq!(uncomplete("", "/nowhere"), "");
        assert_eq!(parent("/a/b"), "/a");
        assert_eq!(parent("/a"), "/");
    }
}
