//! Matching arguments to parameters.

use crate::ast::Assignment;
use crate::context::{is_special, Context, CtxRef, Frame, Kind, Session, Stop};
use crate::diag;
use crate::location::Location;
use crate::value::Value;
use crate::{cat, Name};
use std::rc::Rc;

/// Evaluated arguments. The name is empty for positional ones.
pub type Args = Vec<(Name, Value)>;

/// The object a method belongs to, in the context of the method.
pub const THIS_CONTEXT: &str = "#THIS";

impl Session {
    pub fn arguments(&self, list: &[Assignment], ctx: &CtxRef) -> Result<Args, Stop> {
        let mut out = Vec::with_capacity(list.len());
        for a in list {
            let v = match &a.expr {
                Some(e) => self.eval(e, ctx)?,
                None => Value::UNDEF,
            };
            out.push((a.name.clone(), v));
        }
        Ok(out)
    }

    /// Stores the arguments in `into` under the names of their parameters.
    /// Positional arguments fill the parameters in order.
    fn bind(&self, into: &Context, args: Args, loc: &Location, names: &[Name], check: bool) -> Result<(), Stop> {
        let mut named: Vec<Name> = Vec::new();
        let mut position = 0;
        let mut warned = false;
        for (name, value) in args {
            let name = if !name.is_empty() {
                if named.contains(&name) {
                    self.warn(loc, cat!("argument \"", name, "\" supplied more than once"))?;
                } else if into.has_local(&name) {
                    self.warn(loc, cat!("argument \"", name, "\" overrides positional argument"))?;
                } else if check && !is_special(&name) && !names.contains(&name) {
                    self.warn(loc, cat!("unexpected argument \"", name, "\""))?;
                }
                named.push(name.clone());
                name
            } else {
                let free = names[position..].iter().position(|n| !named.contains(n));
                let Some(i) = free else {
                    position = names.len();
                    if check && !warned {
                        self.warn(loc, cat!("Too many unnamed arguments supplied"))?;
                        warned = true;
                    }
                    continue;
                };
                position += i + 1;
                names[position - 1].clone()
            };
            into.set(name, value);
        }
        Ok(())
    }

    /// For user functions and modules. Defaults see the defining context.
    pub fn bind_user(
        &self, into: &Context, args: Args, loc: &Location, parameters: &[Assignment], defining: &CtxRef,
    ) -> Result<(), Stop> {
        let names: Vec<Name> = parameters.iter().map(|p| p.name.clone()).collect();
        // Collected separately, as `into` may already hold variables.
        let frame = Context::new(None, Kind::Plain);
        self.bind(&frame, args, loc, &names, diag::with_settings(|s| s.parameter_check))?;
        for p in parameters {
            if &*p.name == "this" {
                if let Some(v) = defining.local(THIS_CONTEXT) {
                    frame.set(p.name.clone(), v);
                    continue;
                }
            }
            if !frame.has_local(&p.name) {
                let v = match &p.expr {
                    Some(e) => self.eval(e, defining)?,
                    None => Value::UNDEF,
                };
                frame.set(p.name.clone(), v);
            }
        }
        frame.move_into(into);
        Ok(())
    }

    /// For builtins. `required` ones can be given by position first.
    pub fn parameters(&self, args: Args, loc: &Location, required: &[&str], optional: &[&str]) -> Result<Params<'_>, Stop> {
        let names: Vec<Name> = required.iter().chain(optional).map(|n| Rc::from(*n)).collect();
        let ctx = Context::new(None, Kind::Plain);
        self.bind(&ctx, args, loc, &names, true)?;
        for n in &names[..required.len()] {
            if !ctx.has_local(n) {
                ctx.set(n.clone(), Value::UNDEF);
            }
        }
        Ok(Params { session: self, loc: loc.clone(), frame: self.enter(ctx), caller: "" })
    }

    pub fn count_warning(&self, name: &str, found: usize, expected: &str, loc: &Location) -> Result<(), Stop> {
        let m = cat!(name, "() number of parameters does not match: expected ", expected, ", found ", found);
        Ok(self.warn(loc, m)?)
    }

    pub fn convert_warning(&self, name: &str, at: Vec<u8>, found: &Value, expected: &str, loc: &Location) -> Result<(), Stop> {
        let m = cat!(
            name, "() parameter could not be converted: ", at, ": expected ", expected,
            ", found ", found.type_name(), " (", found.shown(), ")"
        );
        Ok(self.warn(loc, m)?)
    }
}

/// The parameters of a builtin. While it exists, `$` arguments are visible to
/// everything evaluated.
pub struct Params<'s> {
    pub session: &'s Session,
    pub loc: Location,
    frame: Frame<'s>,
    pub caller: &'static str,
}

impl Params<'_> {
    pub fn find(&self, name: &str) -> Option<Value> {
        self.session.find_variable(name, &self.frame.ctx)
    }

    pub fn get(&self, name: &str) -> Value {
        self.find(name).unwrap_or(Value::UNDEF)
    }

    pub fn number(&self, name: &str, default: f64) -> f64 {
        self.get(name).number().unwrap_or(default)
    }

    pub fn string(&self, name: &str, default: &str) -> Vec<u8> {
        match self.get(name) {
            Value::String(s) => s.to_vec(),
            _ => default.into(),
        }
    }

    /// `default` for anything that is not a boolean.
    pub fn flag(&self, name: &str, default: bool) -> bool {
        if let Value::Bool(b) = self.get(name) { b } else { default }
    }

    pub fn warn(&self, msg: Vec<u8>) -> Result<(), Stop> {
        Ok(self.session.warn(&self.loc, msg)?)
    }

    /// For a parameter with two names.
    pub fn either(&self, a: &str, b: &str) -> Result<Value, Stop> {
        let (x, y) = (self.get(a), self.get(b));
        if x.is_undef() {
            return Ok(y);
        }
        if !y.is_undef() {
            self.warn(cat!("Specified both \"", a, "\" and \"", b, "\""))?;
        }
        Ok(x)
    }

    /// Warns if a parameter is given but has another type.
    pub fn check_type(&self, name: &str, expected: &str) -> Result<bool, Stop> {
        let v = self.get(name);
        if v.is_undef() || v.type_name() == expected {
            return Ok(true);
        }
        self.warn(cat!(
            self.caller, "(..., ", name, "=", v.shown(), ") Invalid type: expected ", expected,
            ", found ", v.type_name()
        ))?;
        Ok(false)
    }

    /// A finite number, with a warning for anything else that is given.
    pub fn finite(&self, name: &str) -> Result<Option<f64>, Stop> {
        let v = self.get(name);
        if v.is_undef() || !self.check_type(name, "number")? {
            return Ok(None);
        }
        match v.number().filter(|n| n.is_finite()) {
            Some(n) => Ok(Some(n)),
            None => {
                self.warn(cat!(self.caller, "(..., ", name, "=", v.shown(), ") argument cannot be infinite or nan"))?;
                Ok(None)
            }
        }
    }

    /// A whole number of at least `min`, clamped with a warning.
    pub fn unsigned(&self, name: &str, min: u32) -> Result<Option<u32>, Stop> {
        let Some(n) = self.finite(name)? else { return Ok(None) };
        let clamped = n.clamp(min as f64, u32::MAX as f64);
        if clamped != n {
            let v = self.get(name).shown();
            self.warn(cat!(self.caller, "(..., ", name, "=", v, ") argument is out of range, using ", clamped as u32))?;
        }
        Ok(Some(clamped as u32))
    }

    /// The radius given as such or as a diameter, and the name it came from.
    pub fn radius(&self, diameter: &'static str, radius: &'static str, allow_zero: bool) -> Result<Option<(f64, &'static str)>, Stop> {
        let (d, r) = (self.get(diameter).number(), self.get(radius).number());
        if d.is_some() && r.is_some() {
            self.warn(cat!("Ignoring radius argument \"", radius, "\" as diameter \"", diameter, "\" is defined too."))?;
        }
        let (value, name) = match (d, r) {
            (Some(d), _) => (d / 2.0, diameter),
            (None, Some(r)) => (r, radius),
            (None, None) => return Ok(None),
        };
        if diag::with_settings(|s| s.range_check) {
            let problem = if !value.is_finite() {
                "cannot be infinite or nan"
            } else if !allow_zero && value <= 0.0 {
                "must be greater than zero"
            } else if value < 0.0 {
                "cannot be negative"
            } else {
                return Ok(Some((value, name)));
            };
            self.warn(cat!(self.caller, "(..., ", name, "=", self.get(name).shown(), ") argument ", problem))?;
        }
        Ok(Some((value, name)))
    }
}
