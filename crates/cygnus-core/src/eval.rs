//! Evaluation of expressions.

use crate::ast::{Assignment, BinaryOp, Call, Expr, ExprKind, ExprRef, Literal, UnaryOp};
use crate::context::{Callable, Context, CtxRef, Frame, Seen, Session, Stop};
use crate::diag::{Group, HardWarning, Put};
use crate::features::Feature;
use crate::location::Location;
use crate::params::Args;
use crate::value::{chars, Function, List, Order, Range, TooDeep, Value, MAX_LOOP_STEPS};
use crate::{cat, stack, Name};
use std::rc::Rc;

const TAIL_CALL_LIMIT: u32 = 1_000_000;

/// The outcome of one step of a tail call.
enum Step<'s> {
    Done(Value),
    /// Go on with an expression, in a new context if there is one. The flag
    /// tells that it is the body of the function just called.
    Next(ExprRef, Option<Frame<'s>>, bool),
}

/// The value a literal stands for.
fn literal(l: &Literal) -> Value {
    match l {
        Literal::Undef => Value::UNDEF,
        Literal::Bool(b) => Value::Bool(*b),
        Literal::Number(n) => Value::Number(*n),
        Literal::String(s) => Value::String(s.clone()),
    }
}

impl Session {
    /// Turns running out of stack while printing a value into an error.
    pub fn deep(&self, r: Result<Vec<u8>, TooDeep>) -> Result<Vec<u8>, Stop> {
        r.map_err(|_| {
            // Only warnings can fail.
            let _ = self.log(Group::Error, &Location::none(), cat!(crate::value::TOO_DEEP));
            Stop::new()
        })
    }

    /// Reports why an operation has no result.
    fn checked(&self, mut v: Value, loc: &Location) -> Result<Value, Stop> {
        if let Value::Undef(reasons) = &mut v {
            if !reasons.is_empty() {
                let text = std::mem::take(reasons).join(&b"\n\t"[..]);
                self.warn(loc, text)?;
            }
        }
        Ok(v)
    }

    pub fn eval(&self, e: &ExprRef, ctx: &CtxRef) -> Result<Value, Stop> {
        Ok(match &e.kind {
            ExprKind::Literal(l) => literal(l),
            ExprKind::Lookup(name) => self.variable(name, ctx, &e.loc)?,
            ExprKind::Call(call) => self.eval_call(e, call, ctx)?,
            ExprKind::Binary(op, a, b) => self.eval_binary(*op, a, b, ctx, &e.loc)?,
            ExprKind::Unary(op, x) => {
                let v = self.eval(x, ctx)?;
                match op {
                    UnaryOp::Not => Value::Bool(!v.truthy()),
                    UnaryOp::Negate => self.checked(v.negate(), &e.loc)?,
                    UnaryOp::BinaryNot => self.checked(v.bit_not(), &e.loc)?,
                }
            }
            ExprKind::Ternary(c, a, b) => {
                let branch = if self.eval(c, ctx)?.truthy() { a } else { b };
                self.eval(branch, ctx)?
            }
            ExprKind::Index(a, i) => {
                let (a, i) = (self.eval(a, ctx)?, self.eval(i, ctx)?);
                a.index(&i)
            }
            ExprKind::Member(x, name) => member(&self.eval(x, ctx)?, name),
            ExprKind::Vector(items) => {
                let mut out = List(Vec::with_capacity(items.len()));
                for i in items {
                    out.push(self.eval(i, ctx)?);
                }
                Value::Vector(Rc::new(out))
            }
            ExprKind::Range { begin, step, end } => self.eval_range(e, begin, step.as_ref(), end, ctx)?,
            ExprKind::Function(def) => {
                self.capture(ctx);
                Value::Function(Rc::new(Function { ctx: ctx.clone(), def: def.clone() }))
            }
            ExprKind::Assert(args, next) => {
                self.assert(args, &e.loc, ctx)?;
                self.eval_optional(next.as_ref(), ctx)?
            }
            ExprKind::Echo(args, next) => {
                self.echo(&self.arguments(args, ctx)?)?;
                self.eval_optional(next.as_ref(), ctx)?
            }
            ExprKind::Let(a, body) | ExprKind::LcLet(a, body) => {
                let frame = self.let_context(a, &e.loc, ctx)?;
                self.eval(body, &frame.ctx)?
            }
            ExprKind::LcIf(c, a, b) => {
                if self.eval(c, ctx)?.truthy() {
                    self.eval(a, ctx)?
                } else if let Some(b) = b {
                    self.eval(b, ctx)?
                } else {
                    Value::Embedded(Rc::default())
                }
            }
            ExprKind::LcEach(x) => {
                let v = self.eval(x, ctx)?;
                self.each(v, &e.loc)?
            }
            ExprKind::LcFor(a, body) => {
                let mut out = List::default();
                self.for_each(a, &e.loc, ctx, &mut |c| {
                    out.push(self.eval(body, c)?);
                    Ok(())
                })?;
                Value::Embedded(Rc::new(out))
            }
            ExprKind::LcForC { init, cond, next, body } => {
                self.eval_c_style_for(&e.loc, init, cond, next, body, ctx)?
            }
        })
    }

    fn eval_optional(&self, e: Option<&ExprRef>, ctx: &CtxRef) -> Result<Value, Stop> {
        e.map_or(Ok(Value::UNDEF), |e| self.eval(e, ctx))
    }

    #[inline(never)]
    fn eval_binary(&self, op: BinaryOp, a: &ExprRef, b: &ExprRef, ctx: &CtxRef, loc: &Location) -> Result<Value, Stop> {
        let a = self.eval(a, ctx)?;
        match op {
            BinaryOp::LogicalAnd if !a.truthy() => return Ok(Value::Bool(false)),
            BinaryOp::LogicalOr if a.truthy() => return Ok(Value::Bool(true)),
            _ => {}
        }
        let b = self.eval(b, ctx)?;
        let v = match op {
            BinaryOp::LogicalAnd | BinaryOp::LogicalOr => Value::Bool(b.truthy()),
            BinaryOp::Exponent => a.power(&b),
            BinaryOp::Multiply => a.multiply(&b)?,
            BinaryOp::Divide => a.divide(&b),
            BinaryOp::Modulo => a.modulo(&b),
            BinaryOp::Plus => a.add(&b),
            BinaryOp::Minus => a.subtract(&b),
            BinaryOp::Less => a.compare(&b, Order::Less),
            BinaryOp::LessEqual => a.compare(&b, Order::LessEqual),
            BinaryOp::Greater => a.compare(&b, Order::Greater),
            BinaryOp::GreaterEqual => a.compare(&b, Order::GreaterEqual),
            BinaryOp::Equal => a.equals(&b),
            BinaryOp::NotEqual => a.not_equals(&b),
            BinaryOp::BinaryOr => a.bit_or(&b),
            BinaryOp::BinaryAnd => a.bit_and(&b),
            BinaryOp::ShiftLeft => a.shift(&b, true),
            BinaryOp::ShiftRight => a.shift(&b, false),
        };
        self.checked(v, loc)
    }

    #[inline(never)]
    fn eval_range(&self, e: &Expr, begin: &ExprRef, step: Option<&ExprRef>, end: &ExprRef, ctx: &CtxRef) -> Result<Value, Stop> {
        let b = self.eval(begin, ctx)?;
        let n = self.eval(end, ctx)?;
        let (Value::Number(begin), Value::Number(end)) = (&b, &n) else {
            self.warn(&e.loc, cat!("Unable to convert [", b.shown(), ":...:", n.shown(), "] to a range"))?;
            return Ok(Value::UNDEF);
        };
        let mut by = 1.0;
        if let Some(step) = step {
            let s = self.eval(step, ctx)?;
            let Value::Number(s) = s else {
                self.warn(&e.loc, cat!("Unable to convert [...:", s.shown(), ":...] to a step value"))?;
                return Ok(Value::UNDEF);
            };
            by = s;
        }
        if e.is_literal() {
            if by > 0.0 && end < begin {
                self.warn(&e.loc, cat!("begin is greater than the end, but step is positive"))?;
            } else if by < 0.0 && end > begin {
                self.warn(&e.loc, cat!("begin is smaller than the end, but step is negative"))?;
            }
        }
        Ok(Value::Range(Range { begin: *begin, step: by, end: *end }))
    }

    pub fn echo(&self, args: &Args) -> Result<(), Stop> {
        let mut text = Vec::new();
        for (i, (name, v)) in args.iter().enumerate() {
            if i > 0 {
                ", ".put(&mut text);
            }
            if !name.is_empty() {
                text.extend(cat!(name, " = "));
            }
            text.extend(self.deep(v.echo_text())?);
        }
        Ok(self.log(Group::Echo, &Location::none(), text)?)
    }

    pub fn assert(&self, args: &[Assignment], loc: &Location, ctx: &CtxRef) -> Result<(), Stop> {
        let p = self.parameters(self.arguments(args, ctx)?, loc, &["condition"], &["message"])?;
        if p.get("condition").truthy() {
            return Ok(());
        }
        let condition = args.iter().find(|a| a.name.is_empty() || &*a.name == "condition").and_then(|a| a.expr.as_ref());
        let mut m = cat!("Assertion");
        if let Some(e) = condition {
            m.extend(cat!(" '", e, "'"));
        }
        " failed".put(&mut m);
        if let Some(v) = p.find("message") {
            m.extend(cat!(": ", v.shown()));
        }
        self.log(Group::Error, loc, m)?;
        Err(Stop::new())
    }

    fn assign(&self, list: &[Assignment], loc: &Location, target: &CtxRef) -> Result<(), Stop> {
        let mut seen = Seen::default();
        for a in list {
            let v = self.eval_optional(a.expr.as_ref(), target)?;
            if a.name.is_empty() {
                self.warn(loc, cat!("Assignment without variable name ", v.shown()))?;
            } else if !seen.insert(a.name.clone()) {
                self.warn(loc, cat!("Ignoring duplicate variable assignment \"", a.name, "\" = ", v.shown()))?;
            } else {
                target.set(a.name.clone(), v);
            }
        }
        Ok(())
    }

    /// Evaluates assignments one after the other in a new context.
    pub fn let_context(&self, list: &[Assignment], loc: &Location, ctx: &CtxRef) -> Result<Frame<'_>, Stop> {
        let frame = self.enter(Context::plain(ctx));
        self.assign(list, loc, &frame.ctx)?;
        Ok(frame)
    }

    /// Runs `body` for every combination of the loop variables' values.
    pub fn for_each(
        &self, list: &[Assignment], loc: &Location, ctx: &CtxRef, body: &mut dyn FnMut(&CtxRef) -> Result<(), Stop>,
    ) -> Result<(), Stop> {
        let Some((first, rest)) = list.split_first() else { return body(ctx) };
        let values = self.eval_optional(first.expr.as_ref(), ctx)?;
        let mut run = |v: Value| {
            let frame = self.enter(Context::plain(ctx));
            frame.ctx.set(first.name.clone(), v);
            self.for_each(rest, loc, &frame.ctx, body)
        };
        match values {
            Value::Range(r) => {
                if self.countable(&r, loc)? {
                    r.values().try_for_each(|n| run(Value::Number(n)))?;
                }
            }
            Value::Vector(v) => v.iter().try_for_each(|x| run(x.clone()))?,
            Value::Object(o) => o.keys.iter().try_for_each(|k| run(Value::String(k.clone())))?,
            Value::String(s) => chars(&s).try_for_each(|c| run(Value::String(Rc::from(c))))?,
            Value::Undef(_) => {}
            v => run(v)?,
        }
        Ok(())
    }

    fn countable(&self, r: &Range, loc: &Location) -> Result<bool, HardWarning> {
        let n = r.count();
        if n >= MAX_LOOP_STEPS {
            self.warn(loc, cat!("Bad range parameter in for statement: too many elements (", n, ")"))?;
        }
        Ok(n < MAX_LOOP_STEPS)
    }

    fn each(&self, v: Value, loc: &Location) -> Result<Value, Stop> {
        Ok(match v {
            Value::Range(r) => {
                let ok = self.countable(&r, loc)?;
                let items = if ok { r.values().map(Value::Number).collect() } else { Vec::new() };
                Value::Embedded(Rc::new(List(items)))
            }
            Value::Vector(v) => Value::Embedded(v),
            Value::Embedded(v) => {
                let mut out = List::default();
                for x in v.iter() {
                    out.push(self.each(x.clone(), loc)?);
                }
                Value::Embedded(Rc::new(out))
            }
            Value::String(s) => {
                Value::Embedded(Rc::new(List(chars(&s).map(|c| Value::String(Rc::from(c))).collect())))
            }
            Value::Undef(_) => Value::Embedded(Rc::default()),
            v => v,
        })
    }

    #[inline(never)]
    fn eval_c_style_for(
        &self, loc: &Location, init: &[Assignment], cond: &ExprRef, next: &[Assignment], body: &ExprRef, ctx: &CtxRef,
    ) -> Result<Value, Stop> {
        let mut out = List::default();
        let initial = self.let_context(init, loc, ctx)?;
        let mut current = self.enter(Context::plain(&initial.ctx));
        let mut count = 0;
        while self.eval(cond, &current.ctx)?.truthy() {
            out.push(self.eval(body, &current.ctx)?);
            if count == MAX_LOOP_STEPS {
                self.log(Group::Error, loc, cat!("For loop counter exceeded limit"))?;
                return Err(Stop::new());
            }
            count += 1;
            let newer = self.let_context(next, loc, &current.ctx)?;
            current.replace(newer);
            // The new variables replace all the old ones, so the previous
            // iteration need not stay reachable.
            current.ctx.set_parent(&initial.ctx);
        }
        Ok(Value::Embedded(Rc::new(out)))
    }

    #[inline(never)]
    fn recursion(&self, what: &str, name: &str, loc: &Location) -> Stop {
        // Only warnings can fail.
        let _ = self.log(Group::Error, loc, cat!("Recursion detected calling ", what, " '", name, "'"));
        Stop::new()
    }

    /// The error for running out of stack in a module.
    pub fn module_recursion(&self, name: &str, loc: &Location) -> Stop {
        self.recursion("module", name, loc)
    }

    /// Calls a function. Whatever is in tail position is evaluated in a loop,
    /// so tail recursion does not use up the stack.
    #[inline(never)]
    fn eval_call(&self, e: &ExprRef, call: &Call, ctx: &CtxRef) -> Result<Value, Stop> {
        if stack::exhausted() {
            return Err(self.recursion("function", &call.name, &e.loc));
        }
        let mut frame = self.enter(ctx.clone());
        let mut expr = e.clone();
        let mut active = e.clone();
        let mut depth = 0;
        loop {
            let step = self.step(&expr, &frame.ctx).and_then(|step| {
                if let Step::Next(body, new, true) = &step {
                    active = expr.clone();
                    if depth == TAIL_CALL_LIMIT {
                        let _ = new;
                        return Err(self.recursion("function", call_name(&active), &body.loc));
                    }
                    depth += 1;
                }
                Ok(step)
            });
            match step {
                Ok(Step::Done(v)) => return Ok(v),
                Ok(Step::Next(next, new, _)) => {
                    expr = next;
                    if let Some(new) = new {
                        frame.replace(new);
                    }
                }
                Err(mut stop) => {
                    stop.log(&active.loc, &self.doc_root, cat!("called by '", call_name(&active), "'"));
                    stop.frame_done();
                    return Err(stop);
                }
            }
        }
    }

    fn step(&self, e: &ExprRef, ctx: &CtxRef) -> Result<Step<'_>, Stop> {
        let next = |e: Option<&ExprRef>| e.map_or(Step::Done(Value::UNDEF), |e| Step::Next(e.clone(), None, false));
        Ok(match &e.kind {
            ExprKind::Ternary(c, a, b) => next(Some(if self.eval(c, ctx)?.truthy() { a } else { b })),
            ExprKind::Assert(args, then) => {
                self.assert(args, &e.loc, ctx)?;
                next(then.as_ref())
            }
            ExprKind::Echo(args, then) => {
                self.echo(&self.arguments(args, ctx)?)?;
                next(then.as_ref())
            }
            ExprKind::Let(a, body) => {
                let frame = self.enter(Context::plain(ctx));
                frame.ctx.copy_special(ctx);
                self.assign(a, &e.loc, &frame.ctx)?;
                Step::Next(body.clone(), Some(frame), false)
            }
            ExprKind::Call(call) => self.step_call(e, call, ctx)?,
            _ => Step::Done(self.eval(e, ctx)?),
        })
    }

    #[inline(never)]
    fn step_call(&self, e: &ExprRef, call: &Call, ctx: &CtxRef) -> Result<Step<'_>, Stop> {
        let callable = if call.by_name {
            self.function(&call.name, ctx, &e.loc)?
        } else {
            match self.eval(&call.callee, ctx)? {
                Value::Function(f) => Some(Callable::Value(f)),
                v => {
                    self.warn(&e.loc, cat!("Can't call function on ", v.type_name()))?;
                    None
                }
            }
        };
        let (defining, parameters, body) = match &callable {
            None => return Ok(Step::Done(Value::UNDEF)),
            Some(Callable::Builtin(b)) => return Ok(Step::Done(b.call(self, call, &e.loc, ctx)?)),
            Some(Callable::User(ctx, f)) => (ctx, &f.parameters, &f.body),
            Some(Callable::Value(f)) => (&f.ctx, &f.def.parameters, &f.def.body),
        };
        let frame = self.enter(Context::plain(defining));
        frame.ctx.copy_special(ctx);
        let args = self.arguments(&call.arguments, ctx)?;
        self.bind_user(&frame.ctx, args, &e.loc, parameters, defining)?;
        Ok(Step::Next(body.clone(), Some(frame), true))
    }
}

fn call_name(e: &Expr) -> &str {
    if let ExprKind::Call(c) = &e.kind { &c.name } else { "" }
}

fn member(v: &Value, name: &Name) -> Value {
    let at = |i: usize| v.index(&Value::Number(i as f64));
    match v {
        Value::Vector(_) => {
            let swizzle = Feature::VectorSwizzle.enabled();
            let indices = |set: &str| name.chars().map(|c| set.find(c)).collect::<Option<Vec<_>>>();
            if swizzle && (1..=4).contains(&name.len()) {
                match indices("xyzw").or_else(|| indices("rgba")).as_deref() {
                    Some([i]) => return at(*i),
                    Some(many) => return Value::list(many.iter().map(|i| at(*i)).collect()),
                    None => {}
                }
            }
            match &**name {
                "x" => at(0),
                "y" => at(1),
                "z" => at(2),
                _ => Value::UNDEF,
            }
        }
        Value::Range(r) => match &**name {
            "begin" => Value::Number(r.begin),
            "step" => Value::Number(r.step),
            "end" => Value::Number(r.end),
            _ => Value::UNDEF,
        },
        Value::Object(o) => o.get(name.as_bytes()).cloned().unwrap_or(Value::UNDEF),
        _ => Value::UNDEF,
    }
}
