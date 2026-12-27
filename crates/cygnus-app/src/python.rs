//! Which files in Python may run, and with which virtual environment.

use crate::document::Document;
use crate::window::Window;
use crate::{settings, ui};
use cygnus_core::diag::Group;
use cygnus_geometry::python;
use std::cell::Cell;
use std::ffi::c_void;
use std::rc::Rc;

const TRUSTED: &str = "python_hash";
const FAILED: &str = "Virtual environment creation failed.";

thread_local!(static TRUST_ALL: Cell<bool> = const { Cell::new(false) });

pub fn enabled() -> bool {
    settings::list("features").iter().any(|f| f == "python-engine")
}

extern "C" {
    fn CC_SHA256(data: *const c_void, length: u32, out: *mut u8) -> *mut u8;
}

fn hash(text: &str) -> String {
    let mut out = [0u8; 32];
    // SAFETY: the length is that of the text, and the result has 32 bytes.
    unsafe { CC_SHA256(text.as_ptr().cast(), text.len() as u32, out.as_mut_ptr()) };
    out.iter().map(|b| format!("{b:02x}")).collect()
}

/// Paths and hashes, one on each line.
fn known() -> Vec<(String, String)> {
    let lines = settings::list(TRUSTED);
    lines.iter().filter_map(|l| l.split_once(' ')).map(|(h, p)| (p.into(), h.into())).collect()
}

/// Remembers a file for as long as its text stays the same.
pub fn trust(path: &str, text: &str) {
    let mut all = known();
    all.retain(|k| k.0 != path);
    all.push((path.into(), hash(text)));
    let lines: Vec<String> = all.iter().map(|(p, h)| format!("{h} {p}")).collect();
    settings::set(TRUSTED, &lines.join("\n"));
}

pub fn revoke() {
    TRUST_ALL.set(false);
    settings::remove(TRUSTED);
}

/// Asks about a file that is not known. The original runs files that begin with
/// `from openscad import` without a question, but anybody can write that.
pub fn may_run(d: &Rc<Document>) -> bool {
    if !enabled() {
        return false;
    }
    let (path, text) = (d.path(), d.code.contents());
    if TRUST_ALL.get() || text.len() <= 1 {
        return true;
    }
    if let Some(answer) = d.trusted.get() {
        return answer;
    }
    let mut trusted = known().contains(&(path.clone(), hash(&text)));
    if !trusted {
        // Not asked again while the question is open.
        d.trusted.set(Some(false));
        let question = format!("Python files can potentially contain harmful stuff.\nDo you trust this file ?\n\n{path}");
        // The safe answer is the one that the return key gives.
        match ui::ask("Application", &question, &["No", "Yes", "Yes to All"], true) {
            1 => trusted = true,
            2 => {
                TRUST_ALL.set(true);
                trusted = true;
            }
            _ => {}
        }
        if trusted && d.path() == path && !d.is_modified() {
            trust(&path, &text);
        }
    }
    d.trusted.set(Some(trusted));
    trusted
}

fn folder() -> Option<String> {
    ui::open_panel(true, false).into_iter().next()
}

pub fn select_environment(_: &Window) {
    let title = "Select Virtual Environment";
    let Some(path) = folder() else { return };
    if std::path::Path::new(&path).join("pyvenv.cfg").is_file() {
        settings::set("python/virtual-env", &path);
        ui::ask(title, "Virtual environment selected.", &["OK"], false);
    } else {
        ui::ask(title, "This folder is not a virtual environment.", &["OK"], true);
    }
}

pub fn create_environment(w: &Window) {
    let title = "Create Virtual Environment";
    let Some(path) = folder() else { return };
    // The Finder leaves its notes in folders that look empty.
    let used = |e: std::io::Result<std::fs::DirEntry>| e.map_or(true, |e| e.file_name() != ".DS_Store");
    let problem = match std::fs::read_dir(&path) {
        Err(_) => Some("Directory does not exist. Can't create virtual environment."),
        Ok(mut entries) => entries.any(used).then_some("Directory is not empty. Can't create virtual environment."),
    };
    if let Some(p) = problem {
        ui::ask(title, p, &["OK"], true);
        return;
    }
    w.log(Group::None, &format!("Creating Python virtual environment in '{path}'..."));
    let me = w.weak();
    let work = {
        let path = path.clone();
        move || python::find("").and_then(|p| python::create_environment(&p, &path))
    };
    ui::background(work, move |result| {
        let say = |group, text: &str| {
            if let Some(w) = me.upgrade() {
                w.log(group, text);
            }
        };
        match result {
            Ok(()) => {
                settings::set("python/virtual-env", &path);
                say(Group::None, "Python virtual environment creation successful.");
                ui::ask(title, "Virtual environment created.", &["OK"], false);
            }
            Err(e) => {
                say(Group::Error, &format!("Python virtual environment creation failed. {}", e.trim()));
                ui::ask(title, FAILED, &["OK"], true);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn hashes() {
        assert_eq!(super::hash("abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }
}
