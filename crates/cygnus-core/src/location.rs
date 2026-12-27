//! Source positions attached to every syntax tree node.

use crate::fileutils;
use std::rc::Rc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Location {
    pub first_line: i32,
    pub first_col: i32,
    pub last_line: i32,
    pub last_col: i32,
    /// Absolute path of the file, or empty when the text has no file.
    pub path: Rc<str>,
}

impl Location {
    pub fn new(first_line: i32, first_col: i32, last_line: i32, last_col: i32, path: Rc<str>) -> Self {
        Location { first_line, first_col, last_line, last_col, path }
    }

    pub fn none() -> Self {
        thread_local!(static EMPTY: Rc<str> = Rc::from(""));
        Location::new(0, 0, 0, 0, EMPTY.with(Rc::clone))
    }

    pub fn is_none(&self) -> bool {
        self.first_line == 0
            && self.first_col == 0
            && self.last_line == 0
            && self.last_col == 0
            && self.path.is_empty()
    }

    /// The "in file X, line N" suffix used in messages.
    pub fn to_relative_string(&self, doc_path: &str) -> String {
        if self.is_none() {
            "location unknown".into()
        } else if self.path.is_empty() {
            format!("on line {}", self.first_line)
        } else {
            format!("in file {}, line {}", fileutils::uncomplete(&self.path, doc_path), self.first_line)
        }
    }
}
