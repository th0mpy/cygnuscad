//! Message log: formatting, repeat suppression and `--hardwarnings`.

use crate::location::Location;
use std::cell::RefCell;
use std::collections::{HashSet, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    None,
    Error,
    Warning,
    /// Carries HTML links. Shown in the GUI only.
    HtmlLink,
    UiWarning,
    FontWarning,
    ExportWarning,
    ExportError,
    UiError,
    ParserError,
    Trace,
    Deprecated,
    Echo,
}

impl Group {
    pub fn name(self) -> &'static str {
        match self {
            Group::None | Group::Warning | Group::HtmlLink | Group::UiWarning => "WARNING",
            Group::Error | Group::UiError => "ERROR",
            Group::FontWarning => "FONT-WARNING",
            Group::ExportWarning => "EXPORT-WARNING",
            Group::ExportError => "EXPORT-ERROR",
            Group::ParserError => "PARSER-ERROR",
            Group::Trace => "TRACE",
            Group::Deprecated => "DEPRECATED",
            Group::Echo => "ECHO",
        }
    }
}

/// Text is kept as bytes because OpenSCAD strings need not be valid UTF-8.
#[derive(Clone, Debug)]
pub struct Message {
    pub msg: Vec<u8>,
    pub loc: Location,
    pub doc_path: String,
    pub group: Group,
}

impl Message {
    pub fn text(&self) -> Vec<u8> {
        let mut out = Vec::new();
        if !matches!(self.group, Group::None | Group::HtmlLink) {
            out.extend_from_slice(self.group.name().as_bytes());
            out.extend_from_slice(b": ");
        }
        out.extend_from_slice(&self.msg);
        if !self.loc.is_none() {
            out.push(b' ');
            out.extend_from_slice(self.loc.to_relative_string(&self.doc_path).as_bytes());
        }
        out
    }
}

/// Raised by a warning when `--hardwarnings` is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HardWarning;

pub type Sink = Box<dyn FnMut(&Message)>;

pub struct Settings {
    pub quiet: bool,
    pub hard_warnings: bool,
    pub trace_depth: i32,
    pub trace_usermodule_parameters: bool,
    pub parameter_check: bool,
    pub range_check: bool,
}

struct Logger {
    settings: Settings,
    sink: Option<Sink>,
    recent: VecDeque<Vec<u8>>,
    deprecations: HashSet<Vec<u8>>,
}

const REPEAT_LIMIT: usize = 5;

thread_local! {
    static LOGGER: RefCell<Logger> = RefCell::new(Logger {
        settings: Settings {
            quiet: false,
            hard_warnings: false,
            trace_depth: 12,
            trace_usermodule_parameters: true,
            parameter_check: true,
            range_check: false,
        },
        sink: None,
        recent: VecDeque::new(),
        deprecations: HashSet::new(),
    });
}

pub fn with_settings<R>(f: impl FnOnce(&mut Settings) -> R) -> R {
    LOGGER.with(|l| f(&mut l.borrow_mut().settings))
}

/// Without a sink, messages go to standard error.
pub fn set_sink(sink: Option<Sink>) -> Option<Sink> {
    LOGGER.with(|l| std::mem::replace(&mut l.borrow_mut().sink, sink))
}

pub fn reset_suppressed() {
    LOGGER.with(|l| {
        let mut l = l.borrow_mut();
        l.recent.clear();
        l.deprecations.clear();
    });
}

pub fn log(group: Group, loc: &Location, doc_path: &str, msg: Vec<u8>) -> Result<(), HardWarning> {
    let m = Message { msg, loc: loc.clone(), doc_path: doc_path.to_string(), group };
    let hard = LOGGER.with(|l| {
        let mut l = l.borrow_mut();
        if group == Group::Deprecated {
            let mut key = m.msg.clone();
            key.extend_from_slice(loc.to_relative_string(doc_path).as_bytes());
            if !l.deprecations.insert(key) {
                return false;
            }
        }
        if m.msg.is_empty() && group != Group::Echo {
            return false;
        }
        if matches!(group, Group::Warning | Group::Error | Group::Trace) {
            let text = m.text();
            if l.recent.len() == REPEAT_LIMIT && l.recent.iter().all(|r| *r == text) {
                return false;
            }
            if l.recent.len() == REPEAT_LIMIT {
                l.recent.pop_front();
            }
            l.recent.push_back(text);
        }
        if !l.settings.quiet || group == Group::Error {
            match l.sink.as_mut() {
                Some(sink) => sink(&m),
                None if group != Group::HtmlLink => {
                    use std::io::Write;
                    let mut text = m.text();
                    text.push(b'\n');
                    // Nothing useful can be done if standard error is closed.
                    let _ = std::io::stderr().write_all(&text);
                }
                None => {}
            }
        }
        l.settings.hard_warnings && group == Group::Warning
    });
    if hard { Err(HardWarning) } else { Ok(()) }
}

/// Logs without a source location.
pub fn log_plain(group: Group, msg: Vec<u8>) -> Result<(), HardWarning> {
    log(group, &Location::none(), "", msg)
}

/// Anything that can be written into a message or an output file.
pub trait Put {
    fn put(&self, out: &mut Vec<u8>);
}

impl<T: Put + ?Sized> Put for &T {
    fn put(&self, out: &mut Vec<u8>) {
        (**self).put(out)
    }
}
impl<T: Put + ?Sized> Put for std::rc::Rc<T> {
    fn put(&self, out: &mut Vec<u8>) {
        (**self).put(out)
    }
}
impl Put for str {
    fn put(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(self.as_bytes())
    }
}
impl Put for String {
    fn put(&self, out: &mut Vec<u8>) {
        self.as_str().put(out)
    }
}
impl Put for [u8] {
    fn put(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(self)
    }
}
impl Put for Vec<u8> {
    fn put(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(self)
    }
}
macro_rules! put_int {
    ($($t:ty),*) => { $(impl Put for $t {
        fn put(&self, out: &mut Vec<u8>) { out.extend_from_slice(self.to_string().as_bytes()) }
    })* };
}
put_int!(i32, u32, i64, u64, usize);

/// Concatenates its arguments into a `Vec<u8>`.
#[macro_export]
macro_rules! cat {
    ($($part:expr),* $(,)?) => {{
        let mut out: Vec<u8> = Vec::new();
        $( $crate::diag::Put::put(&$part, &mut out); )*
        out
    }};
}
