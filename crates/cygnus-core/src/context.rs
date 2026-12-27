//! Variable scopes and the state of one evaluation.

use crate::ast::{Scope, SourceFile, UserFunction, UserModule};
use crate::diag::{self, Group, HardWarning, Message};
use crate::hash::{NameMap, NameSet};
use crate::location::Location;
use crate::value::{Function, Value};
use crate::{builtins, cat, customizer, modules, parser, Name};
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::ops::Deref;
use std::rc::{Rc, Weak};

pub type CtxRef = Rc<Context>;

/// Why evaluation stopped early. Collects the trace on its way up and prints
/// the part that was held back when it is dropped.
pub struct Stop(Box<Trace>);

struct Trace {
    hard: bool,
    depth: i64,
    /// The outermost frames, at most `limit` of them.
    tail: VecDeque<Message>,
    limit: usize,
}

impl Stop {
    fn with(hard: bool) -> Self {
        let limit = diag::with_settings(|s| s.trace_depth).max(0);
        Stop(Box::new(Trace { hard, depth: limit as i64, tail: VecDeque::new(), limit: limit as usize }))
    }

    pub fn new() -> Self {
        Stop::with(false)
    }

    /// True if a warning caused it, which ends the whole run.
    pub fn is_hard(&self) -> bool {
        self.0.hard
    }

    pub fn log(&mut self, loc: &Location, doc_path: &str, msg: Vec<u8>) {
        let t = &mut self.0;
        if t.depth > 0 {
            // Only warnings can fail.
            let _ = diag::log(Group::Trace, loc, doc_path, msg);
        } else if t.limit > 0 {
            if t.tail.len() == t.limit {
                t.tail.pop_front();
            }
            let doc_path = doc_path.to_string();
            t.tail.push_back(Message { msg, loc: loc.clone(), doc_path, group: Group::Trace });
        }
    }

    pub fn frame_done(&mut self) {
        self.0.depth -= 1;
    }
}

impl Default for Stop {
    fn default() -> Self {
        Stop::new()
    }
}

impl From<HardWarning> for Stop {
    fn from(_: HardWarning) -> Self {
        Stop::with(true)
    }
}

impl Drop for Trace {
    fn drop(&mut self) {
        let skipped = -(self.depth + self.tail.len() as i64);
        if skipped > 0 {
            let _ = diag::log_plain(Group::Trace, cat!("  *** Excluding ", skipped, " frames ***"));
        }
        for m in self.tail.drain(..) {
            let _ = diag::log(m.group, &m.loc, &m.doc_path, m.msg);
        }
    }
}

/// A scope of the syntax tree, kept alive by whatever contains it.
#[derive(Clone)]
pub enum ScopeRef {
    Scope(Rc<Scope>),
    Module(Rc<UserModule>),
    File(Rc<SourceFile>),
}

impl Deref for ScopeRef {
    type Target = Scope;
    fn deref(&self) -> &Scope {
        match self {
            ScopeRef::Scope(s) => s,
            ScopeRef::Module(m) => &m.body,
            ScopeRef::File(f) => &f.scope,
        }
    }
}

/// The child modules passed to a module, and where they were written.
#[derive(Clone)]
pub struct Children {
    pub scope: Rc<Scope>,
    pub ctx: CtxRef,
}

impl Children {
    pub fn len(&self) -> usize {
        self.scope.instantiations.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

pub enum Kind {
    Plain,
    Scope(ScopeRef),
    Module(ScopeRef, Children),
    File(Rc<SourceFile>),
    Builtin,
}

/// Variables of one scope. Most have only a few, so an index is only built
/// for the large ones.
#[derive(Default)]
struct Vars {
    items: Vec<(Name, Value)>,
    index: NameMap<Name, usize>,
}

const INDEX_FROM: usize = 16;

impl Vars {
    fn position(&self, name: &str) -> Option<usize> {
        if self.items.len() < INDEX_FROM {
            self.items.iter().position(|v| *v.0 == *name)
        } else {
            self.index.get(name).copied()
        }
    }

    fn set(&mut self, name: Name, value: Value) {
        if let Some(i) = self.position(&name) {
            self.items[i].1 = value;
            return;
        }
        self.items.push((name, value));
        let n = self.items.len();
        if n == INDEX_FROM {
            self.index = self.items.iter().enumerate().map(|(i, v)| (v.0.clone(), i)).collect();
        } else if n > INDEX_FROM {
            self.index.insert(self.items[n - 1].0.clone(), n - 1);
        }
    }
}

pub struct Context {
    parent: RefCell<Option<CtxRef>>,
    vars: RefCell<Vars>,
    has_special: Cell<bool>,
    captured: Cell<bool>,
    kind: Kind,
}

/// `$` variables follow the call stack rather than the source text.
pub fn is_special(name: &str) -> bool {
    name.starts_with('$') && name != "$children"
}

impl Context {
    pub fn new(parent: Option<CtxRef>, kind: Kind) -> CtxRef {
        Rc::new(Context {
            parent: RefCell::new(parent),
            vars: RefCell::default(),
            has_special: Cell::new(false),
            captured: Cell::new(false),
            kind,
        })
    }

    pub fn plain(parent: &CtxRef) -> CtxRef {
        Context::new(Some(parent.clone()), Kind::Plain)
    }

    pub fn parent(&self) -> Option<CtxRef> {
        self.parent.borrow().clone()
    }

    /// The context itself and those around it, innermost first.
    ///
    /// The caller must not change the parent of any of them while it walks.
    /// Only a C-style `for` does that, to a context it has just made.
    fn chain<'a>(self: &'a CtxRef) -> impl Iterator<Item = &'a CtxRef> {
        // SAFETY: each context keeps its parent alive, and nothing changes a
        // parent during the walk, see above.
        std::iter::successors(Some(self), |c| unsafe { &*c.parent.as_ptr() }.as_ref())
    }

    pub fn set_parent(&self, parent: &CtxRef) {
        *self.parent.borrow_mut() = Some(parent.clone());
    }

    pub fn set(&self, name: Name, value: Value) {
        if is_special(&name) {
            self.has_special.set(true);
        }
        self.vars.borrow_mut().set(name, value);
    }

    pub fn local(&self, name: &str) -> Option<Value> {
        let vars = self.vars.borrow();
        vars.position(name).map(|i| vars.items[i].1.clone())
    }

    pub fn has_local(&self, name: &str) -> bool {
        self.vars.borrow().position(name).is_some()
    }

    /// Copies the `$` variables set directly in another context.
    pub fn copy_special(&self, from: &Context) {
        if from.has_special.get() {
            for (n, v) in &from.vars.borrow().items {
                if is_special(n) {
                    self.set(n.clone(), v.clone());
                }
            }
        }
    }

    pub fn module_children(self: &CtxRef) -> Option<Children> {
        let mut c = self.clone();
        loop {
            if let Kind::Module(_, children) = &c.kind {
                return Some(children.clone());
            }
            c = c.parent()?;
        }
    }

    fn scope(&self) -> Option<&Scope> {
        match &self.kind {
            Kind::Scope(s) | Kind::Module(s, _) => Some(s),
            Kind::File(f) => Some(&f.scope),
            Kind::Plain | Kind::Builtin => None,
        }
    }
}

pub enum Callable {
    Builtin(&'static builtins::Builtin),
    User(CtxRef, Rc<UserFunction>),
    Value(Rc<Function>),
}

pub enum ModuleRef {
    Builtin(&'static modules::Builtin),
    User(CtxRef, Rc<UserModule>),
}

/// One evaluation of a design.
pub struct Session {
    /// Directory messages are relative to.
    pub doc_root: String,
    /// Appended to every library, as `-D` applies there too.
    pub commands: Vec<u8>,
    pub main_file: String,
    frames: RefCell<Vec<CtxRef>>,
    libraries: RefCell<NameMap<String, Option<Rc<SourceFile>>>>,
    /// Names of the user modules being instantiated.
    pub module_names: RefCell<Vec<Name>>,
    /// Contexts held by function values, which may in turn be stored in them.
    captured: RefCell<Vec<Weak<Context>>>,
    /// Files read while evaluating.
    pub dependencies: RefCell<Vec<String>>,
}

/// Keeps a context on the call stack.
pub struct Frame<'s> {
    session: &'s Session,
    pub ctx: CtxRef,
}

impl Drop for Frame<'_> {
    fn drop(&mut self) {
        self.session.frames.borrow_mut().pop();
    }
}

impl Frame<'_> {
    /// Takes the place of this frame. `newer` has to be the one right above.
    pub fn replace(&mut self, newer: Self) {
        self.ctx = newer.ctx.clone();
        drop(newer);
        *self.session.frames.borrow_mut().last_mut().expect("this frame is on the stack") = self.ctx.clone();
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        // Function values stored in the context they captured form a cycle.
        let vars: Vec<Vars> = self.captured.borrow_mut().drain(..)
            .filter_map(|c| c.upgrade())
            .map(|c| c.vars.take())
            .collect();
        drop(vars);
    }
}

impl Session {
    pub fn new(doc_root: String, main_file: String, commands: Vec<u8>) -> Self {
        Session {
            doc_root,
            commands,
            main_file,
            frames: RefCell::default(),
            libraries: RefCell::default(),
            module_names: RefCell::default(),
            captured: RefCell::default(),
            dependencies: RefCell::default(),
        }
    }

    pub fn log(&self, group: Group, loc: &Location, msg: Vec<u8>) -> Result<(), HardWarning> {
        diag::log(group, loc, &self.doc_root, msg)
    }

    pub fn warn(&self, loc: &Location, msg: Vec<u8>) -> Result<(), HardWarning> {
        self.log(Group::Warning, loc, msg)
    }

    /// Notes that a function value refers to the context.
    pub fn capture(&self, ctx: &CtxRef) {
        if ctx.captured.replace(true) {
            return;
        }
        let mut list = self.captured.borrow_mut();
        if list.len() == list.capacity() {
            list.retain(|c| c.strong_count() > 0);
        }
        list.push(Rc::downgrade(ctx));
    }

    pub fn enter(&self, ctx: CtxRef) -> Frame<'_> {
        self.frames.borrow_mut().push(ctx.clone());
        Frame { session: self, ctx }
    }

    /// Enters a context with a scope and evaluates the scope's assignments.
    pub fn enter_scope(&self, ctx: CtxRef) -> Result<Frame<'_>, Stop> {
        let frame = self.enter(ctx);
        let ctx = &frame.ctx;
        let assignments = ctx.scope().map_or(&[][..], |s| &s.assignments);
        for a in assignments {
            let Some(e) = &a.expr else { continue };
            if e.is_literal() && ctx.has_local(&a.name) {
                self.warn(&a.loc, cat!("Parameter \"", a.name, "\" is overwritten with a literal"))?;
            }
            match self.eval(e, ctx) {
                Ok(v) => ctx.set(a.name.clone(), v),
                Err(mut stop) => {
                    if a.overwritten_at.is_none() {
                        stop.log(&a.loc, &self.doc_root, cat!("assignment to \"", a.name, "\""));
                    } else {
                        let text = " (this is where the assignment is evaluated)";
                        stop.log(&a.loc, &self.doc_root, cat!("overwritten assignment to \"", a.name, "\"", text));
                        stop.log(&a.overwritten_at, &self.doc_root, cat!("overwriting assignment to \"", a.name, "\""));
                    }
                    stop.frame_done();
                    return Err(stop);
                }
            }
        }
        Ok(frame)
    }

    pub fn find_variable(&self, name: &str, ctx: &CtxRef) -> Option<Value> {
        if is_special(name) {
            let frames = self.frames.borrow();
            return frames.iter().rev().filter(|c| c.has_special.get()).find_map(|c| c.local(name));
        }
        ctx.chain().find_map(|c| c.local(name))
    }

    pub fn variable(&self, name: &str, ctx: &CtxRef, loc: &Location) -> Result<Value, Stop> {
        match self.find_variable(name, ctx) {
            Some(v) => Ok(v),
            None => {
                self.warn(loc, cat!("Ignoring unknown variable \"", name, "\""))?;
                Ok(Value::UNDEF)
            }
        }
    }

    /// Tries the contexts a name may be defined in, innermost first, until
    /// `find` has an answer. It may only evaluate anything if that gives one.
    fn search<T>(
        &self, name: &str, ctx: &CtxRef, mut find: impl FnMut(&CtxRef) -> Result<Option<T>, Stop>,
    ) -> Result<Option<T>, Stop> {
        if !is_special(name) {
            return ctx.chain().find_map(|c| find(c).transpose()).transpose();
        }
        let mut i = self.frames.borrow().len();
        while i > 0 {
            i -= 1;
            // Evaluating a library puts more contexts on the stack.
            let c = self.frames.borrow()[i].clone();
            if let Some(found) = find(&c)? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    pub fn function(&self, name: &str, ctx: &CtxRef, loc: &Location) -> Result<Option<Callable>, Stop> {
        let found = self.search(name, ctx, |c| {
            if let Some(f) = c.scope().and_then(|s| s.function(name)) {
                return Ok(Some(Callable::User(c.clone(), f.clone())));
            }
            if let Kind::Builtin = c.kind {
                if let Some(b) = builtins::find(name) {
                    return Ok(Some(Callable::Builtin(b)));
                }
            }
            if let Some(Value::Function(f)) = c.local(name) {
                return Ok(Some(Callable::Value(f)));
            }
            Ok(self.used(c, |s| s.function(name).cloned())?.map(|(ctx, f)| Callable::User(ctx, f)))
        })?;
        if found.is_none() {
            self.warn(loc, cat!("Ignoring unknown function '", name, "'"))?;
        }
        Ok(found)
    }

    pub fn module(&self, name: &str, ctx: &CtxRef, loc: &Location) -> Result<Option<ModuleRef>, Stop> {
        let found = self.search(name, ctx, |c| {
            if let Some(m) = c.scope().and_then(|s| s.module(name)) {
                return Ok(Some(ModuleRef::User(c.clone(), m.clone())));
            }
            if let Kind::Builtin = c.kind {
                if let Some(b) = modules::find(name) {
                    if b.enabled() {
                        return Ok(Some(ModuleRef::Builtin(b)));
                    }
                    self.warn(loc, cat!("Experimental builtin module '", name, "' is not enabled"))?;
                }
            }
            Ok(self.used(c, |s| s.module(name).cloned())?.map(|(ctx, m)| ModuleRef::User(ctx, m)))
        })?;
        if found.is_none() {
            self.warn(loc, cat!("Ignoring unknown module '", name, "'"))?;
        }
        Ok(found)
    }

    /// Looks for a definition in the libraries a file uses. The library's
    /// variables are evaluated anew for each lookup.
    fn used<T>(&self, c: &CtxRef, find: impl Fn(&Scope) -> Option<T>) -> Result<Option<(CtxRef, T)>, Stop> {
        let Kind::File(file) = &c.kind else { return Ok(None) };
        for path in &file.used_libraries {
            let library = self.libraries.borrow().get(path).cloned().flatten();
            let Some(library) = library else { continue };
            if let Some(found) = find(&library.scope) {
                let frame = self.enter_scope(Context::new(c.parent(), Kind::File(library)))?;
                return Ok(Some((frame.ctx.clone(), found)));
            }
        }
        Ok(None)
    }

    /// Reads the libraries a file uses, and those they use.
    pub fn load_libraries(&self, file: &SourceFile) -> Result<(), HardWarning> {
        for path in &file.used_libraries {
            if !path.starts_with('/') || self.libraries.borrow().contains_key(path) {
                continue;
            }
            let Ok(meta) = std::fs::metadata(path) else { continue };
            // The original reads a directory as an empty file.
            let text = if meta.is_dir() { Ok(Vec::new()) } else { std::fs::read(path) };
            let Ok(mut text) = text else {
                diag::log_plain(Group::Warning, cat!("Can't open library file '", path, "'\n"))?;
                continue;
            };
            text.extend_from_slice(b"\n\x03\n");
            text.extend_from_slice(&self.commands);
            // The parser has already reported any error.
            let library = parser::parse(&text, path, &self.main_file).ok().map(Rc::new);
            self.libraries.borrow_mut().insert(path.clone(), library.clone());
            if let Some(l) = library {
                self.dependencies.borrow_mut().extend(l.dependencies.iter().cloned());
                self.load_libraries(&l)?;
            }
        }
        Ok(())
    }

    /// Records a file the design reads.
    pub fn depends_on(&self, path: String) {
        let mut seen = self.dependencies.borrow_mut();
        if !seen.contains(&path) {
            crate::fileutils::make_missing(&path);
            seen.push(path);
        }
    }

    /// The outermost context, with everything that is built in.
    pub fn builtin_context(&self, view: &crate::camera::RenderVariables) -> Frame<'_> {
        let ctx = Context::new(None, Kind::Builtin);
        let set = |n: &str, v: Value| ctx.set(Rc::from(n), v);
        set("$fn", Value::Number(0.0));
        set("$fs", Value::Number(2.0));
        set("$fa", Value::Number(12.0));
        set("PI", Value::Number(std::f64::consts::PI));
        set("$preview", Value::Bool(view.preview));
        set("$t", Value::Number(view.time));
        set("$vpr", Value::numbers(&view.camera.rotation()));
        set("$vpt", Value::numbers(&view.camera.translation()));
        set("$vpd", Value::Number(view.camera.distance));
        set("$vpf", Value::Number(view.camera.fov));
        self.enter(ctx)
    }
}

/// Names that must not repeat within one `let()`.
pub(crate) type Seen = NameSet<Name>;

/// Parses a design and reads its customizer annotations.
pub fn parse_design(source: &[u8], commands: &[u8], path: &str) -> Result<SourceFile, parser::ParseError> {
    let mut text = source.to_vec();
    text.extend_from_slice(b"\n\x03\n");
    text.extend_from_slice(commands);
    let mut file = parser::parse(&text, path, path)?;
    customizer::collect_parameters(&text, &mut file);
    Ok(file)
}

impl Context {
    /// Hands over all variables.
    pub(crate) fn move_into(&self, other: &Context) {
        for (n, v) in self.vars.take().items {
            other.set(n, v);
        }
    }
}
