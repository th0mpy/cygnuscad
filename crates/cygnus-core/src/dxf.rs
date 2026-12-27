//! Reads DXF drawings: lines, curves, blocks and dimensions.

use crate::cat;
use crate::curve::Discretizer;
use crate::diag::{log_plain, Group, HardWarning};
use crate::fileutils;
use crate::math::{cos, sin};
use crate::node::Quoted;
use std::collections::{BTreeSet, HashMap};
use std::f64::consts::PI;

type Point = [f64; 2];

#[derive(Clone, Debug)]
pub struct Path {
    /// The first point is repeated at the end if the path is closed.
    pub points: Vec<Point>,
    pub closed: bool,
}

#[derive(Clone, Debug, Default)]
pub struct Dimension {
    pub kind: i32,
    /// Group codes 10 to 16 and 20 to 26.
    pub coords: [Point; 7],
    pub angle: f64,
    pub name: Vec<u8>,
}

#[derive(Clone, Debug, Default)]
pub struct Drawing {
    pub paths: Vec<Path>,
    pub dimensions: Vec<Dimension>,
}

pub struct Options<'a> {
    pub curve: Discretizer,
    /// Everything is read if this is empty.
    pub layer: &'a [u8],
    pub origin: Point,
    pub scale: f64,
}

/// Joins points that are almost equal.
#[derive(Default)]
struct Grid {
    cells: HashMap<(i64, i64), Vec<usize>>,
}

impl Grid {
    const SIZE: f64 = 0.0009765625;

    /// The cell of a point, or an existing one next to it.
    fn cell(&self, p: Point) -> (i64, i64) {
        let (x, y) = ((p[0] / Self::SIZE).round() as i64, (p[1] / Self::SIZE).round() as i64);
        if self.cells.contains_key(&(x, y)) {
            return (x, y);
        }
        let near = (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| (dx, dy)));
        let known = near.filter(|(dx, dy)| self.cells.contains_key(&(x.wrapping_add(*dx), y.wrapping_add(*dy))));
        let (dx, dy) = known.min_by_key(|(dx, dy)| dx.abs() + dy.abs()).unwrap_or((0, 0));
        (x.wrapping_add(dx), y.wrapping_add(dy))
    }

    fn add(&mut self, p: Point, line: usize) -> Point {
        let cell = self.cell(p);
        self.cells.entry(cell).or_default().push(line);
        [cell.0 as f64 * Self::SIZE, cell.1 as f64 * Self::SIZE]
    }

    fn lines(&self, p: Point) -> &[usize] {
        self.cells.get(&self.cell(p)).map_or(&[], Vec::as_slice)
    }
}

enum Problem {
    Value,
    Missing,
}

fn parse<T: std::str::FromStr>(data: &[u8]) -> Result<T, Problem> {
    std::str::from_utf8(data).ok().and_then(|t| t.parse().ok()).ok_or(Problem::Value)
}

/// What the group codes said about the entity being read.
#[derive(Default)]
struct Entity {
    layer: Vec<u8>,
    name: Vec<u8>,
    id: Vec<u8>,
    flags: i32,
    coords: [Point; 7],
    xs: Vec<f64>,
    ys: Vec<f64>,
    /// Also the ratio of an ellipse.
    radius: f64,
    /// Codes 41 and 42: the ends of an ellipse, or the scale of a block.
    pair: Point,
    /// Codes 50 and 51.
    angles: Point,
}

impl Entity {
    fn point(&self, i: usize) -> Result<Point, Problem> {
        match (self.xs.get(i), self.ys.get(i)) {
            (Some(x), Some(y)) => Ok([*x, *y]),
            _ => Err(Problem::Missing),
        }
    }
}

struct Reader<'a> {
    options: &'a Options<'a>,
    grid: Grid,
    lines: Vec<[Point; 2]>,
    blocks: HashMap<Vec<u8>, Vec<[Point; 2]>>,
    block_origins: HashMap<Vec<u8>, Point>,
    dimensions: Vec<Dimension>,
    in_entities: bool,
    in_blocks: bool,
    block: Vec<u8>,
    mode: Vec<u8>,
    entity: Entity,
    /// In the order found.
    unsupported: Vec<(Vec<u8>, u32)>,
}

impl Reader<'_> {
    fn is_wanted(&self) -> bool {
        self.options.layer.is_empty() || self.options.layer == self.entity.layer
    }

    fn line(&mut self, a: Point, b: Point) {
        let used = if self.in_entities { self.is_wanted() } else { self.in_blocks };
        if !used || !a.iter().chain(&b).all(|x| x.is_finite()) {
            return;
        }
        let i = self.lines.len();
        let line = [self.grid.add(a, i), self.grid.add(b, i)];
        if self.in_entities {
            self.lines.push(line);
        }
        if self.in_blocks && !self.block.is_empty() {
            self.blocks.entry(self.block.clone()).or_default().push(line);
        }
    }

    /// A curve in `n` steps.
    fn curve(&mut self, n: i32, at: impl Fn(f64) -> Point) {
        for i in 0..n {
            self.line(at(i as f64 / n as f64), at((i + 1) as f64 / n as f64));
        }
    }

    /// Stores the entity that ends where the next one starts.
    fn finish(&mut self) -> Result<(), Problem> {
        let curve = self.options.curve;
        let e = &self.entity;
        match self.mode.as_slice() {
            b"SECTION" => {
                self.in_entities = e.id == b"ENTITIES";
                self.in_blocks = e.id == b"BLOCKS";
            }
            b"LINE" => {
                let (a, b) = (e.point(0)?, e.point(1)?);
                self.line(a, b);
            }
            b"LWPOLYLINE" => {
                let n = e.xs.len().max(e.ys.len());
                let closed = e.flags & 1 != 0;
                for i in 1..n {
                    let (a, b) = (self.entity.point(i - 1)?, self.entity.point(i)?);
                    self.line(a, b);
                }
                if closed {
                    let (a, b) = (self.entity.point(n.wrapping_sub(1))?, self.entity.point(0)?);
                    self.line(a, b);
                }
            }
            b"CIRCLE" => {
                let (r, c) = (e.radius, e.point(0).ok());
                let n = curve.circle(r);
                let c = c.ok_or(Problem::Missing)?;
                self.curve_degrees(n, c, r, 0.0, 360.0);
            }
            b"ARC" => {
                let (r, c, [start, mut end]) = (e.radius, e.point(0)?, e.angles);
                while start > end {
                    end += 360.0;
                }
                let n = curve.segments(r, end - start).unwrap_or(1);
                self.curve_degrees(n, c, r, start, end - start);
            }
            b"ELLIPSE" => {
                let (c, axis, [start, mut end]) = (e.point(0)?, e.point(1)?, e.pair);
                while start > end {
                    end += 2.0 * PI;
                }
                let major = (axis[0] * axis[0] + axis[1] * axis[1]).sqrt();
                let minor = major * e.radius;
                let mut turn = (axis[0] / major).clamp(-1.0, 1.0).acos();
                if axis[1] < 0.0 {
                    turn = 2.0 * PI - turn;
                }
                let sweep = end - start;
                let n = curve.segments(major, sweep / (2.0 * PI) * 360.0).unwrap_or(1);
                let (s, k) = turn.sin_cos();
                self.curve(n, |t| {
                    let a = start + sweep * t;
                    let p = [a.cos() * major, a.sin() * minor];
                    [k * p[0] - s * p[1] + c[0], s * p[0] + k * p[1] + c[1]]
                });
            }
            b"INSERT" => {
                let base = self.block_origins.get(&e.id).copied().unwrap_or_default();
                let ([sx, sy], a, scale) = (e.pair, e.angles[0], self.options.scale);
                let lines = self.blocks.get(&e.id).cloned().unwrap_or_default();
                for line in lines {
                    let to = self.entity.point(0)?;
                    let [p, q] = line.map(|p| {
                        let (x, y) = ((p[0] - base[0]) * sx, (p[1] - base[1]) * sy);
                        let turned = [cos(a) * x - sin(a) * y, sin(a) * x + cos(a) * y];
                        [turned[0] * scale + to[0], turned[1] * scale + to[1]]
                    });
                    self.line(p, q);
                }
            }
            b"DIMENSION" if self.is_wanted() => self.dimensions.push(Dimension {
                kind: e.flags,
                coords: e.coords,
                angle: e.angles[0],
                name: e.name.clone(),
            }),
            b"BLOCK" => {
                let first = |v: &[f64]| v.first().copied().unwrap_or(0.0);
                self.block = e.id.clone();
                self.block_origins.insert(e.id.clone(), [first(&e.xs), first(&e.ys)]);
            }
            b"ENDBLK" => self.block.clear(),
            b"ENDSEC" => {}
            _ if self.in_blocks || (self.in_entities && self.is_wanted()) => {
                match self.unsupported.iter_mut().find(|u| u.0 == self.mode) {
                    Some(u) => u.1 += 1,
                    None => self.unsupported.push((self.mode.clone(), 1)),
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn curve_degrees(&mut self, n: i32, c: Point, r: f64, start: f64, sweep: f64) {
        for i in 0..n {
            let at = |i: i32| {
                let a = start + sweep * i as f64 / n as f64;
                [cos(a) * r + c[0], sin(a) * r + c[1]]
            };
            self.line(at(i), at(i + 1));
        }
    }

    fn group(&mut self, code: i32, data: &[u8]) -> Result<(), Problem> {
        let (raw, scale) = (self.in_blocks, self.options.scale);
        // Differences are not moved by the origin.
        let place = |x: f64, axis: usize, relative: bool| match (raw, relative) {
            (true, _) => x,
            (_, true) => x * scale,
            _ => (x - self.options.origin[axis]) * scale,
        };
        if (10..=16).contains(&code) || (20..=26).contains(&code) {
            let (i, axis) = ((code % 10) as usize, (code / 10 - 1) as usize);
            let x: f64 = parse(data)?;
            self.entity.coords[i][axis] = place(x, axis, matches!(i, 1 | 2 | 6));
            if i < 2 {
                let list = if axis == 0 { &mut self.entity.xs } else { &mut self.entity.ys };
                list.push(place(x, axis, false));
            }
            return Ok(());
        }
        let e = &mut self.entity;
        match code {
            0 => {
                self.finish()?;
                self.mode = data.into();
                self.entity = Entity::default();
                if data == b"INSERT" {
                    self.entity.pair = [1.0; 2];
                }
            }
            1 => e.name = data.into(),
            2 => e.id = data.into(),
            8 => e.layer = data.into(),
            40 => {
                e.radius = parse(data)?;
                if !raw {
                    e.radius *= scale;
                }
            }
            41 => e.pair[0] = parse(data)?,
            42 => e.pair[1] = parse(data)?,
            50 => e.angles[0] = parse(data)?,
            51 => e.angles[1] = parse(data)?,
            70 => e.flags = parse(data)?,
            _ => {}
        }
        Ok(())
    }

    /// Follows connected lines, starting with point `end` of a line.
    fn follow(&self, mut line: usize, mut end: usize, left: &mut BTreeSet<usize>) -> Vec<Point> {
        let mut points = vec![self.lines[line][end]];
        loop {
            let p = self.lines[line][1 - end];
            points.push(p);
            left.remove(&line);
            let cell = self.grid.cell(p);
            let next = self.grid.lines(p).iter().filter(|k| left.contains(k)).find_map(|k| {
                let side = (0..2).find(|j| self.grid.cell(self.lines[*k][*j]) == cell)?;
                Some((*k, side))
            });
            match next {
                Some(n) => (line, end) = n,
                None => return points,
            }
        }
    }

    fn paths(&self) -> Vec<Path> {
        let mut left: BTreeSet<usize> = (0..self.lines.len()).collect();
        let mut paths = Vec::new();
        let is_free = |i: usize, j: usize, left: &BTreeSet<usize>| {
            !self.grid.lines(self.lines[i][j]).iter().any(|k| *k != i && left.contains(k))
        };
        let open_end = |i: usize, left: &BTreeSet<usize>| (0..2).find(|j| is_free(i, *j, left)).map(|j| (i, j));
        // Taking lines away only ever frees the ends of a path that branches,
        // so all others need just one look.
        let mut from = 0;
        while let Some((i, j)) = left.range(from..).find_map(|i| open_end(*i, &left)) {
            let points = self.follow(i, j, &mut left);
            let touched = points.iter().flat_map(|p| self.grid.lines(*p)).filter(|k| left.contains(k)).min();
            from = touched.map_or(i, |t| i.min(*t));
            paths.push(Path { points, closed: false });
        }
        while let Some(i) = left.first().copied() {
            paths.push(Path { points: self.follow(i, 0, &mut left), closed: true });
        }
        paths
    }
}

/// Turns the closed paths before the first open one the same way.
fn unify_directions(paths: &mut [Path]) {
    for path in paths.iter_mut().take_while(|p| p.closed) {
        let p = &path.points;
        let mut b = 0;
        for i in 1..p.len() {
            if p[i][0] < p[b][0] {
                b = i;
            }
        }
        let a = if b == 0 { p.len() - 2 } else { b - 1 };
        let c = if b == p.len() - 1 { 1 } else { b + 1 };
        let angle = |i: usize| (p[i][0] - p[b][0]).atan2(p[i][1] - p[b][1]);
        if angle(a) < angle(c) {
            path.points.reverse();
        }
    }
}

/// Reads a file. One that cannot be opened gives a warning and nothing else.
pub fn read(file: &str, options: &Options) -> Result<Drawing, HardWarning> {
    let warn = |m| log_plain(Group::Warning, m);
    let Ok(data) = std::fs::read(file) else {
        warn(cat!("Can't open DXF file '", file, "'."))?;
        return Ok(Drawing::default());
    };
    let mut r = Reader {
        options,
        grid: Grid::default(),
        lines: Vec::new(),
        blocks: HashMap::new(),
        block_origins: HashMap::new(),
        dimensions: Vec::new(),
        in_entities: false,
        in_blocks: false,
        block: Vec::new(),
        mode: Vec::new(),
        entity: Entity::default(),
        unsupported: Vec::new(),
    };
    let lines: Vec<&[u8]> = data.split(|b| *b == b'\n').map(<[u8]>::trim_ascii).collect();
    for (i, pair) in lines.chunks(2).enumerate() {
        let id = pair[0];
        let Ok(code) = parse::<i32>(id) else {
            // The end of the file is no surprise.
            if 2 * i + 2 < lines.len() {
                warn(cat!("Illegal ID '", id, "' in `", file, "'"))?;
            }
            break;
        };
        let value = pair.get(1).copied().unwrap_or_default();
        match r.group(code, value) {
            Ok(()) => {}
            Err(Problem::Value) => warn(cat!("Illegal value '", value, "'in `", file, "'"))?,
            Err(Problem::Missing) => warn(cat!("Not enough input values for ", value, ". in '", file, "'"))?,
        }
    }
    let shown = fileutils::uncomplete(file, "");
    for (kind, count) in r.unsupported.iter().rev() {
        let m = cat!("Unsupported DXF Entity '", kind, "' (", format!("{count:x}"), ") in ");
        warn(if options.layer.is_empty() {
            cat!(m, Quoted(shown.as_bytes()), ".")
        } else {
            cat!(m, "layer '", options.layer, "' of ", shown)
        })?;
    }
    let mut paths = r.paths();
    unify_directions(&mut paths);
    Ok(Drawing { paths, dimensions: r.dimensions })
}
