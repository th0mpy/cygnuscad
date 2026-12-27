//! Recursive descent parser for the OpenSCAD grammar.
//!
//! Tokens are read only when a decision needs them, because reading one can
//! itself log messages and the order of messages has to match the original.

use crate::ast::*;
use crate::diag::{self, Group, HardWarning};
use crate::fileutils;
use crate::lexer::{Indicator, Lexer, Span, Tok};
use crate::location::Location;
use crate::{cat, Name};
use std::collections::VecDeque;
use std::rc::Rc;

enum Stop {
    /// Already reported.
    Syntax,
    HardWarning,
}

impl From<HardWarning> for Stop {
    fn from(_: HardWarning) -> Self {
        Stop::HardWarning
    }
}

type Parse<T> = Result<T, Stop>;
/// An expression with the source range it covers, parentheses included.
type Spanned = (ExprRef, Span);

/// A vector element: either a plain expression or a list comprehension.
enum Element {
    Expr(Spanned),
    Comprehension(Spanned),
}

struct Parser {
    lexer: Lexer,
    ahead: VecDeque<(Tok, Span)>,
    /// Range of the last token consumed.
    last: Span,
    /// An operand parsed before it was known to start an expression.
    seed: Option<Spanned>,
    file: SourceFile,
    main_path: String,
    main_dir: String,
    parsing_main: bool,
    main_ended: bool,
}

#[derive(Debug)]
pub struct ParseError {
    /// Byte offset in the main text.
    pub position: usize,
}

/// Parses `text`, reporting problems to the message log. `filename` is the file
/// the text belongs to, `main_file` the document being processed.
pub fn parse(text: &[u8], filename: &str, main_file: &str) -> Result<SourceFile, ParseError> {
    let path = if filename.is_empty() { String::new() } else { fileutils::absolute(filename) };
    let main_path = if main_file.is_empty() { String::new() } else { fileutils::absolute(main_file) };
    let mut p = Parser {
        lexer: Lexer::new(Rc::from(text), Rc::from(path.as_str())),
        ahead: VecDeque::new(),
        last: Span::START,
        seed: None,
        file: SourceFile {
            path: fileutils::parent(&path),
            filename: fileutils::file_name(&path),
            ..SourceFile::default()
        },
        main_dir: fileutils::parent(&main_path),
        parsing_main: main_path == path,
        main_path,
        main_ended: false,
    };
    let result = p.input();
    if let Err(stop) = result {
        if matches!(stop, Stop::HardWarning) {
            // Errors never raise, so there is nothing further to handle.
            let _ = p.lexer.error("stop on first warning");
        }
        return Err(ParseError { position: p.lexer.main_pos() });
    }
    let mut file = p.file;
    file.includes = p.lexer.includes;
    file.dependencies = p.lexer.dependencies;
    file.indicators.append(&mut p.lexer.indicators);
    Ok(file)
}

impl Parser {
    fn fill(&mut self, n: usize) -> Parse<()> {
        while self.ahead.len() < n {
            let t = self.lexer.next()?;
            self.ahead.push_back(t);
        }
        Ok(())
    }

    fn peek(&mut self) -> Parse<&Tok> {
        self.fill(1)?;
        Ok(&self.ahead[0].0)
    }

    fn peek_second(&mut self) -> Parse<&Tok> {
        self.fill(2)?;
        Ok(&self.ahead[1].0)
    }

    fn at_name_equals(&mut self) -> Parse<bool> {
        Ok(matches!(self.peek()?, Tok::Id(_)) && *self.peek_second()? == Tok::Ch(b'='))
    }

    fn next(&mut self) -> Parse<(Tok, Span)> {
        self.fill(1)?;
        let t = self.ahead.pop_front().expect("filled above");
        self.last = t.1;
        Ok(t)
    }

    fn at(&mut self, c: u8) -> Parse<bool> {
        Ok(*self.peek()? == Tok::Ch(c))
    }

    fn accept(&mut self, c: u8) -> Parse<bool> {
        let yes = self.at(c)?;
        if yes {
            self.next()?;
        }
        Ok(yes)
    }

    fn expect(&mut self, c: u8) -> Parse<Span> {
        if self.at(c)? { Ok(self.next()?.1) } else { self.syntax_error() }
    }

    fn syntax_error<T>(&mut self) -> Parse<T> {
        self.lexer.error("syntax error")?;
        Err(Stop::Syntax)
    }

    fn loc(&self, s: Span) -> Location {
        self.lexer.location(s)
    }

    fn node(&self, kind: ExprKind, s: Span) -> Spanned {
        (Expr::new(kind, self.loc(s)), s)
    }

    // Statements

    fn input(&mut self) -> Parse<()> {
        let mut scope = Scope::default();
        loop {
            match self.peek()? {
                Tok::Eof => break,
                Tok::Use(_) => {
                    let (Tok::Use(path), span) = self.next()? else { unreachable!("peeked") };
                    self.register_use(path, span)?;
                }
                _ => self.statement(&mut scope)?,
            }
        }
        self.file.scope = scope;
        Ok(())
    }

    fn register_use(&mut self, path: String, span: Span) -> Parse<()> {
        let ext = fileutils::extension(&path).to_ascii_lowercase();
        if ext == "otf" || ext == "ttf" {
            let file = std::path::Path::new(&path);
            if file.is_file() {
                if !cygnus_fonts::register(file) {
                    diag::log_plain(Group::Warning, cat!("Can't register font '", path, "'"))?;
                }
            } else {
                diag::log_plain(Group::Error, cat!("Can't read font with path '", path, "'"))?;
            }
            return Ok(());
        }
        self.file.used_libraries.retain(|p| *p != path);
        self.file.used_libraries.insert(0, path.clone());
        if self.lexer.in_main_file() && self.parsing_main {
            let loc = self.loc(span);
            self.file.indicators.push(Indicator { loc, path });
        }
        Ok(())
    }

    fn statement(&mut self, scope: &mut Scope) -> Parse<()> {
        if self.at_name_equals()? {
            return self.assignment(scope);
        }
        match self.peek()? {
            Tok::Ch(b';') => {
                self.next()?;
            }
            Tok::Ch(b'{') => {
                self.next()?;
                while !self.accept(b'}')? {
                    self.statement(scope)?;
                }
            }
            Tok::EndOfMain => {
                self.next()?;
                self.main_ended = true;
            }
            Tok::Module => self.module(scope)?,
            Tok::Function => self.function(scope)?,
            _ => {
                if let Some(i) = self.instantiation()? {
                    scope.instantiations.push(Rc::new(i));
                }
            }
        }
        Ok(())
    }

    fn id(&mut self) -> Parse<(Name, Span)> {
        if !matches!(self.peek()?, Tok::Id(_)) {
            return self.syntax_error();
        }
        match self.next()? {
            (Tok::Id(n), s) => Ok((n, s)),
            _ => unreachable!("peeked"),
        }
    }

    fn module(&mut self, scope: &mut Scope) -> Parse<()> {
        self.next()?;
        let (name, _) = self.id()?;
        self.expect(b'(')?;
        let parameters = self.parameters()?;
        let close = self.expect(b')')?;
        // The original records the end of the parameter list as the position.
        let loc = self.loc(close.after());
        let mut body = Scope::default();
        self.statement(&mut body)?;
        scope.add_module(UserModule { name, parameters, body, loc });
        Ok(())
    }

    fn function(&mut self, scope: &mut Scope) -> Parse<()> {
        let start = self.next()?.1;
        let (name, _) = self.id()?;
        self.expect(b'(')?;
        let parameters = self.parameters()?;
        self.expect(b')')?;
        self.expect(b'=')?;
        let body = self.expr()?.0;
        let end = self.expect(b';')?;
        let loc = self.loc(start.to(end));
        scope.add_function(UserFunction { name, parameters, body, loc });
        Ok(())
    }

    fn assignment(&mut self, scope: &mut Scope) -> Parse<()> {
        let (name, start) = self.id()?;
        self.expect(b'=')?;
        let expr = self.expr()?.0;
        let end = self.expect(b';')?;
        let loc = self.loc(start.to(end));
        let Some(i) = scope.assignments.iter().position(|a| a.name == name) else {
            scope.assignments.push(Assignment::new(name, Some(expr), loc));
            return Ok(());
        };
        if !self.main_ended {
            self.warn_reassignment(&scope.assignments[i], &loc)?;
        }
        let a = &mut scope.assignments[i];
        a.expr = Some(expr);
        a.overwritten_at = loc;
        Ok(())
    }

    fn warn_reassignment(&self, previous: &Assignment, loc: &Location) -> Parse<()> {
        let in_main = |l: &Location| *l.path == *self.main_path;
        let line = previous.loc.first_line;
        let start = cat!("\"", previous.name, "\" was assigned on line ", line);
        let shown = fileutils::uncomplete(&previous.loc.path, &self.main_dir);
        let msg = if in_main(&previous.loc) && in_main(loc) {
            cat!(start, " but was overwritten")
        } else if shown == fileutils::uncomplete(&loc.path, &self.main_dir) {
            // Equal lines mean the same file was included more than once.
            if line == loc.first_line {
                return Ok(());
            }
            cat!(start, " of \"", shown, "\" but was overwritten")
        } else if in_main(&previous.loc) {
            cat!(start, " of \"", shown, "\" but was overwritten")
        } else {
            return Ok(());
        };
        Ok(diag::log(Group::Warning, loc, &self.main_dir, msg)?)
    }

    /// Returns nothing for instances disabled with `*`.
    fn instantiation(&mut self) -> Parse<Option<Instantiation>> {
        if let Tok::Ch(c @ (b'!' | b'#' | b'%' | b'*')) = *self.peek()? {
            self.next()?;
            let mut inner = self.instantiation()?;
            if let Some(i) = inner.as_mut() {
                match c {
                    b'!' => i.root = true,
                    b'#' => i.highlight = true,
                    b'%' => i.background = true,
                    _ => return Ok(None),
                }
            }
            return Ok(inner);
        }
        if *self.peek()? == Tok::If {
            return self.if_else().map(Some);
        }
        let name: Name = match self.peek()? {
            Tok::Id(n) => n.clone(),
            Tok::For => "for".into(),
            Tok::Let => "let".into(),
            Tok::Assert => "assert".into(),
            Tok::Echo => "echo".into(),
            Tok::Each => "each".into(),
            _ => return self.syntax_error(),
        };
        let start = self.next()?.1;
        self.expect(b'(')?;
        let arguments = self.arguments()?;
        let end = self.expect(b')')?;
        let loc = self.loc(start.to(end));
        let scope = self.children()?;
        Ok(Some(Instantiation {
            name,
            arguments,
            scope: Rc::new(scope),
            else_scope: None,
            loc,
            root: false,
            highlight: false,
            background: false,
        }))
    }

    fn if_else(&mut self) -> Parse<Instantiation> {
        self.next()?;
        self.expect(b'(')?;
        let cond = self.expr()?.0;
        let close = self.expect(b')')?;
        let loc = self.loc(close.after());
        let scope = Rc::new(self.children()?);
        let else_scope = if *self.peek()? == Tok::Else {
            self.next()?;
            Some(Rc::new(self.children()?))
        } else {
            None
        };
        Ok(Instantiation {
            name: "if".into(),
            arguments: vec![Assignment::new("".into(), Some(cond), Location::none())],
            scope,
            else_scope,
            loc,
            root: false,
            highlight: false,
            background: false,
        })
    }

    fn children(&mut self) -> Parse<Scope> {
        let mut scope = Scope::default();
        self.child_statement(&mut scope)?;
        Ok(scope)
    }

    fn child_statement(&mut self, scope: &mut Scope) -> Parse<()> {
        if self.accept(b';')? {
            return Ok(());
        }
        if self.accept(b'{')? {
            while !self.accept(b'}')? {
                if self.at_name_equals()? {
                    self.assignment(scope)?;
                } else {
                    self.child_statement(scope)?;
                }
            }
            return Ok(());
        }
        if let Some(i) = self.instantiation()? {
            scope.instantiations.push(Rc::new(i));
        }
        Ok(())
    }

    // Parameters and arguments

    fn parameters(&mut self) -> Parse<Vec<Assignment>> {
        let mut list = Vec::new();
        while !self.at(b')')? {
            let (name, start) = self.id()?;
            let (expr, end) = if self.accept(b'=')? {
                let (e, s) = self.expr()?;
                (Some(e), s)
            } else {
                (None, start)
            };
            let loc = self.loc(start.to(end));
            list.push(Assignment::new(name, expr, loc));
            if !self.accept(b',')? {
                break;
            }
        }
        Ok(list)
    }

    /// Ends before `)`, or before `;` in a C style `for`.
    fn arguments(&mut self) -> Parse<Vec<Assignment>> {
        let mut list = Vec::new();
        while !matches!(self.peek()?, Tok::Ch(b')' | b';')) {
            let named = self.at_name_equals()?;
            let (name, start) = if named {
                let (n, s) = self.id()?;
                self.expect(b'=')?;
                (n, Some(s))
            } else {
                ("".into(), None)
            };
            let (e, s) = self.expr()?;
            let loc = self.loc(start.unwrap_or(s).to(s));
            list.push(Assignment::new(name, Some(e), loc));
            if !self.accept(b',')? {
                break;
            }
        }
        Ok(list)
    }

    fn argument_list(&mut self) -> Parse<Vec<Assignment>> {
        self.expect(b'(')?;
        let a = self.arguments()?;
        self.expect(b')')?;
        Ok(a)
    }

    // Expressions

    fn starts_expr(&mut self) -> Parse<bool> {
        Ok(matches!(
            self.peek()?,
            Tok::True
                | Tok::False
                | Tok::Undef
                | Tok::Num(_)
                | Tok::Str(_)
                | Tok::Id(_)
                | Tok::Function
                | Tok::Let
                | Tok::Assert
                | Tok::Echo
                | Tok::Ch(b'(' | b'[' | b'+' | b'-' | b'!' | b'~')
        ))
    }

    fn expr(&mut self) -> Parse<Spanned> {
        if self.seed.is_none() {
            match self.peek()? {
                Tok::Function => {
                    let start = self.next()?.1;
                    self.expect(b'(')?;
                    let parameters = self.parameters()?;
                    self.expect(b')')?;
                    let (body, end) = self.expr()?;
                    let f = Rc::new(FunctionLiteral { parameters, body });
                    return Ok(self.node(ExprKind::Function(f), start.to(end)));
                }
                Tok::Let => {
                    let start = self.next()?.1;
                    let args = self.argument_list()?;
                    let (body, end) = self.expr()?;
                    return Ok(self.node(ExprKind::Let(args, body), start.to(end)));
                }
                Tok::Assert | Tok::Echo => {
                    let (word, start) = self.next()?;
                    let args = self.argument_list()?;
                    let body = if self.starts_expr()? { Some(self.expr()?.0) } else { None };
                    let span = start.to(self.last);
                    let kind = if word == Tok::Assert {
                        ExprKind::Assert(args, body)
                    } else {
                        ExprKind::Echo(args, body)
                    };
                    return Ok(self.node(kind, span));
                }
                _ => {}
            }
        }
        let cond = self.binary(0)?;
        if !self.accept(b'?')? {
            return Ok(cond);
        }
        let a = self.expr()?;
        self.expect(b':')?;
        let b = self.expr()?;
        Ok(self.node(ExprKind::Ternary(cond.0, a.0, b.0), cond.1.to(b.1)))
    }

    fn binary_op(tok: &Tok) -> Option<(u8, BinaryOp)> {
        Some(match tok {
            Tok::Or => (0, BinaryOp::LogicalOr),
            Tok::And => (1, BinaryOp::LogicalAnd),
            Tok::EqEq => (2, BinaryOp::Equal),
            Tok::Ne => (2, BinaryOp::NotEqual),
            Tok::Ch(b'>') => (3, BinaryOp::Greater),
            Tok::Ge => (3, BinaryOp::GreaterEqual),
            Tok::Ch(b'<') => (3, BinaryOp::Less),
            Tok::Le => (3, BinaryOp::LessEqual),
            Tok::Ch(b'|') => (4, BinaryOp::BinaryOr),
            Tok::Ch(b'&') => (5, BinaryOp::BinaryAnd),
            Tok::Shl => (6, BinaryOp::ShiftLeft),
            Tok::Shr => (6, BinaryOp::ShiftRight),
            Tok::Ch(b'+') => (7, BinaryOp::Plus),
            Tok::Ch(b'-') => (7, BinaryOp::Minus),
            Tok::Ch(b'*') => (8, BinaryOp::Multiply),
            Tok::Ch(b'/') => (8, BinaryOp::Divide),
            Tok::Ch(b'%') => (8, BinaryOp::Modulo),
            _ => return None,
        })
    }

    /// Left-associative operators of at least the given precedence.
    fn binary(&mut self, min: u8) -> Parse<Spanned> {
        let mut left = self.unary()?;
        while let Some((level, op)) = Self::binary_op(self.peek()?) {
            if level < min {
                break;
            }
            self.next()?;
            let right = self.binary(level + 1)?;
            left = self.node(ExprKind::Binary(op, left.0, right.0), left.1.to(right.1));
        }
        Ok(left)
    }

    fn unary(&mut self) -> Parse<Spanned> {
        if self.seed.is_none() {
            if let Tok::Ch(c @ (b'+' | b'-' | b'!' | b'~')) = *self.peek()? {
                let start = self.next()?.1;
                let (e, end) = self.unary()?;
                let span = start.to(end);
                let op = match c {
                    b'+' => return Ok((e, span)),
                    b'-' => {
                        if let ExprKind::Literal(Literal::Number(n)) = e.kind {
                            return Ok(self.node(ExprKind::Literal(Literal::Number(-n)), span));
                        }
                        UnaryOp::Negate
                    }
                    b'!' => UnaryOp::Not,
                    _ => UnaryOp::BinaryNot,
                };
                return Ok(self.node(ExprKind::Unary(op, e), span));
            }
        }
        let base = self.postfix()?;
        if !self.accept(b'^')? {
            return Ok(base);
        }
        let exp = self.unary()?;
        Ok(self.node(ExprKind::Binary(BinaryOp::Exponent, base.0, exp.0), base.1.to(exp.1)))
    }

    fn postfix(&mut self) -> Parse<Spanned> {
        let (mut e, mut span) = match self.seed.take() {
            Some(s) => s,
            None => self.primary()?,
        };
        loop {
            match self.peek()? {
                Tok::Ch(b'(') => {
                    let args = self.argument_list()?;
                    span = span.to(self.last);
                    e = Expr::call(e, args, self.loc(span));
                }
                Tok::Ch(b'[') => {
                    self.next()?;
                    let index = self.expr()?.0;
                    span = span.to(self.expect(b']')?);
                    e = self.node(ExprKind::Index(e, index), span).0;
                }
                Tok::Ch(b'.') => {
                    self.next()?;
                    let (name, end) = self.id()?;
                    span = span.to(end);
                    e = self.node(ExprKind::Member(e, name), span).0;
                }
                _ => return Ok((e, span)),
            }
        }
    }

    fn primary(&mut self) -> Parse<Spanned> {
        let kind = match self.peek()? {
            Tok::True => ExprKind::Literal(Literal::Bool(true)),
            Tok::False => ExprKind::Literal(Literal::Bool(false)),
            Tok::Undef => ExprKind::Literal(Literal::Undef),
            Tok::Num(n) => ExprKind::Literal(Literal::Number(*n)),
            Tok::Str(s) => ExprKind::Literal(Literal::String(s.clone())),
            Tok::Id(n) => ExprKind::Lookup(n.clone()),
            Tok::Ch(b'(') => {
                let start = self.next()?.1;
                let e = self.expr()?.0;
                let end = self.expect(b')')?;
                return Ok((e, start.to(end)));
            }
            Tok::Ch(b'[') => return self.vector_or_range(),
            _ => return self.syntax_error(),
        };
        let span = self.next()?.1;
        Ok(self.node(kind, span))
    }

    fn vector_or_range(&mut self) -> Parse<Spanned> {
        let start = self.next()?.1;
        if self.at(b']')? {
            let end = self.next()?.1;
            return Ok(self.node(ExprKind::Vector(Vec::new()), start.to(end)));
        }
        let (first, first_span) = match self.element()? {
            Element::Comprehension(e) => e,
            Element::Expr(e) => {
                if self.accept(b':')? {
                    return self.range(start, e.0);
                }
                e
            }
        };
        let mut items = vec![first];
        while self.accept(b',')? {
            if self.at(b']')? {
                break;
            }
            items.push(match self.element()? {
                Element::Comprehension(e) | Element::Expr(e) => e.0,
            });
        }
        let end = self.expect(b']')?;
        // A vector's recorded position is that of its first element.
        let node = Expr::new(ExprKind::Vector(items), self.loc(first_span));
        Ok((node, start.to(end)))
    }

    fn range(&mut self, start: Span, begin: ExprRef) -> Parse<Spanned> {
        let second = self.expr()?.0;
        let (step, end) = if self.accept(b':')? {
            let third = self.expr()?.0;
            (Some(second), third)
        } else {
            (None, second)
        };
        let close = self.expect(b']')?;
        Ok(self.node(ExprKind::Range { begin, step, end }, start.to(close)))
    }

    fn element(&mut self) -> Parse<Element> {
        match self.peek()? {
            Tok::Let => {
                let start = self.next()?.1;
                let args = self.argument_list()?;
                // `let` belongs to a comprehension only if its body is one.
                Ok(match self.element()? {
                    Element::Comprehension((e, end)) => {
                        Element::Comprehension(self.node(ExprKind::LcLet(args, e), start.to(end)))
                    }
                    Element::Expr((e, end)) => {
                        Element::Expr(self.node(ExprKind::Let(args, e), start.to(end)))
                    }
                })
            }
            Tok::Each => {
                let start = self.next()?.1;
                let (e, end) = self.any_element()?;
                Ok(Element::Comprehension(self.node(ExprKind::LcEach(e), start.to(end))))
            }
            Tok::For => self.for_element(),
            Tok::If => {
                let start = self.next()?.1;
                self.expect(b'(')?;
                let cond = self.expr()?.0;
                self.expect(b')')?;
                let (a, mut end) = self.any_element()?;
                let mut other = None;
                if *self.peek()? == Tok::Else {
                    self.next()?;
                    let (b, s) = self.any_element()?;
                    other = Some(b);
                    end = s;
                }
                Ok(Element::Comprehension(self.node(ExprKind::LcIf(cond, a, other), start.to(end))))
            }
            Tok::Ch(b'(') => {
                if !matches!(self.peek_second()?, Tok::Let | Tok::Each | Tok::For | Tok::If) {
                    return Ok(Element::Expr(self.expr()?));
                }
                let start = self.next()?.1;
                let inner = self.element()?;
                let span = start.to(self.expect(b')')?);
                match inner {
                    Element::Comprehension((e, _)) => Ok(Element::Comprehension((e, span))),
                    Element::Expr((e, _)) => {
                        self.seed = Some((e, span));
                        Ok(Element::Expr(self.expr()?))
                    }
                }
            }
            _ => Ok(Element::Expr(self.expr()?)),
        }
    }

    fn any_element(&mut self) -> Parse<Spanned> {
        Ok(match self.element()? {
            Element::Comprehension(e) | Element::Expr(e) => e,
        })
    }

    fn for_element(&mut self) -> Parse<Element> {
        let start = self.next()?.1;
        self.expect(b'(')?;
        // Either `for (a = list)` or the C style `for (a = 0; cond; a = next)`.
        let init = self.arguments()?;
        if !self.accept(b';')? {
            self.expect(b')')?;
            let (body, end) = self.any_element()?;
            return Ok(Element::Comprehension(self.node(ExprKind::LcFor(init, body), start.to(end))));
        }
        let cond = self.expr()?.0;
        self.expect(b';')?;
        let next = self.arguments()?;
        self.expect(b')')?;
        let (body, end) = self.any_element()?;
        let kind = ExprKind::LcForC { init, cond, next, body };
        Ok(Element::Comprehension(self.node(kind, start.to(end))))
    }
}
