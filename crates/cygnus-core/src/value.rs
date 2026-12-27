//! Runtime values and their operators.
//!
//! Operators never fail: like the original they yield an undefined value that
//! carries the reason, which the evaluator then reports with a location.

use crate::ast::{put_quoted, FunctionLiteral};
use crate::context::CtxRef;
use crate::diag::{self, Group, HardWarning, Put};
use crate::{cat, numfmt, stack, Bytes};
use std::collections::HashMap;
use std::rc::Rc;

/// Largest number of steps for `children()` and `chr()`.
pub const MAX_RANGE_STEPS: u32 = 10_000;
/// Largest number of steps for loops and `rands()`.
pub const MAX_LOOP_STEPS: u32 = 1_000_000;

pub enum Value {
    /// Holds the reasons still to be reported, if any.
    Undef(Vec<Vec<u8>>),
    Bool(bool),
    Number(f64),
    String(Bytes),
    Vector(Rc<List>),
    /// Several elements to be spliced into the surrounding vector. Only list
    /// comprehensions produce these.
    Embedded(Rc<List>),
    Range(Range),
    Function(Rc<Function>),
    Object(Rc<Object>),
}

impl Clone for Value {
    /// A copy of an undefined value has no reasons, so each is reported once.
    fn clone(&self) -> Self {
        match self {
            Value::Undef(_) => Value::UNDEF,
            Value::Bool(b) => Value::Bool(*b),
            Value::Number(n) => Value::Number(*n),
            Value::String(s) => Value::String(s.clone()),
            Value::Vector(v) => Value::Vector(v.clone()),
            Value::Embedded(v) => Value::Embedded(v.clone()),
            Value::Range(r) => Value::Range(*r),
            Value::Function(f) => Value::Function(f.clone()),
            Value::Object(o) => Value::Object(o.clone()),
        }
    }
}

/// Elements of a vector.
#[derive(Clone, Default)]
pub struct List(pub Vec<Value>);

impl std::ops::Deref for List {
    type Target = [Value];
    fn deref(&self) -> &[Value] {
        &self.0
    }
}

impl List {
    /// Appends a value, splicing embedded elements.
    pub fn push(&mut self, v: Value) {
        match v {
            Value::Embedded(e) => match Rc::try_unwrap(e) {
                Ok(mut own) => self.0.append(&mut own.0),
                Err(shared) => self.0.extend(shared.iter().cloned()),
            },
            v => self.0.push(v),
        }
    }
}

impl Drop for List {
    /// Frees nested vectors without recursion, so depth is not limited.
    fn drop(&mut self) {
        let nested = |v: &Value| matches!(v, Value::Vector(_));
        if !self.0.iter().any(nested) {
            return;
        }
        let mut pending: Vec<Value> = self.0.drain(..).filter(nested).collect();
        while let Some(v) = pending.pop() {
            if let Value::Vector(l) = v {
                if let Ok(mut own) = Rc::try_unwrap(l) {
                    pending.extend(own.0.drain(..).filter(nested));
                }
            }
        }
    }
}

/// A function value together with the variables it can see.
pub struct Function {
    pub ctx: CtxRef,
    pub def: Rc<FunctionLiteral>,
}

/// Keeps its keys in insertion order.
#[derive(Clone, Default)]
pub struct Object {
    pub keys: Vec<Bytes>,
    pub values: Vec<Value>,
    index: HashMap<Bytes, usize>,
}

impl Object {
    pub fn get(&self, key: &[u8]) -> Option<&Value> {
        self.index.get(key).map(|i| &self.values[*i])
    }

    pub fn set(&mut self, key: &[u8], value: Value) {
        if let Some(i) = self.index.get(key) {
            self.values[*i] = value;
            return;
        }
        let key: Bytes = Rc::from(key);
        self.index.insert(key.clone(), self.keys.len());
        self.keys.push(key);
        self.values.push(value);
    }

    pub fn remove(&mut self, key: &[u8]) {
        let Some(i) = self.index.remove(key) else { return };
        self.keys.remove(i);
        self.values.remove(i);
        for later in self.index.values_mut().filter(|n| **n > i) {
            *later -= 1;
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Range {
    pub begin: f64,
    pub step: f64,
    pub end: f64,
}

impl Range {
    /// Number of values; the maximum stands for "infinitely many".
    pub fn count(&self) -> u32 {
        let Range { begin, step, end } = *self;
        if begin.is_nan() || end.is_nan() || step.is_nan() {
            return 0;
        }
        if if step < 0.0 { begin < end } else { begin > end } {
            return 0;
        }
        if begin == end || step.is_infinite() {
            return 1;
        }
        if begin.is_infinite() || end.is_infinite() || step == 0.0 {
            return u32::MAX;
        }
        // Step past rounding errors that end just below a whole number.
        let steps = (end - begin) / step;
        let max = u32::MAX as f64;
        let steps = if steps < max { steps.next_up() } else { steps };
        if steps >= max { u32::MAX } else { steps as u32 + 1 }
    }

    pub fn values(self) -> impl Iterator<Item = f64> {
        // A zero step never advances, so such a range yields nothing.
        let n = if self.step == 0.0 { 0 } else { self.count() };
        (0..n).map(move |i| if i == 0 { self.begin } else { self.begin + self.step * i as f64 })
    }

    fn compare(&self, o: &Range) -> [bool; 5] {
        let (n1, n2) = (self.count(), o.count());
        let key = |r: &Range, n: u32| (r.begin, r.step, n as f64);
        let (a, b) = (key(self, n1), key(o, n2));
        let ordered = |lt: bool| {
            let less = |x: f64, y: f64| if lt { x < y } else { x > y };
            less(a.0, b.0) || (a.0 == b.0 && (less(a.1, b.1) || (a.1 == b.1 && less(a.2, b.2))))
        };
        let same = a == b;
        // equal, less, less or equal, greater, greater or equal
        match (n1, n2) {
            (0, 0) => [true, false, true, false, true],
            (0, _) => [false, true, true, false, false],
            (_, 0) => [false, false, false, true, true],
            _ => [same, ordered(true), ordered(true) || same, ordered(false), ordered(false) || same],
        }
    }
}

impl Put for Range {
    fn put(&self, out: &mut Vec<u8>) {
        let n = numfmt::number;
        out.extend(cat!("[", n(self.begin), " : ", n(self.step), " : ", n(self.end), "]"));
    }
}

/// The value is nested too deeply to be written out.
#[derive(Debug)]
pub struct TooDeep;

/// About where the original runs out of stack. Without it, a runaway recursion
/// that prints its argument would fill the disk first.
const MAX_PRINT_DEPTH: usize = 20_000;
pub const TOO_DEEP: &str = "Stack exhausted while trying to convert a vector to EchoString";

fn undef(why: Vec<u8>) -> Value {
    Value::Undef(vec![why])
}

fn is_identifier(k: &[u8]) -> bool {
    let start = |c: u8| c.is_ascii_alphabetic() || c == b'$' || c == b'_';
    k.first().is_none_or(|c| start(*c)) && k.iter().skip(1).all(|c| c.is_ascii_alphanumeric() || *c == b'_')
}

/// Index of an element, or the maximum for anything that is not one.
fn to_index(d: f64) -> u32 {
    if d.is_finite() && d > -1.0 && d <= u32::MAX as f64 { d as u32 } else { u32::MAX }
}

/// Splits text into characters. Bytes that are not UTF-8 stand alone.
pub fn chars(s: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = s;
    std::iter::from_fn(move || {
        let first = *rest.first()?;
        let n = match first {
            0xc0..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf7 => 4,
            _ => 1,
        };
        let (c, r) = rest.split_at(n.min(rest.len()));
        rest = r;
        Some(c)
    })
}

pub fn char_count(s: &[u8]) -> usize {
    if s.is_ascii() { s.len() } else { chars(s).count() }
}

pub fn char_at(s: &[u8], i: usize) -> Option<&[u8]> {
    if s.is_ascii() { s.get(i..i + 1) } else { chars(s).nth(i) }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Order {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
}

impl Order {
    fn symbol(self) -> &'static str {
        match self {
            Order::Less => "<",
            Order::LessEqual => "<=",
            Order::Greater => ">",
            Order::GreaterEqual => ">=",
        }
    }

    fn holds<T: PartialOrd>(self, a: T, b: T) -> bool {
        match self {
            Order::Less => a < b,
            Order::LessEqual => a <= b,
            Order::Greater => a > b,
            Order::GreaterEqual => a >= b,
        }
    }
}

impl Value {
    pub const UNDEF: Value = Value::Undef(Vec::new());

    pub fn str(s: &str) -> Value {
        Value::String(Rc::from(s.as_bytes()))
    }

    pub fn bytes(s: Vec<u8>) -> Value {
        Value::String(Rc::from(s))
    }

    pub fn list(items: Vec<Value>) -> Value {
        Value::Vector(Rc::new(List(items)))
    }

    pub fn numbers(items: &[f64]) -> Value {
        Value::list(items.iter().map(|n| Value::Number(*n)).collect())
    }

    pub fn is_undef(&self) -> bool {
        matches!(self, Value::Undef(_))
    }

    pub fn type_name(&self) -> &'static str {
        match self {
            Value::Undef(_) => "undefined",
            Value::Bool(_) => "bool",
            Value::Number(_) => "number",
            Value::String(_) => "string",
            Value::Vector(_) | Value::Embedded(_) => "vector",
            Value::Range(_) => "range",
            Value::Object(_) => "object",
            Value::Function(_) => "function",
        }
    }

    pub fn truthy(&self) -> bool {
        match self {
            Value::Undef(_) => false,
            Value::Bool(b) => *b,
            Value::Number(n) => *n != 0.0,
            Value::String(s) => !s.is_empty(),
            Value::Vector(v) | Value::Embedded(v) => !v.is_empty(),
            Value::Object(o) => !o.keys.is_empty(),
            Value::Range(_) | Value::Function(_) => true,
        }
    }

    pub fn number(&self) -> Option<f64> {
        if let Value::Number(n) = self { Some(*n) } else { None }
    }

    /// Zero for anything that is not a number.
    pub fn to_f64(&self) -> f64 {
        self.number().unwrap_or(0.0)
    }

    /// Empty for anything that is not a vector.
    pub fn items(&self) -> &[Value] {
        if let Value::Vector(v) = self { v } else { &[] }
    }

    pub fn vec2(&self) -> Option<[f64; 2]> {
        match self.items() {
            [a, b] => Some([a.number()?, b.number()?]),
            _ => None,
        }
    }

    pub fn vec3(&self) -> Option<[f64; 3]> {
        match self.items() {
            [a, b, c] => Some([a.number()?, b.number()?, c.number()?]),
            _ => None,
        }
    }

    /// Also accepts two numbers, using `z` for the third.
    pub fn vec3_or(&self, z: f64) -> Option<[f64; 3]> {
        self.vec2().map(|[x, y]| [x, y, z]).or_else(|| self.vec3())
    }

    // Text

    /// As source code would spell it.
    pub fn source_text(&self) -> Result<Vec<u8>, TooDeep> {
        let mut out = Vec::new();
        self.write(&mut out, true, 0)?;
        Ok(out)
    }

    fn write(&self, out: &mut Vec<u8>, in_object: bool, depth: usize) -> Result<(), TooDeep> {
        match self {
            Value::Undef(_) => "undef".put(out),
            Value::Bool(b) => if *b { "true" } else { "false" }.put(out),
            Value::Number(n) => numfmt::number(*n).put(out),
            Value::String(s) if in_object => put_quoted(out, s),
            Value::String(s) => {
                out.push(b'"');
                s.put(out);
                out.push(b'"');
            }
            Value::Range(r) => r.put(out),
            Value::Function(f) => f.put(out),
            Value::Vector(v) | Value::Embedded(v) => {
                if depth == MAX_PRINT_DEPTH || stack::exhausted() {
                    return Err(TooDeep);
                }
                out.push(b'[');
                for (i, e) in v.iter().enumerate() {
                    if i > 0 {
                        ", ".put(out);
                    }
                    e.write(out, false, depth + 1)?;
                }
                out.push(b']');
            }
            Value::Object(o) => {
                if depth == MAX_PRINT_DEPTH || stack::exhausted() {
                    return Err(TooDeep);
                }
                "{".put(out);
                for (i, (k, v)) in o.keys.iter().zip(&o.values).enumerate() {
                    if i > 0 { ", " } else { " " }.put(out);
                    if is_identifier(k) {
                        k.put(out);
                    } else {
                        put_quoted(out, k);
                    }
                    " : ".put(out);
                    v.write(out, true, depth + 1)?;
                }
                " }".put(out);
            }
        }
        Ok(())
    }

    /// As shown by `echo()`: strings in quotes.
    pub fn echo_text(&self) -> Result<Vec<u8>, TooDeep> {
        let mut out = Vec::new();
        self.write(&mut out, false, 0)?;
        Ok(out)
    }

    /// As produced by `str()`: a string is itself.
    pub fn text(&self) -> Result<Vec<u8>, TooDeep> {
        if let Value::String(s) = self { Ok(s.to_vec()) } else { self.echo_text() }
    }

    /// For use inside messages.
    pub fn shown(&self) -> Vec<u8> {
        self.echo_text().unwrap_or_else(|_| {
            // Only warnings can be turned into failures.
            let _ = diag::log_plain(Group::Error, cat!(TOO_DEEP));
            b"...".to_vec()
        })
    }

    pub fn chr(&self, out: &mut Vec<u8>) -> Result<(), HardWarning> {
        match self {
            Value::Number(n) if *n >= 1.0 && *n <= 0x10ffff as f64 => {
                if let Some(c) = char::from_u32(*n as u32) {
                    out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
                }
            }
            Value::Vector(v) => {
                for e in v.iter() {
                    e.chr(out)?;
                }
            }
            Value::Range(r) => {
                let n = r.count();
                if n >= MAX_RANGE_STEPS {
                    let m = cat!("Bad range parameter in for statement: too many elements (", n, ").");
                    return diag::log_plain(Group::Warning, m);
                }
                for d in r.values() {
                    Value::Number(d).chr(out)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    // Comparison

    fn with_reason(mut self, more: Vec<u8>) -> Value {
        if let Value::Undef(reasons) = &mut self {
            reasons.push(more);
        }
        self
    }

    pub fn equals(&self, o: &Value) -> Value {
        Value::Bool(match (self, o) {
            (Value::Undef(_), Value::Undef(_)) => true,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::Number(a), Value::Number(b)) => a == b,
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Range(a), Value::Range(b)) => a.compare(b)[0],
            (Value::Function(a), Value::Function(b)) => Rc::ptr_eq(a, b),
            (Value::Vector(a), Value::Vector(b)) => {
                for (i, (x, y)) in a.iter().zip(b.iter()).enumerate() {
                    let r = x.equals(y);
                    if r.is_undef() {
                        return r.with_reason(cat!("in vector comparison at index ", i));
                    }
                    if !r.truthy() {
                        return Value::Bool(false);
                    }
                }
                a.len() == b.len()
            }
            (Value::Object(a), Value::Object(b)) => {
                if Rc::ptr_eq(a, b) {
                    return Value::Bool(true);
                }
                if a.keys.len() != b.keys.len() {
                    return Value::Bool(false);
                }
                for (k, x) in a.keys.iter().zip(&a.values) {
                    let Some(y) = b.get(k) else { return Value::Bool(false) };
                    let r = x.equals(y);
                    if r.is_undef() {
                        return r.with_reason(cat!("in object comparison at key ", k));
                    }
                    if !r.truthy() {
                        return Value::Bool(false);
                    }
                }
                true
            }
            _ => false,
        })
    }

    pub fn not_equals(&self, o: &Value) -> Value {
        match self.equals(o) {
            v @ Value::Undef(_) if !matches!(self, Value::Object(_)) => v,
            v => Value::Bool(!v.truthy()),
        }
    }

    pub fn compare(&self, o: &Value, op: Order) -> Value {
        match (self, o) {
            (Value::Bool(a), Value::Bool(b)) => Value::Bool(op.holds(a, b)),
            (Value::Number(a), Value::Number(b)) => Value::Bool(op.holds(a, b)),
            (Value::String(a), Value::String(b)) => Value::Bool(op.holds(a, b)),
            (Value::Range(a), Value::Range(b)) => {
                let c = a.compare(b);
                Value::Bool(match op {
                    Order::Less => c[1],
                    Order::LessEqual => c[2],
                    Order::Greater => c[3],
                    Order::GreaterEqual => c[4],
                })
            }
            (Value::Vector(a), Value::Vector(b)) => {
                let (r, negate) = match op {
                    Order::Less => (vector_less(a, b), false),
                    Order::Greater => (vector_less(b, a), false),
                    Order::LessEqual => (vector_less(b, a), true),
                    Order::GreaterEqual => (vector_less(a, b), true),
                };
                if negate && !r.is_undef() { Value::Bool(!r.truthy()) } else { r }
            }
            (Value::Undef(_), Value::Undef(_))
            | (Value::Object(_), Value::Object(_))
            | (Value::Function(_), Value::Function(_)) => {
                let t = self.type_name();
                undef(cat!("operation undefined (", t, " ", op.symbol(), " ", t, ")"))
            }
            _ => self.no_operation(op.symbol(), o),
        }
    }

    // Arithmetic

    fn no_operation(&self, symbol: &str, o: &Value) -> Value {
        undef(cat!("undefined operation (", self.type_name(), " ", symbol, " ", o.type_name(), ")"))
    }

    pub fn add(&self, o: &Value) -> Value {
        match (self, o) {
            (Value::Number(a), Value::Number(b)) => Value::Number(a + b),
            (Value::Vector(a), Value::Vector(b)) => {
                Value::list(a.iter().zip(b.iter()).map(|(x, y)| x.add(y)).collect())
            }
            _ => self.no_operation("+", o),
        }
    }

    pub fn subtract(&self, o: &Value) -> Value {
        match (self, o) {
            (Value::Number(a), Value::Number(b)) => Value::Number(a - b),
            (Value::Vector(a), Value::Vector(b)) => {
                Value::list(a.iter().zip(b.iter()).map(|(x, y)| x.subtract(y)).collect())
            }
            _ => self.no_operation("-", o),
        }
    }

    pub fn multiply(&self, o: &Value) -> Result<Value, HardWarning> {
        Ok(match (self, o) {
            (Value::Number(a), Value::Number(b)) => Value::Number(a * b),
            (Value::Vector(v), Value::Number(_)) => scale(v, o)?,
            (Value::Number(_), Value::Vector(v)) => scale(v, self)?,
            (Value::Vector(a), Value::Vector(b)) => multiply_vectors(a, b)?,
            _ => self.no_operation("*", o),
        })
    }

    pub fn divide(&self, o: &Value) -> Value {
        match (self, o) {
            (Value::Number(a), Value::Number(b)) => Value::Number(a / b),
            (Value::Vector(v), Value::Number(_)) => Value::list(v.iter().map(|x| x.divide(o)).collect()),
            (Value::Number(_), Value::Vector(v)) => Value::list(v.iter().map(|x| self.divide(x)).collect()),
            _ => self.no_operation("/", o),
        }
    }

    pub fn modulo(&self, o: &Value) -> Value {
        match (self, o) {
            (Value::Number(a), Value::Number(b)) => Value::Number(a % b),
            _ => self.no_operation("%", o),
        }
    }

    pub fn power(&self, o: &Value) -> Value {
        match (self, o) {
            (Value::Number(a), Value::Number(b)) => Value::Number(a.powf(*b)),
            _ => self.no_operation("^", o),
        }
    }

    pub fn shift(&self, o: &Value, left: bool) -> Value {
        let (Value::Number(a), Value::Number(b)) = (self, o) else {
            return self.no_operation(if left { "<<" } else { ">>" }, o);
        };
        let (a, b) = (*a as i64, *b as i64);
        if b < 0 {
            return undef(cat!("negative shift"));
        }
        if b >= 64 {
            return undef(cat!("shift too large"));
        }
        Value::Number(if left { a.wrapping_shl(b as u32) } else { a >> b } as f64)
    }

    pub fn bit_and(&self, o: &Value) -> Value {
        match (self, o) {
            (Value::Number(a), Value::Number(b)) => Value::Number((*a as i64 & *b as i64) as f64),
            _ => self.no_operation("&", o),
        }
    }

    pub fn bit_or(&self, o: &Value) -> Value {
        match (self, o) {
            (Value::Number(a), Value::Number(b)) => Value::Number((*a as i64 | *b as i64) as f64),
            _ => self.no_operation("|", o),
        }
    }

    pub fn negate(&self) -> Value {
        match self {
            Value::Number(n) => Value::Number(-n),
            Value::Vector(v) => Value::list(v.iter().map(Value::negate).collect()),
            _ => undef(cat!("undefined operation (-", self.type_name(), ")")),
        }
    }

    pub fn bit_not(&self) -> Value {
        match self {
            Value::Number(n) => Value::Number(!(*n as i64) as f64),
            _ => undef(cat!("undefined operation (~", self.type_name(), ")")),
        }
    }

    pub fn index(&self, i: &Value) -> Value {
        match (self, i) {
            (Value::String(s), Value::Number(n)) => match char_at(s, to_index(*n) as usize) {
                Some(c) => Value::String(Rc::from(c)),
                None => Value::UNDEF,
            },
            (Value::Vector(v), Value::Number(n)) => {
                let i = to_index(*n);
                v.get(i as usize).cloned().unwrap_or_else(|| {
                    undef(cat!("index ", i, " out of bounds for vector of size ", v.len()))
                })
            }
            (Value::Object(o), Value::String(k)) => o.get(k).cloned().unwrap_or(Value::UNDEF),
            (Value::Range(r), Value::Number(n)) => match to_index(*n) {
                0 => Value::Number(r.begin),
                1 => Value::Number(r.step),
                2 => Value::Number(r.end),
                _ => undef(cat!("subscript operator only defined for indices 0-2 on range (begin,step,end)")),
            },
            _ => undef(cat!("undefined operation ", self.type_name(), "[", i.type_name(), "]")),
        }
    }
}

impl Put for Function {
    fn put(&self, out: &mut Vec<u8>) {
        "function(".put(out);
        for (i, p) in self.def.parameters.iter().enumerate() {
            if i > 0 {
                ", ".put(out);
            }
            p.name.put(out);
            if let Some(e) = &p.expr {
                " = ".put(out);
                e.put(out);
            }
        }
        ") ".put(out);
        self.def.body.put(out);
    }
}

/// Lexicographic comparison.
fn vector_less(a: &[Value], b: &[Value]) -> Value {
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        let r = x.compare(y, Order::Less);
        if r.is_undef() {
            return r.with_reason(cat!("in vector comparison at index ", i));
        }
        if r.truthy() {
            return Value::Bool(true);
        }
        if y.compare(x, Order::Less).truthy() {
            return Value::Bool(false);
        }
    }
    Value::Bool(a.len() < b.len())
}

fn scale(v: &[Value], n: &Value) -> Result<Value, HardWarning> {
    Ok(Value::list(v.iter().map(|x| x.multiply(n)).collect::<Result<_, _>>()?))
}

fn dot(a: &[Value], b: &[Value]) -> Value {
    let mut sum = 0.0;
    for (x, y) in a.iter().zip(b) {
        let (Value::Number(p), Value::Number(q)) = (x, y) else { return x.no_operation("*", y) };
        sum += p * q;
    }
    Value::Number(sum)
}

fn matrix_vector(m: &[Value], v: &[Value]) -> Value {
    let mut out = Vec::with_capacity(m.len());
    for (i, row) in m.iter().enumerate() {
        let Value::Vector(row) = row else {
            return undef(cat!("Matrix must be rectangular. Problem at row ", i));
        };
        if row.len() != v.len() {
            return undef(cat!("Matrix must be rectangular. Problem at row ", i));
        }
        let mut sum = 0.0;
        for (j, (a, b)) in row.iter().zip(v).enumerate() {
            let Value::Number(a) = a else {
                return undef(cat!("Matrix must contain only numbers. Problem at row ", i, ", col ", j));
            };
            let Value::Number(b) = b else {
                return undef(cat!("Vector must contain only numbers. Problem at index ", j));
            };
            sum += a * b;
        }
        out.push(Value::Number(sum));
    }
    Value::list(out)
}

/// Unlike the others, the original logs these problems itself as well.
fn vector_matrix(v: &[Value], m: &[Value]) -> Result<Value, HardWarning> {
    let problem = |m: Vec<u8>| {
        diag::log_plain(Group::Warning, m.clone())?;
        Ok(undef(m))
    };
    let width = m[0].items().len();
    let mut out = Vec::with_capacity(width);
    for i in 0..width {
        let mut sum = 0.0;
        for (j, (x, row)) in v.iter().zip(m).enumerate() {
            if !matches!(row, Value::Vector(_)) || row.items().len() != width {
                return problem(cat!("Matrix must be rectangular. Problem at row ", j));
            }
            let Value::Number(x) = x else {
                return problem(cat!("Vector must contain only numbers. Problem at index ", j));
            };
            let Value::Number(y) = row.items()[i] else {
                return problem(cat!("Matrix must contain only numbers. Problem at row ", j, ", col ", i));
            };
            sum += x * y;
        }
        out.push(Value::Number(sum));
    }
    Ok(Value::list(out))
}

fn multiply_vectors(a: &[Value], b: &[Value]) -> Result<Value, HardWarning> {
    let (Some(a0), Some(b0)) = (a.first(), b.first()) else {
        return Ok(undef(cat!("Multiplication is undefined on empty vectors")));
    };
    let mismatch = |what: &str, n: usize| undef(cat!(what, " (", n, " != ", b.len(), ")"));
    Ok(match (a0, b0) {
        (Value::Number(_), Value::Number(_)) if a.len() == b.len() => dot(a, b),
        (Value::Number(_), Value::Number(_)) => mismatch("vector*vector requires matching lengths", a.len()),
        (Value::Number(_), Value::Vector(_)) if a.len() == b.len() => vector_matrix(a, b)?,
        (Value::Number(_), Value::Vector(_)) => {
            mismatch("vector*matrix requires vector length to match matrix row count", a.len())
        }
        (Value::Vector(r), Value::Number(_)) if r.len() == b.len() => matrix_vector(a, b),
        (Value::Vector(r), Value::Number(_)) => {
            mismatch("matrix*vector requires matrix column count to match vector length", r.len())
        }
        (Value::Vector(r), Value::Vector(_)) if r.len() == b.len() => {
            let mut out = Vec::with_capacity(a.len());
            for (i, row) in a.iter().enumerate() {
                let n = row.items().len();
                if n != b.len() {
                    return Ok(undef(cat!(
                        "matrix*matrix left operand row length does not match right operand row count (",
                        n, " != ", b.len(), ") at row ", i
                    )));
                }
                let r = vector_matrix(row.items(), b)?;
                if r.is_undef() {
                    return Ok(r.with_reason(cat!("while processing left operand at row ", i)));
                }
                out.push(r);
            }
            Value::list(out)
        }
        (Value::Vector(r), Value::Vector(_)) => mismatch(
            "matrix*matrix requires left operand column count to match right operand row count",
            r.len(),
        ),
        _ => undef(cat!(
            "undefined vector*vector multiplication where first elements are types ",
            a0.type_name(), " and ", b0.type_name()
        )),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn range(begin: f64, step: f64, end: f64) -> Range {
        Range { begin, step, end }
    }

    #[test]
    fn range_counts() {
        assert_eq!(range(0.0, 0.1, 1.0).count(), 11);
        assert_eq!(range(0.0, 1.0, 5.0).count(), 6);
        assert_eq!(range(5.0, 1.0, 0.0).count(), 0);
        assert_eq!(range(5.0, -1.0, 0.0).count(), 6);
        assert_eq!(range(0.0, 0.0, 1.0).count(), u32::MAX);
        assert_eq!(range(0.0, 1.0, f64::INFINITY).count(), u32::MAX);
        assert_eq!(range(0.0, f64::NAN, 1.0).count(), 0);
    }

    #[test]
    fn deep_vectors_can_be_freed() {
        let mut v = Value::Number(0.0);
        for _ in 0..1_000_000 {
            v = Value::list(vec![v]);
        }
        drop(v);
    }

    #[test]
    fn objects_keep_order() {
        let mut o = Object::default();
        for k in ["a", "b", "c"] {
            o.set(k.as_bytes(), Value::str(k));
        }
        o.remove(b"a");
        o.set(b"b", Value::Bool(true));
        assert_eq!(Value::Object(Rc::new(o)).shown(), b"{ b : true, c : \"c\" }");
    }

    #[test]
    fn products() {
        let m = Value::list(vec![Value::numbers(&[1.0, 2.0]), Value::numbers(&[3.0, 4.0])]);
        let v = Value::numbers(&[5.0, 6.0]);
        assert_eq!(m.multiply(&v).unwrap().shown(), b"[17, 39]");
        assert_eq!(v.multiply(&m).unwrap().shown(), b"[23, 34]");
        assert_eq!(m.multiply(&m).unwrap().shown(), b"[[7, 10], [15, 22]]");
    }
}
