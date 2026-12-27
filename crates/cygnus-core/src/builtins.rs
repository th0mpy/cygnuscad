//! The builtin functions.

use crate::ast::{Call, ExprKind};
use crate::context::{Context, CtxRef, Session, Stop};
use crate::curve::Discretizer;
use crate::json::{self, Json};
use crate::location::Location;
use crate::params::{Args, THIS_CONTEXT};
use crate::value::{char_count, chars, Function, List, Object, Value, MAX_LOOP_STEPS};
use crate::{cat, dxf_dim, fileutils, math, text};
use std::cell::RefCell;
use std::rc::Rc;

type Eager = fn(&Env, Args) -> Result<Value, Stop>;

enum Run {
    /// One number in, one number out.
    Math(fn(f64) -> f64),
    Math2(fn(f64, f64) -> f64),
    /// Tests a single value.
    Is(fn(&Value) -> bool),
    Eager(Eager),
    /// Looks at its arguments before they are evaluated.
    Lazy(fn(&Env, &Call, &CtxRef) -> Result<Value, Stop>),
}

pub struct Builtin {
    pub name: &'static str,
    run: Run,
}

/// Where a builtin is being called.
pub struct Env<'s> {
    pub session: &'s Session,
    pub loc: &'s Location,
    pub name: &'static str,
}

const fn b(name: &'static str, run: Run) -> Builtin {
    Builtin { name, run }
}

/// Sorted by name.
pub static BUILTINS: &[Builtin] = &[
    b("abs", Run::Math(f64::abs)),
    b("acos", Run::Math(math::acos)),
    b("asin", Run::Math(math::asin)),
    b("atan", Run::Math(math::atan)),
    b("atan2", Run::Math2(math::atan2)),
    b("ceil", Run::Math(f64::ceil)),
    b("chr", Run::Eager(chr)),
    b("concat", Run::Eager(concat)),
    b("cos", Run::Math(math::cos)),
    b("cross", Run::Eager(cross)),
    b("dxf_cross", Run::Eager(dxf_dim::cross)),
    b("dxf_dim", Run::Eager(dxf_dim::dim)),
    b("exp", Run::Math(f64::exp)),
    b("floor", Run::Math(f64::floor)),
    b("fontmetrics", Run::Eager(text::fontmetrics)),
    b("fragments", Run::Eager(fragments)),
    b("has_key", Run::Eager(has_key)),
    b("import", Run::Eager(import)),
    b("is_bool", Run::Is(|v| matches!(v, Value::Bool(_)))),
    b("is_function", Run::Is(|v| matches!(v, Value::Function(_)))),
    b("is_list", Run::Is(|v| matches!(v, Value::Vector(_)))),
    b("is_num", Run::Is(|v| v.number().is_some_and(|n| !n.is_nan()))),
    b("is_object", Run::Is(|v| matches!(v, Value::Object(_)))),
    b("is_string", Run::Is(|v| matches!(v, Value::String(_)))),
    b("is_undef", Run::Lazy(is_undef)),
    b("len", Run::Eager(len)),
    b("ln", Run::Math(f64::ln)),
    b("log", Run::Eager(log)),
    b("lookup", Run::Eager(lookup)),
    b("max", Run::Eager(|e, a| extreme(e, a, |x, best| best < x))),
    b("min", Run::Eager(|e, a| extreme(e, a, |x, best| x < best))),
    b("norm", Run::Eager(norm)),
    b("object", Run::Lazy(object)),
    b("ord", Run::Eager(ord)),
    b("parent_module", Run::Eager(parent_module)),
    b("pow", Run::Math2(f64::powf)),
    b("rands", Run::Eager(rands)),
    b("round", Run::Math(f64::round)),
    b("search", Run::Eager(search)),
    b("sign", Run::Math(|x| if x < 0.0 { -1.0 } else if x > 0.0 { 1.0 } else { 0.0 })),
    b("sin", Run::Math(math::sin)),
    b("sqrt", Run::Math(f64::sqrt)),
    b("str", Run::Eager(str_)),
    b("tan", Run::Math(math::tan)),
    b("textmetrics", Run::Eager(text::textmetrics)),
    b("version", Run::Eager(|_, _| Ok(version()))),
    b("version_num", Run::Eager(version_num)),
];

pub fn find(name: &str) -> Option<&'static Builtin> {
    BUILTINS.binary_search_by(|b| b.name.cmp(name)).ok().map(|i| &BUILTINS[i])
}

impl Builtin {
    pub fn call(&self, session: &Session, call: &Call, loc: &Location, ctx: &CtxRef) -> Result<Value, Stop> {
        let env = Env { session, loc, name: self.name };
        let args = match self.run {
            Run::Lazy(f) => return f(&env, call, ctx),
            _ => session.arguments(&call.arguments, ctx)?,
        };
        match self.run {
            Run::Math(f) => {
                let ok = env.types(&args, &["number"])?;
                Ok(if ok { Value::Number(f(args[0].1.to_f64())) } else { Value::UNDEF })
            }
            Run::Math2(f) => {
                let ok = env.types(&args, &["number", "number"])?;
                Ok(if ok { Value::Number(f(args[0].1.to_f64(), args[1].1.to_f64())) } else { Value::UNDEF })
            }
            Run::Is(f) => Ok(if env.count(&args, 1)? { Value::Bool(f(&args[0].1)) } else { Value::UNDEF }),
            Run::Eager(f) => f(&env, args),
            Run::Lazy(_) => unreachable!("handled above"),
        }
    }
}

impl Env<'_> {
    pub fn warn(&self, msg: Vec<u8>) -> Result<(), Stop> {
        Ok(self.session.warn(self.loc, msg)?)
    }

    fn count(&self, args: &Args, n: usize) -> Result<bool, Stop> {
        if args.len() != n {
            self.session.count_warning(self.name, args.len(), &n.to_string(), self.loc)?;
        }
        Ok(args.len() == n)
    }

    fn mismatch(&self, what: &str, i: usize, v: &Value, expected: &str) -> Result<(), Stop> {
        self.session.convert_warning(self.name, cat!(what, " ", i), v, expected, self.loc)
    }

    /// Whether the arguments have exactly these types, with a warning if not.
    fn types(&self, args: &Args, types: &[&str]) -> Result<bool, Stop> {
        if !self.count(args, types.len())? {
            return Ok(false);
        }
        for (i, (a, t)) in args.iter().zip(types).enumerate() {
            if a.1.type_name() != *t {
                self.mismatch("argument", i, &a.1, t)?;
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Where a file named in the source is.
    pub fn file(&self, name: &[u8]) -> String {
        fileutils::lookup(&String::from_utf8_lossy(name), &self.loc.path)
    }
}

fn extreme(env: &Env, args: Args, better: fn(f64, f64) -> bool) -> Result<Value, Stop> {
    let positional: Vec<Value>;
    let (what, values) = match args.as_slice() {
        [] => {
            env.session.count_warning(env.name, 0, "at least 1", env.loc)?;
            return Ok(Value::UNDEF);
        }
        [(_, Value::Vector(v))] => {
            if v.is_empty() {
                env.session.count_warning(env.name, 0, "at least 1 vector element", env.loc)?;
                return Ok(Value::UNDEF);
            }
            ("vector element", &v[..])
        }
        _ => {
            positional = args.iter().map(|a| a.1.clone()).collect();
            ("argument", positional.as_slice())
        }
    };
    let mut best = None;
    for (i, v) in values.iter().enumerate() {
        let Some(n) = v.number() else {
            env.mismatch(what, i, v, "number")?;
            return Ok(Value::UNDEF);
        };
        if best.is_none_or(|b| better(n, b)) {
            best = Some(n);
        }
    }
    Ok(best.map_or(Value::UNDEF, Value::Number))
}

fn rands(env: &Env, args: Args) -> Result<Value, Stop> {
    thread_local!(static RANDOM: RefCell<math::Random> = RefCell::new({
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        math::Random::new(now.subsec_nanos() ^ now.as_secs() as u32 ^ std::process::id())
    }));
    if !(3..=4).contains(&args.len()) {
        env.session.count_warning(env.name, args.len(), "3 or 4", env.loc)?;
        return Ok(Value::UNDEF);
    }
    if !env.types(&args, &["number"; 4][..args.len()])? {
        return Ok(Value::UNDEF);
    }
    let arg = |i: usize| args[i].1.to_f64();
    let none = Location::none();
    let limit = |v: f64, name: &str, instead: f64| -> Result<f64, Stop> {
        if v.is_finite() {
            return Ok(v);
        }
        env.warn(cat!("rands() range ", name, " cannot be infinite"))?;
        env.session.warn(&none, cat!("resetting to ", format!("{instead:.6}")))?;
        Ok(instead)
    };
    let mut min = limit(arg(0), "min", -f64::MAX / 2.0)?;
    let mut max = limit(arg(1), "max", f64::MAX / 2.0)?;
    if max < min {
        (min, max) = (max, min);
    }
    let mut count = arg(2).abs();
    if !count.is_finite() {
        env.warn(cat!("rands() cannot create an infinite number of results"))?;
        env.session.warn(&none, cat!("resetting number of results to 1"))?;
        count = 1.0;
    }
    if count >= MAX_LOOP_STEPS as f64 {
        env.warn(cat!("rands() can't create more than ", MAX_LOOP_STEPS - 1, " results"))?;
        return Ok(Value::UNDEF);
    }
    RANDOM.with(|r| {
        let mut r = r.borrow_mut();
        if args.len() > 3 {
            *r = math::Random::new(math::hash_float(arg(3)));
        }
        let mut next = || if min >= max { min } else { r.uniform(min, max) };
        Ok(Value::list((0..count as usize).map(|_| Value::Number(next())).collect()))
    })
}

fn len(env: &Env, args: Args) -> Result<Value, Stop> {
    let n = match args.as_slice() {
        [(_, Value::Vector(v))] => v.len(),
        [(_, Value::Object(o))] => o.keys.len(),
        [(_, Value::String(s))] => char_count(s),
        _ => {
            env.types(&args, &["string"])?;
            return Ok(Value::UNDEF);
        }
    };
    Ok(Value::Number(n as f64))
}

fn log(env: &Env, args: Args) -> Result<Value, Stop> {
    let types = if args.len() == 1 { &["number"][..] } else { &["number", "number"] };
    if !env.types(&args, types)? {
        return Ok(Value::UNDEF);
    }
    let base = if args.len() == 1 { 10.0 } else { args[0].1.to_f64() };
    let x = args[args.len() - 1].1.to_f64();
    Ok(Value::Number(if base == 10.0 {
        x.log10()
    } else if base == 2.0 {
        x.log2()
    } else {
        x.ln() / base.ln()
    }))
}

fn str_(env: &Env, args: Args) -> Result<Value, Stop> {
    let mut out = Vec::new();
    for a in &args {
        out.extend(env.session.deep(a.1.text())?);
    }
    Ok(Value::bytes(out))
}

fn chr(_: &Env, args: Args) -> Result<Value, Stop> {
    let mut out = Vec::new();
    for a in &args {
        a.1.chr(&mut out)?;
    }
    Ok(Value::bytes(out))
}

fn ord(env: &Env, args: Args) -> Result<Value, Stop> {
    if !env.types(&args, &["string"])? {
        return Ok(Value::UNDEF);
    }
    let Value::String(s) = &args[0].1 else { return Ok(Value::UNDEF) };
    match std::str::from_utf8(s) {
        Ok(t) => Ok(t.chars().next().map_or(Value::UNDEF, |c| Value::Number(c as u32 as f64))),
        Err(_) => {
            env.warn(cat!("ord() argument '", s, "' is not a valid utf8 string"))?;
            Ok(Value::UNDEF)
        }
    }
}

fn concat(_: &Env, args: Args) -> Result<Value, Stop> {
    let mut out = List::default();
    for (_, v) in args {
        out.push(if let Value::Vector(v) = v { Value::Embedded(v) } else { v });
    }
    Ok(Value::Vector(Rc::new(out)))
}

const OBJECT_HELP: &str = "In an unnamed list, entries must be [key,value] to set or [key] to delete. The key must be <string>.";

/// Adds an unnamed argument of `object()`.
fn merge(target: &mut Object, v: &Value, index: usize) -> Result<(), String> {
    let list = match v {
        Value::Object(o) => {
            o.keys.iter().zip(&o.values).for_each(|(k, v)| target.set(k, v.clone()));
            return Ok(());
        }
        Value::Vector(v) => v,
        v => {
            let t = v.type_name();
            return Err(format!(
                "object(Argument {index} <{t}>) An unnamed argument must be either <object> or <list>, it is <{t}>. "
            ));
        }
    };
    for (i, member) in list.iter().enumerate() {
        let at = format!("Argument {index} [Element {i} ");
        let Value::Vector(entry) = member else {
            let t = member.type_name();
            return Err(format!("object( {at}<{t}>] ) Entry type is not a list, it is <{t}>. {OBJECT_HELP}"));
        };
        match &entry[..] {
            [] => return Err(format!("object({at}[]]) Entry is empty. {OBJECT_HELP}")),
            [Value::String(k)] => target.remove(k),
            [Value::String(k), v] => target.set(k, v.clone()),
            [k] | [k, _] => {
                let (t, more) = (k.type_name(), if entry.len() == 1 { "" } else { ",value" });
                return Err(format!(
                    "object({at}[<{t}>{more}]]) The key of the entry is not <string> but <{t}>. {OBJECT_HELP}"
                ));
            }
            _ => {
                let n = entry.len();
                return Err(format!(
                    "object({at}[...]]) Entry length is {n}, must be 1 [key] or 2 [key,value]. {OBJECT_HELP}"
                ));
            }
        }
    }
    Ok(())
}

fn object(env: &Env, call: &Call, ctx: &CtxRef) -> Result<Value, Stop> {
    let mut o = Object::default();
    for (i, a) in call.arguments.iter().enumerate() {
        let v = match &a.expr {
            Some(e) => env.session.eval(e, ctx)?,
            None => Value::UNDEF,
        };
        if !a.name.is_empty() {
            o.set(a.name.as_bytes(), v);
        } else if let Err(e) = merge(&mut o, &v, i) {
            env.warn(e.clone().into_bytes())?;
            return Ok(Value::Undef(vec![e.into_bytes()]));
        }
    }
    // Functions with a parameter called "this" become methods.
    let mut methods = Vec::new();
    for v in &mut o.values {
        let Value::Function(f) = v else { continue };
        if !f.def.parameters.iter().any(|p| &*p.name == "this") {
            continue;
        }
        let outer = if f.ctx.has_local(THIS_CONTEXT) { f.ctx.parent() } else { None };
        let inner = Context::plain(outer.as_ref().unwrap_or(&f.ctx));
        env.session.capture(&inner);
        let method = Function { ctx: inner.clone(), def: f.def.clone() };
        methods.push(inner);
        *v = Value::Function(Rc::new(method));
    }
    let result = Value::Object(Rc::new(o));
    for m in methods {
        m.set(Rc::from(THIS_CONTEXT), result.clone());
    }
    Ok(result)
}

fn has_key(env: &Env, args: Args) -> Result<Value, Stop> {
    if !env.types(&args, &["object", "string"])? {
        return Ok(Value::UNDEF);
    }
    let (Value::Object(o), Value::String(k)) = (&args[0].1, &args[1].1) else { return Ok(Value::UNDEF) };
    Ok(Value::Bool(o.get(k).is_some()))
}

fn lookup(env: &Env, args: Args) -> Result<Value, Stop> {
    if !env.types(&args, &["number", "vector"])? {
        return Ok(Value::UNDEF);
    }
    let p = args[0].1.to_f64();
    if !p.is_finite() {
        env.warn(cat!("lookup(", args[0].1.shown(), ", ...) first argument is not a number"))?;
        return Ok(Value::UNDEF);
    }
    let table = args[1].1.items();
    let Some(first) = table.first().and_then(Value::vec2) else { return Ok(Value::UNDEF) };
    let (mut low, mut high) = (first, first);
    for this in table[1..].iter().filter_map(Value::vec2) {
        if this[0] <= p && (this[0] > low[0] || low[0] > p) {
            low = this;
        }
        if this[0] >= p && (this[0] < high[0] || high[0] < p) {
            high = this;
        }
    }
    Ok(Value::Number(if p <= low[0] {
        high[1]
    } else if p >= high[0] {
        low[1]
    } else {
        let f = (p - low[0]) / (high[0] - low[0]);
        high[1] * f + low[1] * (1.0 - f)
    }))
}

fn search(env: &Env, args: Args) -> Result<Value, Stop> {
    if !(2..=4).contains(&args.len()) {
        env.session.count_warning(env.name, args.len(), "between 2 and 4", env.loc)?;
        return Ok(Value::UNDEF);
    }
    let (find, table) = (&args[0].1, &args[1].1);
    let limit = args.get(2).map_or(1, |a| a.1.to_f64() as u32) as usize;
    let column = args.get(3).map_or(0, |a| a.1.to_f64() as u32) as usize;
    let same = |v: &Value, entry: &Value| {
        column == 0 && v.equals(entry).truthy()
            || entry.items().get(column).is_some_and(|e| v.equals(e).truthy())
    };
    let position = |i: usize| Value::Number(i as f64);
    let first_n = |hits: &mut dyn Iterator<Item = usize>| -> Vec<Value> {
        hits.take(if limit == 0 { usize::MAX } else { limit }).map(position).collect()
    };

    let mut out: Vec<Value> = Vec::new();
    match find {
        Value::Number(_) => {
            out = first_n(&mut table.items().iter().enumerate().filter(|e| same(find, e.1)).map(|e| e.0));
        }
        Value::Vector(wanted) => {
            for w in wanted.iter() {
                let mut hits = first_n(&mut table.items().iter().enumerate().filter(|e| same(w, e.1)).map(|e| e.0));
                if limit == 1 && hits.len() == 1 {
                    out.append(&mut hits);
                } else {
                    out.push(Value::list(hits));
                }
            }
        }
        Value::String(wanted) => {
            let letters: Option<Vec<&[u8]>> = match table {
                Value::String(t) => Some(chars(t).collect()),
                _ => None,
            };
            for w in chars(wanted) {
                let mut hits = Vec::new();
                if let Some(letters) = &letters {
                    hits = first_n(&mut letters.iter().enumerate().filter(|e| *e.1 == w).map(|e| e.0));
                } else {
                    for (i, entry) in table.items().iter().enumerate() {
                        let Some(e) = entry.items().get(column) else {
                            env.warn(cat!(
                                "Invalid entry in search vector at index ", i,
                                ", required number of values in the entry: ", column + 1,
                                ". Invalid entry: ", entry.shown()
                            ))?;
                            return Ok(Value::list(Vec::new()));
                        };
                        let Value::String(s) = e else { continue };
                        if chars(s).next() == Some(w) {
                            hits.push(position(i));
                            if hits.len() == limit {
                                break;
                            }
                        }
                    }
                }
                if limit == 1 {
                    out.append(&mut hits);
                } else {
                    out.push(Value::list(hits));
                }
            }
        }
        _ => return Ok(Value::UNDEF),
    }
    Ok(Value::list(out))
}

fn version() -> Value {
    Value::numbers(&crate::VERSION.map(f64::from))
}

fn version_num(_: &Env, args: Args) -> Result<Value, Stop> {
    let v = args.into_iter().next().map_or_else(version, |a| a.1);
    Ok(v.vec3_or(0.0).map_or(Value::UNDEF, |[y, m, d]| Value::Number(y * 10000.0 + m * 100.0 + d)))
}

fn parent_module(env: &Env, args: Args) -> Result<Value, Stop> {
    let n = if args.is_empty() {
        1
    } else if env.types(&args, &["number"])? {
        args[0].1.to_f64() as i32
    } else {
        return Ok(Value::UNDEF);
    };
    if n < 0 {
        env.warn(cat!("Negative parent module index (", n, ") not allowed"))?;
        return Ok(Value::UNDEF);
    }
    let name = env.session.module_names.borrow().iter().rev().nth(n as usize).cloned();
    match name {
        Some(name) => Ok(Value::str(&name)),
        None => {
            env.warn(cat!("Parent module index (", n, ") greater than the number of modules on the stack"))?;
            Ok(Value::UNDEF)
        }
    }
}

fn norm(env: &Env, args: Args) -> Result<Value, Stop> {
    if !env.types(&args, &["vector"])? {
        return Ok(Value::UNDEF);
    }
    let mut sum = 0.0;
    for v in args[0].1.items() {
        let Some(x) = v.number() else {
            env.warn(cat!("Incorrect arguments to norm()"))?;
            return Ok(Value::UNDEF);
        };
        sum += x * x;
    }
    Ok(Value::Number(sum.sqrt()))
}

fn cross(env: &Env, args: Args) -> Result<Value, Stop> {
    if !env.types(&args, &["vector", "vector"])? {
        return Ok(Value::UNDEF);
    }
    let (a, b) = (args[0].1.items(), args[1].1.items());
    let product = |i: usize, j: usize| a[i].to_f64() * b[j].to_f64() - a[j].to_f64() * b[i].to_f64();
    if a.len() == 2 && b.len() == 2 {
        return Ok(Value::Number(product(0, 1)));
    }
    let problem = if a.len() != 3 || b.len() != 3 {
        Some("Invalid vector size of parameter for cross()")
    } else {
        a.iter().zip(b).find_map(|(x, y)| match (x.number(), y.number()) {
            (Some(x), Some(y)) if x.is_nan() || y.is_nan() => Some("Invalid value (NaN) in parameter vector for cross()"),
            (Some(x), Some(y)) if x.is_infinite() || y.is_infinite() => Some("Invalid value (INF) in parameter vector for cross()"),
            (Some(_), Some(_)) => None,
            _ => Some("Invalid value in parameter vector for cross()"),
        })
    };
    if let Some(p) = problem {
        env.warn(p.into())?;
        return Ok(Value::UNDEF);
    }
    Ok(Value::numbers(&[product(1, 2), product(2, 0), product(0, 1)]))
}

fn fragments(env: &Env, args: Args) -> Result<Value, Stop> {
    let mut p = env.session.parameters(args, env.loc, &["r"], &["d"])?;
    p.caller = env.name;
    let r = p.radius("d", "r", false)?.map_or(1.0, |r| r.0);
    Ok(Value::Number(Discretizer::new(&p)?.circle(r) as f64))
}

fn is_undef(env: &Env, call: &Call, ctx: &CtxRef) -> Result<Value, Stop> {
    let [a] = call.arguments.as_slice() else {
        env.session.count_warning(env.name, call.arguments.len(), "1", env.loc)?;
        return Ok(Value::UNDEF);
    };
    let Some(e) = &a.expr else { return Ok(Value::Bool(true)) };
    // An unknown variable is no reason for a warning here.
    if let ExprKind::Lookup(name) = &e.kind {
        return Ok(Value::Bool(env.session.find_variable(name, ctx).is_none_or(|v| v.is_undef())));
    }
    Ok(Value::Bool(env.session.eval(e, ctx)?.is_undef()))
}

fn from_json(j: &Json) -> Value {
    match j {
        Json::Null => Value::UNDEF,
        Json::Bool(b) => Value::Bool(*b),
        Json::Number(n, _) => Value::Number(*n),
        Json::String(s) => Value::String(s.clone()),
        Json::Array(items) => Value::list(items.iter().map(from_json).collect()),
        Json::Object(items) => {
            let mut sorted: Vec<_> = items.iter().collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            let mut o = Object::default();
            sorted.into_iter().for_each(|(k, v)| o.set(k, from_json(v)));
            Value::Object(Rc::new(o))
        }
    }
}

fn import(env: &Env, args: Args) -> Result<Value, Stop> {
    let p = env.session.parameters(args, env.loc, &[], &["file", "type"])?;
    let mut kind = p.string("type", "");
    let raw = p.string("file", "");
    let file = env.file(&raw);
    if !file.is_empty() {
        env.session.depends_on(file.clone());
    }
    if kind.is_empty() {
        let ext = fileutils::extension(&file).to_ascii_lowercase();
        if ext.is_empty() {
            env.warn(cat!("No file extension or type while trying to import '", raw, "'"))?;
            return Ok(Value::UNDEF);
        }
        if ext != "json" {
            env.warn(cat!("Unsupported file extension '.", ext, "' while trying to import '", raw, "'"))?;
            return Ok(Value::UNDEF);
        }
        kind = b"json".to_vec();
    }
    if kind != b"json" {
        env.warn(cat!("Unsupported file type '", kind, "' while trying to import '", raw, "'"))?;
        return Ok(Value::UNDEF);
    }
    let shown = fileutils::uncomplete(&file, &env.session.doc_root);
    let Ok(text) = std::fs::read(&file) else {
        env.warn(cat!("Could not read file '", shown, "'"))?;
        return Ok(Value::UNDEF);
    };
    match json::parse(&text) {
        Ok(j) => Ok(from_json(&j)),
        Err(e) => {
            env.warn(cat!("Failed to parse file '", shown, "': ", e))?;
            Ok(Value::UNDEF)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted() {
        assert!(BUILTINS.is_sorted_by(|a, b| a.name < b.name));
        assert!(find("version_num").is_some());
    }
}
