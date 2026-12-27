//! Instantiating modules, and the builtin ones.

use crate::ast::{Instantiation, Scope, SourceFile, UserModule};
use crate::color;
use crate::context::{Children, Context, CtxRef, Kind as CtxKind, ModuleRef, ScopeRef, Session, Stop};
use crate::curve::Discretizer;
use crate::diag::{self, Group};
use crate::features::Feature;
use crate::location::Location;
use crate::math::{self, Matrix4, IDENTITY};
use crate::node::{Import, ImportType, Join, Kind, LinearExtrude, Node, NodeRef};
use crate::params::{Args, Params};
use crate::text::{self, TextParams};
use crate::value::{Value, MAX_RANGE_STEPS};
use crate::{cat, fileutils, stack};
use std::rc::Rc;

type Made = Result<Option<NodeRef>, Stop>;

pub struct Builtin {
    pub name: &'static str,
    feature: Option<Feature>,
    run: fn(&Use) -> Made,
}

/// One use of a builtin module.
struct Use<'a> {
    session: &'a Session,
    inst: &'a Rc<Instantiation>,
    ctx: &'a CtxRef,
    name: &'static str,
}

const fn m(name: &'static str, run: fn(&Use) -> Made) -> Builtin {
    Builtin { name, feature: None, run }
}

/// Sorted by name.
pub static MODULES: &[Builtin] = &[
    m("assert", assert),
    m("children", children),
    m("circle", circle),
    m("color", color_),
    m("cube", cube),
    m("cylinder", cylinder),
    m("difference", |u| u.plain(Kind::Difference)),
    m("echo", echo),
    m("fill", |u| u.plain(Kind::Fill)),
    m("for", |u| u.repeat(u.container())),
    m("group", |u| u.plain(Kind::Group)),
    m("hull", |u| u.plain(Kind::Hull)),
    m("if", if_),
    m("import", import),
    m("intersection", |u| u.plain(Kind::Intersection)),
    m("intersection_for", |u| u.repeat(Kind::Intersection)),
    m("let", let_),
    m("linear_extrude", linear_extrude),
    m("minkowski", minkowski),
    m("mirror", mirror),
    m("multmatrix", multmatrix),
    m("offset", offset),
    m("polygon", polygon),
    m("polyhedron", polyhedron),
    m("projection", projection),
    m("render", render),
    m("resize", resize),
    Builtin { name: "roof", feature: Some(Feature::Roof), run: roof },
    m("rotate", rotate),
    m("rotate_extrude", rotate_extrude),
    m("scale", scale),
    m("sphere", sphere),
    m("square", square),
    m("surface", surface),
    m("text", text_),
    m("translate", translate),
    m("union", |u| u.plain(Kind::Union)),
];

pub fn find(name: &str) -> Option<&'static Builtin> {
    MODULES.binary_search_by(|b| b.name.cmp(name)).ok().map(|i| &MODULES[i])
}

impl Builtin {
    pub fn enabled(&self) -> bool {
        self.feature.is_none_or(Feature::enabled)
    }
}

impl Session {
    /// Evaluates a design. If it stops with an error, what was made until
    /// then is returned without a context.
    pub fn run(&self, file: &Rc<SourceFile>, builtins: &CtxRef) -> Result<(NodeRef, Option<CtxRef>), Stop> {
        let mut nodes = Vec::new();
        let result = self.run_file(file, builtins, &mut nodes);
        let ctx = match result {
            Ok(ctx) => Some(ctx),
            Err(stop) if stop.is_hard() => return Err(stop),
            Err(_) => None,
        };
        Ok((Node::new(Kind::Root, None, nodes), ctx))
    }

    fn run_file(&self, file: &Rc<SourceFile>, builtins: &CtxRef, out: &mut Vec<NodeRef>) -> Result<CtxRef, Stop> {
        let frame = self.enter_scope(Context::new(Some(builtins.clone()), CtxKind::File(file.clone())))?;
        for inst in &file.scope.instantiations {
            out.extend(self.instantiate(inst, &frame.ctx)?);
        }
        Ok(frame.ctx.clone())
    }

    /// Adds the objects of a scope, or only some of them.
    fn fill(&self, scope: &Rc<Scope>, ctx: &CtxRef, only: Option<&[usize]>, out: &mut Vec<NodeRef>) -> Result<(), Stop> {
        let kind = CtxKind::Scope(ScopeRef::Scope(scope.clone()));
        let frame = self.enter_scope(Context::new(Some(ctx.clone()), kind))?;
        let all = &scope.instantiations;
        if let Some(only) = only {
            for i in only {
                out.extend(self.instantiate(&all[*i], &frame.ctx)?);
            }
        } else {
            for inst in all {
                out.extend(self.instantiate(inst, &frame.ctx)?);
            }
        }
        Ok(())
    }

    fn instantiate(&self, inst: &Rc<Instantiation>, ctx: &CtxRef) -> Made {
        let Some(module) = self.module(&inst.name, ctx, &inst.loc)? else { return Ok(None) };
        let made = match module {
            ModuleRef::Builtin(b) => (b.run)(&Use { session: self, inst, ctx, name: b.name }),
            ModuleRef::User(defining, module) => self.instantiate_user(&defining, &module, inst, ctx),
        };
        made.map_err(|stop| self.trace_instantiation(stop, inst))
    }

    #[inline(never)]
    fn trace_instantiation(&self, mut stop: Stop, inst: &Instantiation) -> Stop {
        stop.log(&inst.loc, &self.doc_root, cat!("called by '", inst.name, "'"));
        stop.frame_done();
        stop
    }

    fn instantiate_user(&self, defining: &CtxRef, module: &Rc<UserModule>, inst: &Rc<Instantiation>, ctx: &CtxRef) -> Made {
        if stack::exhausted() {
            return Err(self.module_recursion(&inst.name, &module.loc));
        }
        self.module_names.borrow_mut().push(inst.name.clone());
        let made = self.instantiate_body(defining, module, inst, ctx);
        self.module_names.borrow_mut().pop();
        made
    }

    fn instantiate_body(&self, defining: &CtxRef, module: &Rc<UserModule>, inst: &Rc<Instantiation>, ctx: &CtxRef) -> Made {
        let args = self.arguments(&inst.arguments, ctx)?;
        let children = Children { scope: inst.scope.clone(), ctx: ctx.clone() };
        let count = |n: usize| Value::Number(n as f64);
        let (n, depth) = (children.len(), self.module_names.borrow().len());
        let context = Context::new(Some(defining.clone()), CtxKind::Module(ScopeRef::Module(module.clone()), children));
        context.set(Rc::from("$children"), count(n));
        context.set(Rc::from("$parent_modules"), count(depth));
        // On the stack from here on, so defaults see these variables.
        let outer = self.enter(context.clone());
        self.bind_user(&context, args, &inst.loc, &module.parameters, defining)?;
        drop(outer);
        let frame = self.enter_scope(context)?;
        let mut nodes = Vec::new();
        for i in &module.body.instantiations {
            match self.instantiate(i, &frame.ctx) {
                Ok(n) => nodes.extend(n),
                Err(stop) => return Err(self.trace_parameters(stop, module, &frame.ctx)),
            }
        }
        Ok(Some(Rc::new(Node {
            kind: Kind::Group,
            inst: Some(inst.clone()),
            module: Some(module.name.clone()),
            children: nodes,
        })))
    }

    #[inline(never)]
    fn trace_parameters(&self, mut stop: Stop, module: &UserModule, ctx: &CtxRef) -> Stop {
        if !diag::with_settings(|s| s.trace_usermodule_parameters) {
            return stop;
        }
        let mut list = Vec::new();
        if !module.parameters.is_empty() && stack::exhausted() {
            list.extend(b"...");
        } else {
            for (i, p) in module.parameters.iter().enumerate() {
                if i > 0 {
                    list.extend(b", ");
                }
                let v = self.find_variable(&p.name, ctx).unwrap_or(Value::UNDEF);
                let v = self.deep(v.source_text()).unwrap_or_else(|_| b"...".to_vec());
                list.extend(cat!(p.name, " = ", v));
            }
        }
        stop.log(&module.loc, &self.doc_root, cat!("call of '", module.name, "(", list, ")'"));
        stop.frame_done();
        stop
    }
}

/// Reads three numbers, or two if there is a default for the third. Like the
/// original it keeps the numbers before one that is not usable.
fn read_vec3(v: &Value, out: &mut [f64; 3], third: Option<f64>) -> bool {
    if let (Some(z), [_, _]) = (third, v.items()) {
        let Some([x, y]) = v.vec2() else { return false };
        *out = [x, y, z];
        return true;
    }
    if v.items().len() != 3 {
        return false;
    }
    v.items().iter().zip(out).all(|(v, o)| v.number().map(|n| *o = n).is_some())
}

fn finite(v: &Value) -> Option<f64> {
    v.number().filter(|n| n.is_finite())
}

fn range_check() -> bool {
    diag::with_settings(|s| s.range_check)
}

fn int(v: &Value) -> i32 {
    v.to_f64() as i32
}

impl Use<'_> {
    fn args(&self) -> Result<Args, Stop> {
        self.session.arguments(&self.inst.arguments, self.ctx)
    }

    fn warn(&self, msg: Vec<u8>) -> Result<(), Stop> {
        Ok(self.session.warn(&self.inst.loc, msg)?)
    }

    fn params(&self, required: &[&str], optional: &[&str]) -> Result<Params<'_>, Stop> {
        let mut p = self.session.parameters(self.args()?, &self.inst.loc, required, optional)?;
        p.caller = self.name;
        Ok(p)
    }

    /// For modules without children.
    fn leaf_params(&self, required: &[&str], optional: &[&str]) -> Result<Params<'_>, Stop> {
        let args = self.args()?;
        if self.inst.scope.has_children() {
            self.warn(cat!("module ", self.inst.name, "() does not support child modules"))?;
        }
        let mut p = self.session.parameters(args, &self.inst.loc, required, optional)?;
        p.caller = self.name;
        Ok(p)
    }

    fn node(&self, kind: Kind, children: Vec<NodeRef>) -> Made {
        Ok(Some(Node::new(kind, Some(self.inst.clone()), children)))
    }

    /// Groups what a control statement makes.
    fn container(&self) -> Kind {
        if Feature::LazyUnion.enabled() { Kind::List } else { Kind::Group }
    }

    /// A node with the module's children, evaluated in the given context.
    fn with(&self, kind: Kind, scope: &Rc<Scope>, ctx: &CtxRef) -> Made {
        let mut nodes = Vec::new();
        self.session.fill(scope, ctx, None, &mut nodes)?;
        self.node(kind, nodes)
    }

    /// While the parameters `_p` exist, the children see `$` arguments.
    fn done(&self, kind: Kind, _p: Params) -> Made {
        self.with(kind, &self.inst.scope, self.ctx)
    }

    /// For operators without parameters.
    fn plain(&self, kind: Kind) -> Made {
        self.done(kind, self.params(&[], &[])?)
    }

    fn repeat(&self, kind: Kind) -> Made {
        let mut nodes = Vec::new();
        if !self.inst.arguments.is_empty() {
            self.session.for_each(&self.inst.arguments, &self.inst.loc, self.ctx, &mut |c| {
                self.session.fill(&self.inst.scope, c, None, &mut nodes)
            })?;
        }
        self.node(kind, nodes)
    }
}

// Control

fn if_(u: &Use) -> Made {
    let args = u.args()?;
    if args.first().is_some_and(|a| a.1.truthy()) {
        u.with(u.container(), &u.inst.scope, u.ctx)
    } else if let Some(e) = &u.inst.else_scope {
        u.with(u.container(), e, u.ctx)
    } else {
        Ok(None)
    }
}

fn let_(u: &Use) -> Made {
    let frame = u.session.let_context(&u.inst.arguments, &u.inst.loc, u.ctx)?;
    u.with(u.container(), &u.inst.scope, &frame.ctx)
}

/// `echo` and `assert` only count as objects if they have children.
fn unless_empty(made: Made) -> Made {
    Ok(made?.filter(|n| !n.children.is_empty()))
}

fn echo(u: &Use) -> Made {
    u.session.echo(&u.args()?)?;
    unless_empty(u.with(u.container(), &u.inst.scope, u.ctx))
}

fn assert(u: &Use) -> Made {
    u.session.assert(&u.inst.arguments, &u.inst.loc, u.ctx)?;
    unless_empty(u.with(u.container(), &u.inst.scope, u.ctx))
}

fn children(u: &Use) -> Made {
    let p = u.leaf_params(&[], &["index"])?;
    let Some(children) = u.ctx.module_children() else { return Ok(None) };
    let valid = |i: i32| -> Result<Option<usize>, Stop> {
        let n = children.len();
        if i < 0 || i as usize >= n {
            u.warn(cat!("Children index (", i, ") out of bounds (", n, " children)"))?;
            return Ok(None);
        }
        Ok(Some(i as usize))
    };
    let mut picked = Vec::new();
    let index = p.find("index");
    match &index {
        None => {}
        Some(Value::Number(n)) => match valid(*n as i32)? {
            Some(i) => picked.push(i),
            None => return Ok(None),
        },
        Some(Value::Vector(list)) => {
            for v in list.iter() {
                if let Value::Number(n) = v {
                    picked.extend(valid(*n as i32)?);
                } else {
                    let shown = u.session.deep(v.text())?;
                    let only = "for children, only accept: empty, number, vector, range.";
                    u.warn(cat!("Bad parameter type (", shown, ") ", only))?;
                }
            }
        }
        Some(Value::Range(r)) => {
            let n = r.count();
            if n >= MAX_RANGE_STEPS {
                u.warn(cat!("Bad range parameter for children: too many elements (", n, ")"))?;
                return Ok(None);
            }
            for d in r.values() {
                picked.extend(valid(d as i32)?);
            }
        }
        Some(v) => {
            let only = "for children, only accept: empty, number, vector, range";
            u.warn(cat!("Bad parameter type (", v.shown(), ") ", only))?;
            return Ok(None);
        }
    }
    let mut nodes = Vec::new();
    let only = index.is_some().then_some(picked.as_slice());
    u.session.fill(&children.scope, &children.ctx, only, &mut nodes)?;
    u.node(u.container(), nodes)
}

// Solids

fn cube(u: &Use) -> Made {
    let p = u.leaf_params(&["size", "center"], &[])?;
    let v = p.get("size");
    let mut size = [1.0; 3];
    if !v.is_undef() {
        let ok = if let Some(n) = v.number() {
            size = [n; 3];
            true
        } else {
            read_vec3(&v, &mut size, None)
        };
        if !ok {
            u.warn(cat!("Unable to convert cube(size=", v.shown(), ", ...) parameter to a number or a vec3 of numbers"))?;
        } else if range_check() && !size.iter().all(|x| *x > 0.0 && x.is_finite()) {
            u.warn(cat!("cube(size=", v.shown(), ", ...)"))?;
        }
    }
    u.node(Kind::Cube { size, center: p.flag("center", false) }, Vec::new())
}

fn sphere(u: &Use) -> Made {
    let p = u.leaf_params(&["r"], &["d", "style"])?;
    let curve = Discretizer::new(&p)?;
    let r = p.radius("d", "r", false)?.map_or(1.0, |r| r.0);
    p.check_type("style", "string")?;
    let style = p.string("style", "orig");
    if style != b"orig" && style != b"octa" {
        u.warn(cat!("sphere(style=\"", style, "\") is not \"orig\" or \"octa\", using \"orig\""))?;
    }
    u.node(Kind::Sphere { curve, r, octa: style == b"octa" }, Vec::new())
}

fn cylinder(u: &Use) -> Made {
    let p = u.leaf_params(&["h", "r1", "r2", "center"], &["r", "d", "d1", "d2"])?;
    let curve = Discretizer::new(&p)?;
    let h = p.number("h", 1.0);
    let both = p.radius("d", "r", false)?;
    let bottom = p.radius("d1", "r1", true)?;
    let top = p.radius("d2", "r2", true)?;
    if let (Some((_, a)), Some((_, b))) = (both, bottom.or(top)) {
        u.warn(cat!("Cylinder arguments ambiguous: both \"", a, "\" and \"", b, "\" specified"))?;
    }
    let default = both.map_or(1.0, |r| r.0);
    let (r1, r2) = (bottom.map_or(default, |r| r.0), top.map_or(default, |r| r.0));
    if range_check() {
        if h <= 0.0 || !h.is_finite() {
            u.warn(cat!("cylinder(h=", p.get("h").shown(), ", ...)"))?;
        }
        if both.is_none() && r1 == 0.0 && r2 == 0.0 {
            let (a, b) = (bottom.map_or("", |r| r.1), top.map_or("", |r| r.1));
            let (x, y) = (p.get(a).shown(), p.get(b).shown());
            u.warn(cat!("cylinder(", a, "=", x, ", ", b, "=", y, ", ...): cannot both be zero"))?;
        }
    }
    u.node(Kind::Cylinder { curve, h, r1, r2, center: p.flag("center", false) }, Vec::new())
}

/// Reads lists of indices into `count` points.
fn index_lists(u: &Use, name: &str, v: &Value, count: usize, min: usize) -> Result<Vec<Vec<usize>>, Stop> {
    let mut out = Vec::new();
    for (i, list) in v.items().iter().enumerate() {
        if !matches!(list, Value::Vector(_)) {
            u.warn(cat!("Unable to convert ", name, "[", i, "] = ", list.shown(), " to a vector of numbers"))?;
            continue;
        }
        let mut indices = Vec::new();
        for (j, x) in list.items().iter().enumerate() {
            let Some(n) = x.number() else {
                u.warn(cat!("Unable to convert ", name, "[", i, "][", j, "] = ", x.shown(), " to a number"))?;
                continue;
            };
            let n = n as usize;
            if n < count {
                indices.push(n);
            } else {
                u.warn(cat!("Point index ", n, " is out of bounds (from ", name, "[", i, "][", j, "])"))?;
            }
        }
        if indices.len() >= min {
            out.push(indices);
        }
    }
    Ok(out)
}

/// Reads `points`; `None` if it is not a list.
fn point_list<const N: usize>(u: &Use, p: &Params, read: fn(&Value) -> Option<[f64; N]>) -> Result<Option<Vec<[f64; N]>>, Stop> {
    let v = p.get("points");
    if !matches!(v, Value::Vector(_)) {
        u.warn(cat!("Unable to convert points = ", v.shown(), " to a vector of coordinates"))?;
        return Ok(None);
    }
    let mut points = Vec::with_capacity(v.items().len());
    for x in v.items() {
        let point = read(x).filter(|c| c.iter().all(|c| c.is_finite()));
        if point.is_none() {
            let i = points.len();
            u.warn(cat!("Unable to convert points[", i, "] = ", x.shown(), " to a vec", N, " of numbers"))?;
        }
        points.push(point.unwrap_or([0.0; N]));
    }
    Ok(Some(points))
}

fn polyhedron(u: &Use) -> Made {
    let p = u.leaf_params(&["points", "faces", "convexity"], &[])?;
    let Some(points) = point_list(u, &p, |v| v.vec3_or(0.0))? else {
        return u.node(Kind::Polyhedron { points: Vec::new(), faces: Vec::new(), convexity: 1 }, Vec::new());
    };
    let v = p.get("faces");
    if !matches!(v, Value::Vector(_)) {
        u.warn(cat!("Unable to convert faces = ", v.shown(), " to a vector of vector of point indices"))?;
        return u.node(Kind::Polyhedron { points, faces: Vec::new(), convexity: 1 }, Vec::new());
    }
    let faces = index_lists(u, "faces", &v, points.len(), 3)?;
    let convexity = int(&p.get("convexity")).max(1);
    u.node(Kind::Polyhedron { points, faces, convexity }, Vec::new())
}

// Flat shapes

fn square(u: &Use) -> Made {
    let p = u.leaf_params(&["size", "center"], &[])?;
    let v = p.get("size");
    let mut size = [1.0; 2];
    if !v.is_undef() {
        let given = v.number().map(|n| [n; 2]).or_else(|| v.vec2());
        if let Some(s) = given {
            size = s;
            if range_check() && !size.iter().all(|x| *x > 0.0 && x.is_finite()) {
                u.warn(cat!("square(size=", v.shown(), ", ...)"))?;
            }
        } else {
            u.warn(cat!("Unable to convert square(size=", v.shown(), ", ...) parameter to a number or a vec2 of numbers"))?;
        }
    }
    u.node(Kind::Square { size, center: p.flag("center", false) }, Vec::new())
}

fn circle(u: &Use) -> Made {
    let p = u.leaf_params(&["r"], &["d"])?;
    let curve = Discretizer::new(&p)?;
    let r = p.radius("d", "r", false)?.map_or(1.0, |r| r.0);
    u.node(Kind::Circle { curve, r }, Vec::new())
}

fn polygon(u: &Use) -> Made {
    let p = u.leaf_params(&["points", "paths", "convexity"], &[])?;
    let Some(points) = point_list(u, &p, Value::vec2)? else {
        return u.node(Kind::Polygon { points: Vec::new(), paths: Vec::new(), convexity: 1 }, Vec::new());
    };
    let v = p.get("paths");
    if !matches!(v, Value::Vector(_) | Value::Undef(_)) {
        u.warn(cat!("Unable to convert paths = ", v.shown(), " to a vector of vector of point indices"))?;
        return u.node(Kind::Polygon { points, paths: Vec::new(), convexity: 1 }, Vec::new());
    }
    let paths = index_lists(u, "paths", &v, points.len(), 0)?;
    let convexity = int(&p.get("convexity")).max(1);
    u.node(Kind::Polygon { points, paths, convexity }, Vec::new())
}

fn text_(u: &Use) -> Made {
    let p = u.leaf_params(text::REQUIRED, text::OPTIONAL)?;
    u.node(Kind::Text(Box::new(TextParams::new(&p)?)), Vec::new())
}

// Files

fn located(u: &Use, v: &Value) -> Result<String, Stop> {
    let name = if v.is_undef() { Vec::new() } else { u.session.deep(v.text())? };
    let file = fileutils::lookup(&String::from_utf8_lossy(&name), &u.inst.loc.path);
    if !file.is_empty() {
        u.session.depends_on(file.clone());
    }
    Ok(file)
}

fn import(u: &Use) -> Made {
    let p = u.leaf_params(&["file", "layer", "convexity", "origin", "scale"], &["width", "height", "center", "dpi", "id"])?;
    let file = located(u, &p.get("file"))?;
    let format = match fileutils::extension(&file).to_ascii_lowercase().as_str() {
        "stl" => ImportType::Stl,
        "off" => ImportType::Off,
        "dxf" => ImportType::Dxf,
        "nef3" => ImportType::Nef3,
        "3mf" => ImportType::ThreeMf,
        "svg" => ImportType::Svg,
        "obj" => ImportType::Obj,
        _ => ImportType::Unknown,
    };
    let curve = Discretizer::new(&p)?;
    let string = |name: &str| -> Result<Option<Vec<u8>>, Stop> {
        let v = p.get(name);
        if v.is_undef() { Ok(None) } else { u.session.deep(v.text()).map(Some) }
    };
    let (layer, id) = (string("layer")?, string("id")?);
    let v = p.get("origin");
    let origin = v.vec2();
    if !v.is_undef() && !origin.is_some_and(|o| o.iter().all(|x| x.is_finite())) {
        u.warn(cat!("Unable to convert import(..., origin=", v.shown(), ") parameter to vec2"))?;
    }
    let mut dpi = 72.0;
    if let Some(n) = p.get("dpi").number() {
        if n < 0.001 {
            let source = fileutils::uncomplete(&u.inst.loc.path, &u.session.doc_root);
            u.session.warn(&Location::none(), cat!(
                "Invalid dpi value giving, using default of ", v.shown(),
                " dpi. Value must be positive and >= 0.001, file ", source, ", import() at line ", source
            ))?;
        } else {
            dpi = n;
        }
    }
    let scale = p.get("scale").to_f64();
    u.node(Kind::Import(Box::new(Import {
        format,
        file,
        id,
        layer,
        origin: origin.unwrap_or([0.0; 2]),
        dpi,
        scale: if scale <= 0.0 { 1.0 } else { scale },
        center: p.flag("center", false),
        convexity: int(&p.get("convexity")).max(1),
        width: p.number("width", -1.0),
        height: p.number("height", -1.0),
        curve,
    })), Vec::new())
}

fn surface(u: &Use) -> Made {
    let p = u.leaf_params(&["file", "center", "convexity"], &["invert"])?;
    let file = located(u, &p.get("file"))?;
    u.node(Kind::Surface {
        file,
        center: p.flag("center", false),
        invert: p.flag("invert", false),
        convexity: p.number("convexity", 1.0) as i32,
    }, Vec::new())
}

// Transformations

fn scale(u: &Use) -> Made {
    let p = u.params(&["v"], &[])?;
    let v = p.get("v");
    let mut s = [1.0; 3];
    if !read_vec3(&v, &mut s, Some(1.0)) {
        if let Some(n) = v.number() {
            s = [n; 3];
        } else {
            u.warn(cat!("Unable to convert scale(", v.shown(), ") parameter to a number or a vec3 or vec2 of numbers"))?;
        }
    }
    if range_check() && !s.iter().all(|x| *x != 0.0 && x.is_finite()) {
        u.warn(cat!("scale(", v.shown(), ")"))?;
    }
    let mut m = IDENTITY;
    for row in &mut m[..3] {
        for j in 0..3 {
            // Also gives the zeros the sign of the factor, as in the original.
            row[j] *= s[j];
        }
    }
    u.done(Kind::Transform("scale", m), p)
}

fn rotate(u: &Use) -> Made {
    let p = u.params(&["a", "v"], &[])?;
    let (a, v) = (p.get("a"), p.get("v"));
    let r = if let Value::Vector(angles) = &a {
        let mut ok = angles.len() <= 3;
        let mut sc = [(0.0, 1.0); 3];
        let mut angle = 0.0;
        for i in (0..angles.len().min(3)).rev() {
            // An unusable angle repeats the one before.
            match angles[i].number() {
                Some(n) => angle = n,
                None => ok = false,
            }
            ok &= f64::is_finite(angle);
            sc[i] = (math::sin(angle), math::cos(angle));
        }
        if ok && !v.is_undef() {
            u.warn(cat!("When parameter a is supplied as vector, v is ignored rotate(a=", a.shown(), ", v=", v.shown(), ")"))?;
        } else if !ok && !v.is_undef() {
            u.warn(cat!("Problem converting rotate(a=", a.shown(), ", v=", v.shown(), ") parameter"))?;
        } else if !ok {
            u.warn(cat!("Problem converting rotate(a=", a.shown(), ") parameter"))?;
        }
        let [(sx, cx), (sy, cy), (sz, cz)] = sc;
        [
            [cy * cz, cz * sx * sy - cx * sz, cx * cz * sy + sx * sz],
            [cy * sz, cx * cz + sx * sy * sz, -cz * sx + cx * sy * sz],
            [-sy, cy * sx, cx * cy],
        ]
    } else {
        let angle = finite(&a);
        let mut axis = [0.0, 0.0, 1.0];
        let converted = read_vec3(&v, &mut axis, Some(0.0));
        if !v.is_undef() && !converted {
            if angle.is_some() {
                u.warn(cat!("Problem converting rotate(..., v=", v.shown(), ") parameter"))?;
            } else {
                u.warn(cat!("Problem converting rotate(a=", a.shown(), ", v=", v.shown(), ") parameter"))?;
            }
        } else if angle.is_none() {
            u.warn(cat!("Problem converting rotate(a=", a.shown(), ") parameter"))?;
        }
        math::rotation(angle.unwrap_or(0.0), axis)
    };
    u.done(Kind::Transform("rotate", math::linear(r)), p)
}

fn mirror(u: &Use) -> Made {
    let p = u.params(&["v"], &[])?;
    let v = p.get("v");
    let mut n = [1.0, 0.0, 0.0];
    if !read_vec3(&v, &mut n, Some(0.0)) {
        u.warn(cat!("Unable to convert mirror(", v.shown(), ") parameter to a vec3 or vec2 of numbers"))?;
    }
    let mut m = IDENTITY;
    if n != [0.0; 3] {
        let a = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] = if i == j { 1.0 - 2.0 * n[i] * n[i] / a } else { -2.0 * n[j] * n[i] / a };
            }
        }
    }
    u.done(Kind::Transform("mirror", m), p)
}

fn translate(u: &Use) -> Made {
    let p = u.params(&["v"], &[])?;
    let v = p.get("v");
    let mut t = [0.0; 3];
    let mut m = IDENTITY;
    if read_vec3(&v, &mut t, Some(0.0)) && t.iter().all(|x| x.is_finite()) {
        for i in 0..3 {
            // Added to zero, which also turns -0 into 0.
            m[i][3] = t[i] + 0.0;
        }
    } else {
        u.warn(cat!("Unable to convert translate(", v.shown(), ") parameter to a vec3 or vec2 of numbers"))?;
    }
    u.done(Kind::Transform("translate", m), p)
}

fn multmatrix(u: &Use) -> Made {
    let p = u.params(&["m"], &[])?;
    let mut m: Matrix4 = IDENTITY;
    let given = p.get("m");
    for (row, out) in given.items().iter().zip(&mut m) {
        for (v, out) in row.items().iter().zip(out) {
            *out = v.number().unwrap_or(*out);
        }
    }
    let w = m[3][3];
    if w != 1.0 {
        m = m.map(|r| r.map(|x| x / w));
    }
    u.done(Kind::Transform("multmatrix", m), p)
}

fn color_(u: &Use) -> Made {
    let p = u.params(&["c", "alpha"], &[])?;
    let c = p.get("c");
    let mut result = color::UNSET;
    let out_of_range = |what: &str, x: f64| {
        cat!("color() expects ", what, " between 0.0 and 1.0. Value of ", format!("{x:.1}"), " is out of range")
    };
    match &c {
        Value::Vector(v) => {
            let ok = matches!(v.len(), 3 | 4) && v.iter().all(|x| finite(x).is_some());
            if ok {
                for (i, r) in result.iter_mut().enumerate() {
                    *r = v.get(i).map_or(1.0, |x| x.to_f64() as f32);
                    if !(0.0..=1.0).contains(r) {
                        u.warn(out_of_range("numbers", *r as f64))?;
                    }
                }
            } else {
                u.warn(cat!("color() expects c to be a list of 3 or 4 numbers, got ", c.shown()))?;
            }
        }
        Value::String(s) => {
            if let Some(found) = color::parse(s) {
                result = found;
            } else if s.first() == Some(&b'#') {
                u.warn(cat!("Invalid hex color \"", s, "\" (use #rgb, #rgba, #rrggbb or #rrggbbaa)"))?;
            } else {
                u.warn(cat!("Unknown color name \"", s, "\""))?;
                diag::log_plain(Group::HtmlLink, cat!(
                    "For a list of valid color names, see the <a href=\"open-window://colorlist\"><b>Color List</b></a> window."
                ))?;
            }
        }
        Value::Undef(_) => {}
        _ => {
            u.warn(cat!(
                "color() expects c to be a color name, a hex color string or a list of 3 or 4 numbers, got ", c.shown()
            ))?;
        }
    }
    if let Some(alpha) = p.finite("alpha")? {
        result[3] = alpha as f32;
        if !(0.0..=1.0).contains(&alpha) {
            u.warn(out_of_range("alpha", alpha))?;
        }
    }
    u.done(Kind::Color(result), p)
}

// Operations

fn linear_extrude(u: &Use) -> Made {
    let p = u.params(&["height", "v", "scale", "center", "twist", "slices", "segments"], &["convexity", "h"])?;
    let curve = Discretizer::new(&p)?;
    let mut direction = [0.0, 0.0, 1.0];
    let mut height = 100.0;
    let v = p.get("v");
    if !v.is_undef() {
        if !read_vec3(&v, &mut direction, None) {
            u.warn(cat!("v when specified should be a 3d vector"))?;
        }
        height = 1.0;
    }
    let h = p.either("height", "h")?;
    if !h.is_undef() {
        height = match finite(&h) {
            Some(h) => h,
            None => {
                u.warn(cat!("height when specified should be a number"))?;
                100.0
            }
        };
        let square: f64 = direction.iter().map(|x| x * x).sum();
        if square > 0.0 {
            direction = direction.map(|x| x / square.sqrt());
        }
    }
    let mut height = direction.map(|x| x * height);
    let v = p.get("scale");
    let given = finite(&v).map(|n| [n; 2]).or_else(|| v.vec2().filter(|s| s.iter().all(|x| x.is_finite())));
    if !v.is_undef() && given.is_none() {
        u.warn(cat!("linear_extrude(..., scale=", v.shown(), ") could not be converted"))?;
    }
    if !(height[2] > 0.0) {
        height[2] = 0.0;
    }
    let convexity = finite(&p.get("convexity")).filter(|n| (1.0..=u32::MAX as f64).contains(n));
    let node = LinearExtrude {
        height,
        scale: given.unwrap_or([1.0; 2]).map(|x| if x < 0.0 { 0.0 } else { x }),
        center: p.flag("center", false),
        slices: p.unsigned("slices", 1)?,
        segments: p.unsigned("segments", 0)?,
        twist: finite(&p.get("twist")).unwrap_or(0.0),
        convexity: convexity.map_or(1, |n| n as u32),
        curve,
    };
    u.done(Kind::LinearExtrude(Box::new(node)), p)
}

fn rotate_extrude(u: &Use) -> Made {
    let p = u.params(&["angle", "start"], &["convexity", "a"])?;
    let curve = Discretizer::new(&p)?;
    let convexity = int(&p.get("convexity")).max(2);
    let given = finite(&p.either("angle", "a")?);
    // Without an angle it is a full turn that starts on the -X axis.
    let angle = given.filter(|a| *a > -360.0 && *a <= 360.0).unwrap_or(360.0);
    let start = finite(&p.get("start"));
    if given.is_none() && start.is_none() && curve.fn_ as i32 & 1 == 1 {
        diag::log_plain(Group::Deprecated, cat!(
            "In future releases, rotational extrusion without \"angle\" will start at zero, the +X axis.  ",
            "Set start=180 to explicitly start on the -X axis."
        ))?;
    }
    let start = start.unwrap_or(if given.is_some() { 0.0 } else { 180.0 });
    u.done(Kind::RotateExtrude { angle, start, convexity, curve }, p)
}

fn offset(u: &Use) -> Made {
    let p = u.params(&["r"], &["delta", "chamfer"])?;
    let curve = Discretizer::silent(&p);
    let (r, delta) = (p.get("r").number(), p.get("delta").number());
    let (delta, join) = match (r, delta) {
        (Some(r), delta) => {
            if delta.is_some() {
                u.warn(cat!("Ignoring \"delta\" argument as \"r\" is defined too."))?;
            }
            (r, Join::Round)
        }
        (None, Some(d)) => (d, if p.flag("chamfer", false) { Join::Square } else { Join::Miter }),
        (None, None) => (1.0, Join::Round),
    };
    u.done(Kind::Offset { delta, join, curve }, p)
}

fn projection(u: &Use) -> Made {
    let p = u.params(&["cut"], &["convexity"])?;
    u.done(Kind::Projection { cut: p.flag("cut", false), convexity: int(&p.get("convexity")) }, p)
}

fn render(u: &Use) -> Made {
    let p = u.params(&["convexity"], &[])?;
    u.done(Kind::Render { convexity: p.number("convexity", 1.0) as i32 }, p)
}

fn minkowski(u: &Use) -> Made {
    let p = u.params(&["convexity"], &[])?;
    u.done(Kind::Minkowski { convexity: int(&p.get("convexity")) }, p)
}

fn resize(u: &Use) -> Made {
    let p = u.params(&["newsize", "auto", "convexity"], &[])?;
    let mut size = [0.0; 3];
    p.get("newsize").items().iter().zip(&mut size).for_each(|(v, s)| *s = v.to_f64());
    let mut auto = [false; 3];
    match p.get("auto") {
        Value::Bool(b) => auto = [b; 3],
        v => v.items().iter().zip(&mut auto).for_each(|(v, a)| *a = v.truthy()),
    }
    u.done(Kind::Resize { size, auto, convexity: int(&p.get("convexity")) }, p)
}

fn roof(u: &Use) -> Made {
    let p = u.params(&["method"], &["convexity"])?;
    let curve = Discretizer::new(&p)?;
    let method = p.get("method");
    let mut straight = false;
    if !method.is_undef() {
        let name = u.session.deep(method.text())?;
        straight = name == b"straight";
        if !straight && name != b"voronoi" {
            u.warn(cat!("Unknown roof method '", name, "'. Using 'voronoi'."))?;
        }
    }
    let convexity = (finite(&p.get("convexity")).unwrap_or(0.0) as i32).max(1);
    u.done(Kind::Roof { straight, curve, convexity }, p)
}

/// The names of everything that is built in, for editors.
pub fn names() -> impl Iterator<Item = &'static str> {
    MODULES.iter().map(|m| m.name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_is_sorted() {
        assert!(MODULES.is_sorted_by(|a, b| a.name < b.name));
        assert!(find("union").is_some());
    }
}
