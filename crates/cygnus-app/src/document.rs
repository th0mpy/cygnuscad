//! A design that is open in a tab.

use crate::customizer::{sets_file, Parameters};
use crate::editor::CodeView;
use crate::i18n::tr;
use crate::shown::Shown;
use crate::{python, resources};
use objc2::rc::Retained;
use objc2_app_kit::NSScrollView;
use cygnus_core::camera::Camera;
use cygnus_geometry::python::is_python;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::SystemTime;

/// How a file looked on the disk, to notice changes.
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &str) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

pub struct Document {
    pub code: Retained<CodeView>,
    pub scroll: Retained<NSScrollView>,
    /// Empty for a new one.
    path: RefCell<String>,
    /// An example. What is made of it becomes a file of the user's.
    lesson: Cell<bool>,
    /// What is in the file.
    saved: RefCell<String>,
    pub parameters: Rc<RefCell<Parameters>>,
    /// The files the design reads.
    files: RefCell<Vec<(String, Stamp)>>,
    /// The view has been turned to it once.
    pub framed: Cell<bool>,
    /// From where it was seen before the view showed another design.
    pub camera: RefCell<Option<Camera>>,
    pub shown: Shown,
    backup: RefCell<Option<String>>,
    /// Previews take too long to follow every change.
    pub slow: Cell<bool>,
    /// How many seconds the last preview took.
    pub cost: Cell<f64>,
    modified: Cell<bool>,
    /// The answer to whether this Python file may run, for as long as only the
    /// user changes it.
    pub trusted: Cell<Option<bool>>,
}

impl Document {
    pub fn new(folders: Vec<String>) -> Rc<Document> {
        let (code, scroll) = CodeView::create(folders);
        Rc::new(Document {
            code,
            scroll,
            path: RefCell::default(),
            lesson: Cell::new(false),
            saved: RefCell::default(),
            parameters: Rc::default(),
            files: RefCell::default(),
            framed: Cell::new(false),
            camera: RefCell::default(),
            shown: Shown::default(),
            backup: RefCell::default(),
            slow: Cell::new(false),
            cost: Cell::new(0.0),
            modified: Cell::new(false),
            trusted: Cell::new(None),
        })
    }

    pub fn path(&self) -> String {
        self.path.borrow().clone()
    }

    pub fn name(&self) -> String {
        let path = self.path.borrow();
        if path.is_empty() { tr("Untitled.scad") } else { path.rsplit('/').next().unwrap_or("").into() }
    }

    /// The file belongs to the program, so it cannot be saved where it is.
    pub fn is_lesson(&self) -> bool {
        self.lesson.get()
    }

    /// Reads the file again, or another one.
    pub fn read(&self, path: &str) -> std::io::Result<()> {
        let bytes = std::fs::read(path)?;
        let text = String::from_utf8_lossy(&bytes).into_owned();
        let same = *self.path.borrow() == path;
        if !same {
            self.framed.set(false);
        }
        if !same || text != self.code.contents() {
            self.trusted.set(None);
        }
        *self.path.borrow_mut() = path.into();
        self.lesson.set(resources::is_ours(path));
        self.code.quietly(|| self.code.set_contents(&text, !same));
        *self.saved.borrow_mut() = text;
        if same {
            let current = self.parameters.borrow().current;
            let fields = std::mem::take(&mut self.parameters.borrow_mut().fields);
            let mut p = self.parameters.borrow_mut();
            p.load(path);
            p.fields = fields;
            p.current = current.filter(|c| *c < p.sets.len());
        } else {
            self.parameters.borrow_mut().load(path);
        }
        self.watch(vec![path.into()]);
        self.check_modified();
        Ok(())
    }

    /// Writes the design and its parameter sets.
    pub fn write(&self, path: &str) -> std::io::Result<()> {
        if resources::is_ours(path) {
            return Err(std::io::Error::other(tr("This folder belongs to a program.")));
        }
        let text = self.code.contents();
        // Written next to the old file first, so that a full disk does no harm.
        let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.into());
        let part = target.with_extension("scad~part");
        std::fs::write(&part, &text)?;
        if let Ok(m) = std::fs::metadata(&target) {
            std::fs::set_permissions(&part, m.permissions())?;
        }
        std::fs::rename(&part, &target).inspect_err(|_| {
            let _ = std::fs::remove_file(&part);
        })?;
        if self.trusted.get() == Some(true) && is_python(path) {
            python::trust(path, &text);
        }
        *self.path.borrow_mut() = path.into();
        self.lesson.set(false);
        *self.saved.borrow_mut() = text;
        self.parameters.borrow_mut().save(path, true)?;
        self.parameters.borrow_mut().remember(true);
        self.remove_backup();
        self.check_modified();
        Ok(())
    }

    /// Compares the text with the file. True if that is news.
    pub fn check_modified(&self) -> bool {
        let now = *self.saved.borrow() != self.code.contents() || self.parameters.borrow().modified;
        self.modified.replace(now) != now
    }

    pub fn is_modified(&self) -> bool {
        self.modified.get()
    }

    /// Nothing would be lost by opening another file in its place.
    pub fn is_untouched(&self) -> bool {
        self.path.borrow().is_empty() && self.code.contents().is_empty()
    }

    /// Remembers how the files look now.
    pub fn watch(&self, mut files: Vec<String>) {
        files.retain(|f| !f.is_empty());
        files.sort();
        files.dedup();
        *self.files.borrow_mut() = files.into_iter().map(|f| (stamp(&f), f)).map(|(s, f)| (f, s)).collect();
    }

    /// Copies what a design reads beside itself to a new folder, such as
    /// drawings. What is there already stays. Returns the names of the copies.
    pub fn bring_files(&self, design: &str, to: &str) -> std::io::Result<Vec<String>> {
        let from = design.rsplit_once('/').map_or("", |d| d.0);
        let files = self.files.borrow();
        let near = files.iter().filter(|f| f.0 != design).filter_map(|f| f.0.strip_prefix(from)?.strip_prefix('/'));
        let mut out = Vec::new();
        for name in near {
            let target = std::path::Path::new(to).join(name);
            if !target.exists() {
                std::fs::create_dir_all(target.parent().unwrap_or(&target))?;
                std::fs::copy(format!("{from}/{name}"), &target)?;
                out.push(name.to_string());
            }
        }
        Ok(out)
    }

    /// The files that are different from how they were.
    pub fn changed_files(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (path, old) in self.files.borrow_mut().iter_mut() {
            let new = stamp(path);
            // A file that is gone may just be in the middle of being written.
            if new != *old && new.is_some() {
                *old = new;
                out.push(path.clone());
            }
        }
        out
    }

    /// True if the file has another text than the one that was read.
    pub fn differs_on_disk(&self) -> bool {
        std::fs::read(&*self.path.borrow()).is_ok_and(|b| String::from_utf8_lossy(&b) != *self.saved.borrow())
    }

    /// Keeps a copy of unsaved text. Returns its name the first time.
    pub fn save_backup(&self, folder: &str) -> std::io::Result<Option<String>> {
        if !self.is_modified() {
            return Ok(None);
        }
        let known = self.backup.borrow().clone();
        let path = match &known {
            Some(p) => p.clone(),
            None => {
                std::fs::create_dir_all(folder)?;
                let name = self.name();
                let suffix = if is_python(&name) { ".py" } else { ".scad" };
                let base = if self.path.borrow().is_empty() { "unsaved" } else { name.strip_suffix(suffix).unwrap_or(&name) };
                let free = |i: &u32| format!("{folder}/{base}-backup-{}-{i}{suffix}", std::process::id());
                (1u32..).map(|i| free(&i)).find(|p| !std::path::Path::new(p).exists()).unwrap_or_default()
            }
        };
        std::fs::write(&path, self.code.contents())?;
        *self.backup.borrow_mut() = Some(path.clone());
        Ok(known.is_none().then_some(path))
    }

    pub fn remove_backup(&self) {
        if let Some(p) = self.backup.take() {
            // It was made here, so nobody else misses it.
            let _ = std::fs::remove_file(&p);
            let _ = std::fs::remove_file(sets_file(&p));
        }
    }
}
