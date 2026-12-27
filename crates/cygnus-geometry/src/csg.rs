//! What a preview shows: the design as a union of products, each of which is
//! an intersection of shapes with other shapes taken away.

use crate::evaluate::Evaluator;
use crate::mesh::{Builder, Mesh};
use crate::polygon::Polygon;
use crate::vector::{apply, Bounds, V3};
use crate::{Geometry, Logged};
use cygnus_core::cat;
use cygnus_core::color::{Color, UNSET};
use cygnus_core::diag::{log_plain, Group};
use cygnus_core::math::{multiply, Matrix4, IDENTITY};
use cygnus_core::node::{Kind, Node, NodeRef};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// How many operations a tree may have by default.
pub const LIMIT: usize = 100_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
    Union,
    Intersection,
    Difference,
}

/// A shape that is drawn as it is.
#[derive(Debug)]
pub struct Leaf {
    /// What it was made from.
    pub node: Option<NodeRef>,
    pub mesh: Rc<Mesh>,
    /// A two-dimensional shape, shown as a slab of thickness 1.
    pub flat: bool,
    pub matrix: Matrix4,
    pub color: Color,
    pub bounds: Bounds,
}

type TermRef = Rc<Term>;

/// Part of the design as a binary tree.
struct Term {
    highlight: Cell<bool>,
    background: Cell<bool>,
    bounds: Bounds,
    kind: TermKind,
}

enum TermKind {
    Empty,
    Leaf(Rc<Leaf>),
    Op(Op, RefCell<[TermRef; 2]>),
}

/// Unlike `Bounds::is_empty`, also true if they are separate in just one direction.
fn apart(a: &Bounds, b: &Bounds) -> bool {
    (0..3).any(|i| a.min[i].max(b.min[i]) > a.max[i].min(b.max[i]))
}

fn common(a: &Bounds, b: &Bounds) -> Bounds {
    Bounds {
        min: std::array::from_fn(|i| a.min[i].max(b.min[i])),
        max: std::array::from_fn(|i| a.max[i].min(b.max[i])),
    }
}

impl Term {
    fn new(kind: TermKind, bounds: Bounds) -> TermRef {
        Rc::new(Term { highlight: Cell::new(false), background: Cell::new(false), bounds, kind })
    }

    fn empty() -> TermRef {
        Term::new(TermKind::Empty, Bounds::default())
    }

    fn is_empty(&self) -> bool {
        matches!(self.kind, TermKind::Empty)
    }

    fn op(&self) -> Option<(Op, [TermRef; 2])> {
        match &self.kind {
            TermKind::Op(op, sides) => Some((*op, sides.borrow().clone())),
            _ => None,
        }
    }

    /// Leaves out what has no effect.
    fn join(op: Op, left: TermRef, right: TermRef) -> TermRef {
        if right.is_empty() {
            return if op == Op::Intersection { right } else { left };
        }
        if left.is_empty() {
            return if op == Op::Union { right } else { left };
        }
        let bounds = match op {
            Op::Union => {
                let mut b = left.bounds;
                b.join(&right.bounds);
                b
            }
            Op::Intersection if apart(&left.bounds, &right.bounds) => return Term::empty(),
            Op::Difference if apart(&left.bounds, &right.bounds) => return left,
            Op::Intersection => common(&left.bounds, &right.bounds),
            Op::Difference => left.bounds,
        };
        Term::new(TermKind::Op(op, RefCell::new([left, right])), bounds)
    }
}

#[derive(Clone, Copy)]
struct State {
    matrix: Matrix4,
    color: Color,
    highlight: bool,
    background: bool,
}

struct Compiler<'a> {
    shapes: Evaluator<'a>,
    highlights: Vec<TermRef>,
    backgrounds: Vec<TermRef>,
}

/// A polygon as a slab around the plane.
fn slab(p: &Polygon) -> Mesh {
    let points: Vec<_> = p.points().collect();
    let triangles = p.triangulate();
    let at = |i: u32, z: f64| [points[i as usize][0], points[i as usize][1], z];
    let mut b = Builder::default();
    triangles.iter().for_each(|t| b.add_points(&[at(t[2], -0.5), at(t[1], -0.5), at(t[0], -0.5)]));
    triangles.iter().for_each(|t| b.add_points(&t.map(|i| at(i, 0.5))));
    for o in &p.outlines {
        for (i, a) in o.points.iter().enumerate() {
            let c = o.points[(i + 1) % o.points.len()];
            b.add_points(&[[a[0], a[1], -0.5], [c[0], c[1], -0.5], [c[0], c[1], 0.5], [a[0], a[1], 0.5]]);
        }
    }
    b.build()
}

fn moved(b: &Bounds, m: &Matrix4) -> Bounds {
    if b.is_empty() {
        return *b;
    }
    let corner = |i: usize| -> V3 { std::array::from_fn(|j| if i >> j & 1 == 0 { b.min[j] } else { b.max[j] }) };
    Bounds::of((0..8).map(|i| apply(m, corner(i))))
}

impl Compiler<'_> {
    /// One term for each object that counts as a child of the parent.
    fn visit(&mut self, node: &NodeRef, mut state: State, top: bool) -> Logged<Vec<TermRef>> {
        let flag = |f: fn(&cygnus_core::ast::Instantiation) -> bool| node.inst.as_deref().is_some_and(f);
        let (highlight, background) = (flag(|i| i.highlight), flag(|i| i.background));
        match &node.kind {
            Kind::List if !top => {
                state.highlight |= highlight;
                state.background |= background;
                return self.children(node, state);
            }
            Kind::Transform(_, m) => {
                if m.iter().flatten().any(|x| !x.is_finite()) {
                    let m = "Transformation matrix contains Not-a-Number and/or Infinity - removing object.";
                    log_plain(Group::Warning, cat!(m))?;
                    return Ok(vec![Term::empty()]);
                }
                state.matrix = multiply(&state.matrix, m);
            }
            Kind::Color(c) if state.color.iter().any(|x| *x < 0.0) => state.color = *c,
            _ => {}
        }
        let children = self.children(node, state)?;
        let term = match &node.kind {
            Kind::Root | Kind::Group | Kind::List | Kind::Union | Kind::Transform(..) | Kind::Color(_) => {
                self.combine(children, Op::Union)
            }
            Kind::Intersection => self.combine(children, Op::Intersection),
            Kind::Difference => self.combine(children, Op::Difference),
            kind => {
                if matches!(kind, Kind::Hull | Kind::Fill | Kind::Minkowski { .. } | Kind::Resize { .. }) {
                    for c in children {
                        if c.background.get() {
                            self.backgrounds.push(c.clone());
                        }
                        if c.highlight.get() {
                            self.highlights.push(c);
                        }
                    }
                }
                self.leaf(node, &state)?
            }
        };
        if highlight || state.highlight {
            term.highlight.set(true);
        }
        if background || state.background {
            term.background.set(true);
        }
        Ok(vec![term])
    }

    fn children(&mut self, node: &Node, state: State) -> Logged<Vec<TermRef>> {
        let mut terms = Vec::new();
        for c in &node.children {
            terms.extend(self.visit(c, state, false)?);
        }
        Ok(terms)
    }

    fn leaf(&mut self, node: &NodeRef, state: &State) -> Logged<TermRef> {
        let Some(g) = self.shapes.node(node)?.filter(|g| !g.is_empty()) else { return Ok(Term::empty()) };
        let flat = g.dimension() == 2;
        let mesh = match &g {
            Geometry::Polygon(p) => Rc::new(slab(p)),
            g => match g.to_mesh() {
                m if m.triangular || m.convex == Some(true) => m,
                m => Rc::new(m.tessellated()?),
            },
        };
        let bounds = moved(&mesh.bounds(), &state.matrix);
        let leaf = Leaf { node: Some(node.clone()), mesh, flat, matrix: state.matrix, color: state.color, bounds };
        Ok(Term::new(TermKind::Leaf(Rc::new(leaf)), bounds))
    }

    /// Sorts out marked objects on the way.
    fn combine(&mut self, terms: Vec<TermRef>, op: Op) -> TermRef {
        let mut terms = terms.into_iter();
        let Some(mut a) = terms.next() else { return Term::empty() };
        for b in terms {
            let mut t = if b.background.get() {
                self.backgrounds.push(b.clone());
                a.clone()
            } else if a.background.get() {
                self.backgrounds.push(a.clone());
                b.clone()
            } else {
                Term::join(op, a.clone(), b.clone())
            };
            let lost = |x: &TermRef, t: &TermRef| !Rc::ptr_eq(x, t) && x.highlight.get();
            let both = lost(&a, &t) && lost(&b, &t);
            match op {
                Op::Difference if lost(&a, &t) => t.highlight.set(true),
                Op::Difference if lost(&b, &t) => self.highlights.push(b),
                Op::Intersection if both && !t.is_empty() => t.highlight.set(true),
                Op::Intersection => {
                    let (a_lost, b_lost) = (lost(&a, &t), lost(&b, &t));
                    self.highlights.extend(a_lost.then_some(a));
                    self.highlights.extend(b_lost.then_some(b));
                }
                Op::Union if both => t.highlight.set(true),
                Op::Union if lost(&a, &t) => {
                    self.highlights.push(a);
                    t = b;
                }
                Op::Union if lost(&b, &t) => {
                    self.highlights.push(b);
                    t = a;
                }
                _ => {}
            }
            a = t;
        }
        a
    }
}

/// Rewrites a tree as a sum of products, following "Near Realtime CSG Rendering
/// Using Tree Normalization and Geometric Pruning" by Goldfeather and others.
struct Normalizer {
    count: usize,
    limit: usize,
}

impl Normalizer {
    /// Nothing if it takes too many steps.
    fn run(limit: usize, term: &TermRef) -> Logged<Option<TermRef>> {
        let mut n = Normalizer { count: 0, limit };
        let result = n.normalize(term.clone());
        if result.is_none() {
            let m = cat!("Normalized tree is growing past ", limit, " elements. Aborting normalization.\n");
            log_plain(Group::Warning, m)?;
        }
        Ok(result)
    }

    fn normalize(&mut self, mut term: TermRef) -> Option<TermRef> {
        if term.op().is_none() {
            return Some(term);
        }
        loop {
            while let Some(better) = rewrite(&term) {
                term = better;
            }
            self.count += 1;
            if self.count > self.limit {
                return None;
            }
            let TermKind::Op(op, sides) = &term.kind else { return Some(term) };
            let left = self.normalize(sides.borrow()[0].clone())?;
            let again = matches!(left.kind, TermKind::Op(Op::Union, _));
            sides.borrow_mut()[0] = left;
            let right = sides.borrow()[1].clone();
            if *op == Op::Union || !again && right.op().is_none() {
                let right = self.normalize(right)?;
                sides.borrow_mut()[1] = right;
                return Some(term);
            }
        }
    }
}

fn rewrite(term: &Term) -> Option<TermRef> {
    use Op::{Difference as Minus, Intersection as Times, Union as Plus};
    let (op, [left, right]) = term.op()?;
    if op == Plus {
        return None;
    }
    let j = Term::join;
    if let Some((inner, [y, z])) = right.op() {
        let x = left;
        return Some(match (op, inner) {
            (Minus, Plus) => j(Minus, j(Minus, x, y), z),
            (Minus, Times) => j(Plus, j(Minus, x.clone(), y), j(Minus, x, z)),
            (Minus, Minus) => j(Plus, j(Minus, x.clone(), y), j(Times, x, z)),
            (_, Plus) => j(Plus, j(Times, x.clone(), y), j(Times, x, z)),
            (_, Times) => j(Times, j(Times, x, y), z),
            (_, Minus) => j(Minus, j(Times, x, y), z),
        });
    }
    let (inner, [x, y]) = left.op()?;
    let z = right;
    match (inner, op) {
        (Minus, Times) => Some(j(Minus, j(Times, x, z), y)),
        (Plus, _) => Some(j(Plus, j(op, x, z.clone()), j(op, y, z))),
        _ => None,
    }
}

#[derive(Clone, Debug)]
pub struct Object {
    pub leaf: Rc<Leaf>,
    pub highlight: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Product {
    pub intersections: Vec<Object>,
    pub subtractions: Vec<Object>,
}

impl Product {
    /// What the product can cover, or everything that is part of it.
    pub fn bounds(&self, everything: bool) -> Bounds {
        let mut parts = self.intersections.iter().map(|o| o.leaf.bounds);
        let first = parts.next().unwrap_or_default();
        if !everything {
            return parts.fold(first, |a, b| common(&a, &b));
        }
        let mut all = first;
        parts.for_each(|b| all.join(&b));
        self.subtractions.iter().for_each(|o| all.join(&o.leaf.bounds));
        all
    }
}

fn import(products: &mut Vec<Product>, term: TermRef) {
    let mut subtract = false;
    let mut todo = vec![(term, Op::Union, false)];
    while let Some((term, op, highlight)) = todo.pop() {
        let highlight = highlight || term.highlight.get();
        match &term.kind {
            TermKind::Empty => {}
            TermKind::Leaf(leaf) => {
                match op {
                    Op::Union if products.last().is_none_or(|p| !p.intersections.is_empty()) => {
                        products.push(Product::default());
                        subtract = false;
                    }
                    Op::Union => {}
                    Op::Difference => subtract = true,
                    Op::Intersection => subtract = false,
                }
                let Some(p) = products.last_mut() else { continue };
                let list = if subtract { &mut p.subtractions } else { &mut p.intersections };
                list.push(Object { leaf: leaf.clone(), highlight });
            }
            TermKind::Op(inner, sides) => {
                let [left, right] = &*sides.borrow();
                todo.push((right.clone(), *inner, highlight));
                todo.push((left.clone(), op, highlight));
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Preview {
    pub products: Vec<Product>,
    /// Objects marked with `#`.
    pub highlights: Vec<Product>,
    /// Objects marked with `%`.
    pub backgrounds: Vec<Product>,
}

impl Preview {
    pub fn bounds(&self, everything: bool) -> Bounds {
        let mut all = Bounds::default();
        let lists = [&self.products, &self.highlights, &self.backgrounds];
        lists.into_iter().flatten().for_each(|p| all.join(&p.bounds(everything)));
        all
    }
}

/// Prepares the preview of a whole tree.
pub fn compile(root: &NodeRef, document: &str, limit: usize) -> Logged<Preview> {
    let mut c = Compiler { shapes: Evaluator::new(root, document), highlights: Vec::new(), backgrounds: Vec::new() };
    let state = State { matrix: IDENTITY, color: UNSET, highlight: false, background: false };
    let main = c.visit(root, state, true)?.pop();
    let main = main.filter(|t| {
        if t.highlight.get() {
            c.highlights.push(t.clone());
        }
        if t.background.get() {
            c.backgrounds.push(t.clone());
        }
        !t.background.get()
    });
    let mut out = Preview::default();
    log_plain(Group::None, cat!("Compiling design (CSG Products normalization)..."))?;
    if let Some(main) = main {
        match Normalizer::run(limit, &main)? {
            Some(t) => {
                import(&mut out.products, t);
                let n: usize = out.products.iter().map(|p| p.intersections.len() + p.subtractions.len()).sum();
                log_plain(Group::None, cat!("Normalized CSG tree has ", n, " elements"))?;
            }
            None => log_plain(Group::Warning, cat!("CSG normalization resulted in an empty tree"))?,
        }
    }
    for (name, terms, products) in
        [("highlights", c.highlights, &mut out.highlights), ("background", c.backgrounds, &mut out.backgrounds)]
    {
        if !terms.is_empty() {
            log_plain(Group::None, cat!("Compiling ", name, " (", terms.len(), " CSG Trees)..."))?;
        }
        for t in &terms {
            if let Some(t) = Normalizer::run(limit, t)? {
                import(products, t);
            }
        }
    }
    Ok(out)
}

/// The steps of `compile` as text, for finding problems with previews.
pub fn describe(root: &NodeRef, document: &str, limit: usize) -> Logged<String> {
    fn term(t: &Term) -> String {
        let text = match &t.kind {
            TermKind::Empty => "empty".into(),
            TermKind::Leaf(l) => label(l),
            TermKind::Op(op, sides) => {
                let [left, right] = &*sides.borrow();
                let sign = match op {
                    Op::Union => '+',
                    Op::Intersection => '*',
                    Op::Difference => '-',
                };
                format!("({} {sign} {})", term(left), term(right))
            }
        };
        format!("{}{text}", if t.highlight.get() { "#" } else { "" })
    }
    fn label(l: &Leaf) -> String {
        let text = l.node.as_ref().map(|n| n.to_csg()).unwrap_or_default();
        let end = text.iter().position(|c| *c == b'(').unwrap_or(text.len());
        String::from_utf8_lossy(&text[..end]).trim_start_matches(['%', '#']).to_string()
    }
    fn chain(products: &[Product]) -> String {
        let mut out = String::new();
        for p in products {
            out.push('+');
            p.intersections.iter().for_each(|o| out += &format!(" *{}", label(&o.leaf)));
            p.subtractions.iter().for_each(|o| out += &format!(" -{}", label(&o.leaf)));
            out.push('\n');
        }
        if out.is_empty() { "N/A".into() } else { out }
    }
    let mut c = Compiler { shapes: Evaluator::new(root, document), highlights: Vec::new(), backgrounds: Vec::new() };
    let state = State { matrix: IDENTITY, color: UNSET, highlight: false, background: false };
    let main = c.visit(root, state, true)?.pop();
    let before = main.as_ref().map_or("N/A".into(), |t| term(t));
    let after = match main {
        Some(t) => Normalizer::run(limit, &t)?.map_or("N/A".into(), |t| term(&t)),
        None => "N/A".into(),
    };
    drop(c);
    let p = compile(root, document, limit)?;
    Ok(format!(
        "\nCSG before normalization:\n{before}\n\n\nCSG after normalization:\n{after}\n\n\nCSG rendering chain:\n{}\n\n\n\
         Highlights CSG rendering chain:\n{}\n\n\nBackground CSG rendering chain:\n{}\n",
        chain(&p.products), chain(&p.highlights), chain(&p.backgrounds)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cube(x: f64) -> TermRef {
        let mesh = Rc::new(crate::shapes::cube([10.0; 3], false));
        let bounds = Bounds { min: [x, 0.0, 0.0], max: [x + 10.0, 10.0, 10.0] };
        let leaf = Leaf { node: None, mesh, flat: false, matrix: IDENTITY, color: UNSET, bounds };
        Term::new(TermKind::Leaf(Rc::new(leaf)), bounds)
    }

    /// The left sides of the shapes in each product.
    fn products(t: TermRef) -> Vec<(Vec<f64>, Vec<f64>)> {
        let mut out = Vec::new();
        import(&mut out, Normalizer { count: 0, limit: 100 }.normalize(t).unwrap());
        let sides = |l: &[Object]| l.iter().map(|o| o.leaf.bounds.min[0]).collect::<Vec<_>>();
        out.iter().map(|p| (sides(&p.intersections), sides(&p.subtractions))).collect()
    }

    #[test]
    fn sum_of_products() {
        use Op::*;
        let j = Term::join;
        let (a, b, c) = (cube(0.0), cube(1.0), cube(2.0));
        let t = j(Difference, a.clone(), j(Difference, b.clone(), c.clone()));
        assert_eq!(products(t), [(vec![0.0], vec![1.0]), (vec![0.0, 2.0], vec![])]);
        let t = j(Intersection, j(Union, a.clone(), b.clone()), c.clone());
        assert_eq!(products(t), [(vec![0.0, 2.0], vec![]), (vec![1.0, 2.0], vec![])]);
        let t = j(Intersection, j(Difference, a.clone(), b), c);
        assert_eq!(products(t), [(vec![0.0, 2.0], vec![1.0])]);
        // Far apart, so there is nothing to take away.
        assert_eq!(products(j(Difference, a, cube(50.0))), [(vec![0.0], vec![])]);
    }
}
