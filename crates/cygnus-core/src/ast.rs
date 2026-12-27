//! Syntax tree and its textual form (`.ast` export).

use crate::hash::NameMap;
use crate::diag::Put;
use crate::lexer::Indicator;
use crate::location::Location;
use crate::{numfmt, Bytes, Name};
use std::rc::Rc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnaryOp {
    Not,
    Negate,
    BinaryNot,
}

impl UnaryOp {
    pub fn symbol(self) -> &'static str {
        match self {
            UnaryOp::Not => "!",
            UnaryOp::Negate => "-",
            UnaryOp::BinaryNot => "~",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinaryOp {
    LogicalAnd,
    LogicalOr,
    Exponent,
    Multiply,
    Divide,
    Modulo,
    Plus,
    Minus,
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
    NotEqual,
    BinaryOr,
    BinaryAnd,
    ShiftLeft,
    ShiftRight,
}

impl BinaryOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinaryOp::LogicalAnd => "&&",
            BinaryOp::LogicalOr => "||",
            BinaryOp::Exponent => "^",
            BinaryOp::Multiply => "*",
            BinaryOp::Divide => "/",
            BinaryOp::Modulo => "%",
            BinaryOp::Plus => "+",
            BinaryOp::Minus => "-",
            BinaryOp::Less => "<",
            BinaryOp::LessEqual => "<=",
            BinaryOp::Greater => ">",
            BinaryOp::GreaterEqual => ">=",
            BinaryOp::Equal => "==",
            BinaryOp::NotEqual => "!=",
            BinaryOp::BinaryOr => "|",
            BinaryOp::BinaryAnd => "&",
            BinaryOp::ShiftLeft => "<<",
            BinaryOp::ShiftRight => ">>",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Literal {
    Undef,
    Bool(bool),
    Number(f64),
    String(Bytes),
}

pub type ExprRef = Rc<Expr>;

#[derive(Debug)]
pub struct Expr {
    pub loc: Location,
    pub kind: ExprKind,
}

#[derive(Debug)]
pub enum ExprKind {
    Literal(Literal),
    Unary(UnaryOp, ExprRef),
    Binary(BinaryOp, ExprRef, ExprRef),
    Ternary(ExprRef, ExprRef, ExprRef),
    Index(ExprRef, ExprRef),
    Range { begin: ExprRef, step: Option<ExprRef>, end: ExprRef },
    Vector(Vec<ExprRef>),
    Lookup(Name),
    Member(ExprRef, Name),
    Function(Rc<FunctionLiteral>),
    Call(Call),
    Assert(Vec<Assignment>, Option<ExprRef>),
    Echo(Vec<Assignment>, Option<ExprRef>),
    Let(Vec<Assignment>, ExprRef),
    LcIf(ExprRef, ExprRef, Option<ExprRef>),
    LcEach(ExprRef),
    LcFor(Vec<Assignment>, ExprRef),
    LcForC { init: Vec<Assignment>, cond: ExprRef, next: Vec<Assignment>, body: ExprRef },
    LcLet(Vec<Assignment>, ExprRef),
}

#[derive(Debug)]
pub struct FunctionLiteral {
    pub parameters: Vec<Assignment>,
    pub body: ExprRef,
}

#[derive(Debug)]
pub struct Call {
    pub callee: ExprRef,
    pub arguments: Vec<Assignment>,
    /// The function's name, or the callee's source text in parentheses.
    pub name: Name,
    pub by_name: bool,
}

impl Expr {
    pub fn new(kind: ExprKind, loc: Location) -> ExprRef {
        Rc::new(Expr { loc, kind })
    }

    pub fn call(callee: ExprRef, arguments: Vec<Assignment>, loc: Location) -> ExprRef {
        let (name, by_name) = match &callee.kind {
            ExprKind::Lookup(n) => (n.clone(), true),
            _ => {
                let mut s = b"(".to_vec();
                callee.put(&mut s);
                s.push(b')');
                (Rc::from(String::from_utf8_lossy(&s).as_ref()), false)
            }
        };
        Expr::new(ExprKind::Call(Call { callee, arguments, name, by_name }), loc)
    }

    /// True when the value is known without evaluating anything.
    pub fn is_literal(&self) -> bool {
        match &self.kind {
            ExprKind::Literal(_) => true,
            ExprKind::Unary(_, e) => e.is_literal(),
            ExprKind::Range { begin, step, end } => {
                begin.is_literal() && end.is_literal() && step.as_ref().is_none_or(|s| s.is_literal())
            }
            ExprKind::Vector(items) => items.iter().all(|e| e.is_literal()),
            _ => false,
        }
    }
}

/// Extra information the customizer reads from comments.
#[derive(Clone, Debug, Default)]
pub struct Annotations {
    pub group: Option<ExprRef>,
    pub description: Option<ExprRef>,
    pub parameter: Option<ExprRef>,
}

/// A variable assignment, a parameter or an argument.
#[derive(Clone, Debug)]
pub struct Assignment {
    /// Empty for positional arguments.
    pub name: Name,
    /// Missing for parameters without a default.
    pub expr: Option<ExprRef>,
    pub loc: Location,
    pub overwritten_at: Location,
    pub annotations: Annotations,
}

impl Assignment {
    pub fn new(name: Name, expr: Option<ExprRef>, loc: Location) -> Self {
        Assignment {
            name,
            expr,
            loc,
            overwritten_at: Location::none(),
            annotations: Annotations::default(),
        }
    }
}

#[derive(Debug)]
pub struct UserFunction {
    pub name: Name,
    pub parameters: Vec<Assignment>,
    pub body: ExprRef,
    pub loc: Location,
}

#[derive(Debug)]
pub struct UserModule {
    pub name: Name,
    pub parameters: Vec<Assignment>,
    pub body: Scope,
    pub loc: Location,
}

#[derive(Debug)]
pub struct Instantiation {
    pub name: Name,
    pub arguments: Vec<Assignment>,
    pub scope: Rc<Scope>,
    /// Only for `if` with an `else` branch.
    pub else_scope: Option<Rc<Scope>>,
    pub loc: Location,
    /// `!`
    pub root: bool,
    /// `#`
    pub highlight: bool,
    /// `%`
    pub background: bool,
}

#[derive(Debug, Default)]
pub struct Scope {
    pub assignments: Vec<Assignment>,
    pub instantiations: Vec<Rc<Instantiation>>,
    /// In source order, including redefinitions.
    pub functions: Vec<Rc<UserFunction>>,
    pub modules: Vec<Rc<UserModule>>,
    function_index: NameMap<Name, usize>,
    module_index: NameMap<Name, usize>,
}

impl Scope {
    pub fn add_function(&mut self, f: UserFunction) {
        self.function_index.insert(f.name.clone(), self.functions.len());
        self.functions.push(Rc::new(f));
    }

    pub fn add_module(&mut self, m: UserModule) {
        self.module_index.insert(m.name.clone(), self.modules.len());
        self.modules.push(Rc::new(m));
    }

    /// The last definition wins.
    pub fn function(&self, name: &str) -> Option<&Rc<UserFunction>> {
        self.function_index.get(name).map(|i| &self.functions[*i])
    }

    pub fn module(&self, name: &str) -> Option<&Rc<UserModule>> {
        self.module_index.get(name).map(|i| &self.modules[*i])
    }

    pub fn has_children(&self) -> bool {
        self.element_count() > 0
    }

    fn element_count(&self) -> usize {
        self.assignments.len() + self.instantiations.len()
    }

    pub fn print(&self, out: &mut Vec<u8>, indent: &str, inlined: bool) {
        for f in &self.functions {
            f.print(out, indent);
        }
        for m in &self.modules {
            m.print(out, indent);
        }
        for a in &self.assignments {
            a.print(out, indent);
        }
        for i in &self.instantiations {
            i.print(out, indent, inlined);
        }
    }
}

#[derive(Debug, Default)]
pub struct SourceFile {
    /// Directory of the file.
    pub path: String,
    pub filename: String,
    pub scope: Scope,
    /// Most recently used first.
    pub used_libraries: Vec<String>,
    /// Name as written, and the file it resolved to.
    pub includes: Vec<(String, String)>,
    pub indicators: Vec<Indicator>,
    pub dependencies: Vec<String>,
}

impl SourceFile {
    pub fn full_path(&self) -> String {
        if self.filename.starts_with('/') {
            self.filename.clone()
        } else if self.path.is_empty() {
            String::new()
        } else {
            crate::fileutils::join(&self.path, &self.filename)
        }
    }

    pub fn to_ast(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.scope.print(&mut out, "", false);
        out
    }
}

macro_rules! emit {
    ($out:expr, $($part:expr),* $(,)?) => {{ $( $crate::diag::Put::put(&$part, $out); )* }};
}

fn print_parameters(out: &mut Vec<u8>, parameters: &[Assignment]) {
    for (i, p) in parameters.iter().enumerate() {
        if i > 0 {
            emit!(out, ", ");
        }
        emit!(out, p.name);
        if let Some(e) = &p.expr {
            emit!(out, " = ", e);
        }
    }
}

impl UserFunction {
    fn print(&self, out: &mut Vec<u8>, indent: &str) {
        emit!(out, indent, "function ", self.name, "(");
        print_parameters(out, &self.parameters);
        emit!(out, ") = ", self.body, ";\n");
    }
}

impl UserModule {
    fn print(&self, out: &mut Vec<u8>, indent: &str) {
        emit!(out, indent, "module ", self.name, "(");
        print_parameters(out, &self.parameters);
        emit!(out, ") {\n");
        self.body.print(out, &format!("{indent}\t"), false);
        emit!(out, indent, "}\n");
    }
}

impl Assignment {
    fn print(&self, out: &mut Vec<u8>, indent: &str) {
        let a = &self.annotations;
        for (name, e) in [("Group", &a.group), ("Description", &a.description), ("Parameter", &a.parameter)] {
            if let Some(e) = e {
                emit!(out, indent, "//", name, "(", e, ")\n");
            }
        }
        emit!(out, indent, self.name, " = ");
        if let Some(e) = &self.expr {
            e.put(out);
        }
        emit!(out, ";\n");
    }
}

impl Instantiation {
    pub fn is_if(&self) -> bool {
        &*self.name == "if"
    }

    fn print(&self, out: &mut Vec<u8>, indent: &str, inlined: bool) {
        if !inlined {
            emit!(out, indent);
        }
        emit!(out, self.name, "(", self.arguments[..]);
        match self.scope.element_count() {
            0 => emit!(out, ");\n"),
            1 => {
                emit!(out, ") ");
                self.scope.print(out, indent, true);
            }
            _ => {
                emit!(out, ") {\n");
                self.scope.print(out, &format!("{indent}\t"), false);
                emit!(out, indent, "}\n");
            }
        }
        let Some(other) = &self.else_scope else { return };
        match other.element_count() {
            0 => emit!(out, indent, "else;"),
            1 => {
                emit!(out, indent, "else ");
                other.print(out, indent, true);
            }
            _ => {
                emit!(out, indent, "else {\n");
                other.print(out, &format!("{indent}\t"), false);
                emit!(out, indent, "}\n");
            }
        }
    }
}

/// Argument lists.
impl Put for [Assignment] {
    fn put(&self, out: &mut Vec<u8>) {
        for (i, a) in self.iter().enumerate() {
            if i > 0 {
                emit!(out, ", ");
            }
            emit!(out, a.name);
            if let Some(e) = &a.expr {
                if !a.name.is_empty() {
                    emit!(out, " = ");
                }
                e.put(out);
            }
        }
    }
}

/// Writes a string the way source code would spell it.
pub fn put_quoted(out: &mut Vec<u8>, s: &[u8]) {
    out.push(b'"');
    for &c in s {
        match c {
            b'\t' => out.extend_from_slice(b"\\t"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'"' | b'\\' => out.extend_from_slice(&[b'\\', c]),
            _ => out.push(c),
        }
    }
    out.push(b'"');
}

impl Put for Literal {
    fn put(&self, out: &mut Vec<u8>) {
        match self {
            Literal::Undef => emit!(out, "undef"),
            Literal::Bool(b) => emit!(out, if *b { "true" } else { "false" }),
            Literal::Number(n) => emit!(out, numfmt::number(*n)),
            Literal::String(s) => put_quoted(out, s),
        }
    }
}

impl Put for Expr {
    fn put(&self, out: &mut Vec<u8>) {
        match &self.kind {
            ExprKind::Literal(l) => l.put(out),
            ExprKind::Unary(op, e) => emit!(out, op.symbol(), e),
            ExprKind::Binary(op, a, b) => emit!(out, "(", a, " ", op.symbol(), " ", b, ")"),
            ExprKind::Ternary(c, a, b) => emit!(out, "(", c, " ? ", a, " : ", b, ")"),
            ExprKind::Index(a, i) => emit!(out, a, "[", i, "]"),
            ExprKind::Range { begin, step, end } => {
                emit!(out, "[", begin);
                if let Some(s) = step {
                    emit!(out, " : ", s);
                }
                emit!(out, " : ", end, "]");
            }
            ExprKind::Vector(items) => {
                emit!(out, "[");
                for (i, e) in items.iter().enumerate() {
                    if i > 0 {
                        emit!(out, ", ");
                    }
                    e.put(out);
                }
                emit!(out, "]");
            }
            ExprKind::Lookup(n) => emit!(out, n),
            ExprKind::Member(e, n) => emit!(out, e, ".", n),
            ExprKind::Function(f) => {
                emit!(out, "function(");
                print_parameters(out, &f.parameters);
                emit!(out, ") ", f.body);
            }
            ExprKind::Call(c) => emit!(out, c.name, "(", c.arguments[..], ")"),
            ExprKind::Assert(a, e) | ExprKind::Echo(a, e) => {
                let word = if matches!(self.kind, ExprKind::Assert(..)) { "assert(" } else { "echo(" };
                emit!(out, word, a[..], ")");
                if let Some(e) = e {
                    emit!(out, " ", e);
                }
            }
            ExprKind::Let(a, e) => emit!(out, "let(", a[..], ") ", e),
            ExprKind::LcIf(c, a, b) => {
                emit!(out, "if(", c, ") (", a, ")");
                if let Some(b) = b {
                    emit!(out, " else (", b, ")");
                }
            }
            ExprKind::LcEach(e) => emit!(out, "each (", e, ")"),
            ExprKind::LcFor(a, e) => emit!(out, "for(", a[..], ") (", e, ")"),
            ExprKind::LcForC { init, cond, next, body } => {
                emit!(out, "for(", init[..], ";", cond, ";", next[..], ") ", body)
            }
            ExprKind::LcLet(a, e) => emit!(out, "let(", a[..], ") (", e, ")"),
        }
    }
}
