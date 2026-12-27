//! Finds the files that come with the program and those of the user.

use cygnus_core::fileutils;
use std::cell::RefCell;

thread_local!(static FOLDER: RefCell<Option<String>> = const { RefCell::new(None) });

/// The folder with fonts, examples, colours and so on.
pub fn folder() -> Option<String> {
    FOLDER.with(|f| {
        let mut f = f.borrow_mut();
        if f.is_none() {
            *f = fileutils::resource_dir();
        }
        f.clone()
    })
}

/// Where the user can add colours and templates.
pub fn user_folder() -> String {
    let home = std::env::var("HOME").unwrap_or_default();
    format!("{home}/Library/Application Support/OpenSCAD")
}

/// Both of them.
pub fn folders() -> Vec<String> {
    folder().into_iter().chain([user_folder()]).collect()
}

/// The place of a file that may not exist yet, without links on the way.
fn real(path: &str) -> String {
    let p = std::path::Path::new(path);
    let folder = || Some(p.parent()?.canonicalize().ok()?.join(p.file_name()?));
    p.canonicalize().ok().or_else(folder).unwrap_or_else(|| p.into()).to_string_lossy().into_owned()
}

/// Whether a design belongs to a program and not to the user: it is one of the
/// examples, or it is inside an application, where any change would break the
/// signature. Such files are only read.
pub fn is_ours(path: &str) -> bool {
    let path = real(path);
    path.to_lowercase().contains(".app/contents/") || folder().is_some_and(|f| path.starts_with(&format!("{f}/examples/")))
}

/// A file such as an icon. In the project these have a folder of their own.
pub fn find(name: &str) -> Option<String> {
    let folder = folder()?;
    let places = [format!("{folder}/{name}"), format!("{folder}/resources/{name}")];
    places.into_iter().find(|p| std::path::Path::new(p).exists())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_of_programs_are_only_read() {
        assert!(is_ours("/Applications/Any.app/Contents/Resources/examples/a.scad"));
        assert!(is_ours("/applications/any.APP/contents/a.scad"));
        assert!(!is_ours("/Users/me/Documents/a.scad"));
        assert!(!is_ours("/Users/me/my.app.scad") && !is_ours(""));
        // A link does not hide where it leads.
        let folder = std::env::temp_dir().join(format!("cygnus-ours-{}", std::process::id()));
        let inside = folder.join("X.app/Contents/Resources");
        std::fs::create_dir_all(&inside).unwrap();
        std::os::unix::fs::symlink(&inside, folder.join("link")).unwrap();
        assert!(is_ours(&folder.join("link/new.scad").to_string_lossy()));
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
