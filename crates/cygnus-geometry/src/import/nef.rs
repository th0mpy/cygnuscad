//! Text files with Nef polyhedra of the CGAL library ("Selective Nef Complex").

use super::Source;
use crate::mesh::{Builder, Mesh};
use crate::polygon::{Outline, Polygon};
use crate::vector::V3;
use crate::Logged;
use cygnus_core::cat;
use cygnus_core::color::UNSET;
use cygnus_core::diag::{log_plain, Group};
use std::collections::HashSet;

type Read<T> = Result<T, String>;

struct Tokens<'a> {
    text: &'a str,
    line: usize,
}

impl<'a> Tokens<'a> {
    fn next(&mut self) -> &'a str {
        let start = self.text.len() - self.text.trim_start().len();
        self.line += self.text[..start].matches('\n').count();
        let rest = &self.text[start..];
        let end = match rest.chars().next() {
            Some('{' | '}' | ',' | '|') => 1,
            _ => rest.find(|c: char| c.is_whitespace() || "{},|".contains(c)).unwrap_or(rest.len()),
        };
        self.text = &rest[end..];
        &rest[..end]
    }

    fn expect(&mut self, what: &str) -> Read<()> {
        for word in what.split(' ') {
            let found = self.next();
            if found != word {
                return Err(format!("Line {}: expected '{word}' but found '{found}'", self.line));
            }
        }
        Ok(())
    }

    fn parse<T: std::str::FromStr>(&self, text: &str) -> Read<T> {
        text.parse().map_err(|_| format!("Line {}: '{text}' is not a valid number", self.line))
    }

    fn index(&mut self, count: usize) -> Read<usize> {
        let text = self.next();
        self.index_from(text, count)
    }

    fn index_from(&self, text: &str, count: usize) -> Read<usize> {
        let i = self.parse(text)?;
        if i < count { Ok(i) } else { Err(format!("Line {}: there is no item {i}", self.line)) }
    }

    /// Indices up to and including the next `end`.
    fn list(&mut self, end: &str, count: usize) -> Read<Vec<usize>> {
        let mut result = Vec::new();
        loop {
            let text = self.next();
            if text == end {
                return Ok(result);
            }
            result.push(self.index_from(text, count)?);
        }
    }

    /// Four whole numbers of any length, reduced so that they fit.
    fn coordinates(&mut self) -> Read<[f64; 4]> {
        let mut words = [""; 4];
        for w in &mut words {
            *w = self.next();
            let digits = w.strip_prefix('-').unwrap_or(w);
            if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return Err(format!("Line {}: '{w}' is not a whole number", self.line));
            }
        }
        let excess = words.iter().map(|w| w.len()).max().unwrap_or(0).saturating_sub(300);
        let mut result = [0.0; 4];
        for (r, w) in result.iter_mut().zip(words) {
            let short = &w[..w.len().saturating_sub(excess)];
            *r = if short.is_empty() || short == "-" { 0.0 } else { self.parse(short)? };
        }
        Ok(result)
    }

    /// The part between "|" and the end of an item, and the mark after it.
    fn geometry(&mut self) -> Read<([f64; 4], bool)> {
        self.expect("|")?;
        let c = self.coordinates()?;
        self.expect("}")?;
        Ok((c, self.mark()?))
    }

    fn mark(&mut self) -> Read<bool> {
        let text = self.next();
        Ok(self.parse::<u8>(text)? != 0)
    }

    fn start(&mut self) -> Read<()> {
        self.index(usize::MAX)?;
        self.expect("{")
    }
}

struct Facet {
    /// One corner of every outline.
    outlines: Vec<usize>,
    volume: usize,
    normal: V3,
}

struct Corner {
    edge: usize,
    next: usize,
}

fn parse(text: &str) -> Read<Mesh> {
    let mut t = Tokens { text, line: 1 };
    t.expect("Selective Nef Complex standard")?;
    let mut count = |name: &str| -> Read<usize> {
        t.expect(name)?;
        t.index(usize::MAX)
    };
    let vertices = count("vertices")?;
    let edges = count("halfedges")?;
    let facets = count("facets")?;
    let volumes = count("volumes")?;
    let corners = count("shalfedges")?;
    let loops = count("shalfloops")?;
    let areas = count("sfaces")?;

    let mut points: Vec<V3> = Vec::new();
    for _ in 0..vertices {
        t.start()?;
        // Ranges, which are not needed. They may be empty.
        while t.next() != "|" {
            if t.text.is_empty() {
                return Err("The file is not complete".into());
            }
        }
        let [x, y, z, w] = t.coordinates()?;
        if w == 0.0 {
            return Err(format!("Line {}: a point is infinitely far away", t.line));
        }
        points.push([x / w, y / w, z / w].map(|x| f64::from(x as f32)));
        t.expect("}")?;
        t.mark()?;
    }
    let mut sources = Vec::new();
    for _ in 0..edges {
        t.start()?;
        t.index(edges)?;
        t.expect(",")?;
        sources.push(t.index(vertices)?);
        t.expect(",")?;
        let isolated = t.mark()?;
        t.index(if isolated { areas } else { corners })?;
        t.geometry()?;
    }
    let mut sides = Vec::new();
    for _ in 0..facets {
        t.start()?;
        t.index(facets)?;
        t.expect(",")?;
        let outlines = t.list(",", corners)?;
        t.list(",", loops)?;
        let volume = t.index(volumes)?;
        let ([a, b, c, _], _) = t.geometry()?;
        sides.push(Facet { outlines, volume, normal: [a, b, c] });
    }
    let mut filled = Vec::new();
    for _ in 0..volumes {
        t.start()?;
        t.list("}", areas)?;
        filled.push(t.mark()?);
    }
    let mut around = Vec::new();
    for _ in 0..corners {
        t.start()?;
        let mut item = [0; 7];
        for (i, count) in item.iter_mut().zip([corners, corners, corners, edges, areas, corners, corners]) {
            *i = t.index(count)?;
            t.expect(",")?;
        }
        t.index(facets)?;
        t.geometry()?;
        around.push(Corner { edge: item[3], next: item[6] });
    }
    for _ in 0..loops {
        t.start()?;
        t.index(loops)?;
        t.expect(",")?;
        t.index(areas)?;
        t.expect(",")?;
        t.index(facets)?;
        t.geometry()?;
    }
    for _ in 0..areas {
        t.start()?;
        t.index(vertices)?;
        t.expect(",")?;
        t.list(",", corners)?;
        t.list(",", edges)?;
        t.list(",", loops)?;
        t.index(volumes)?;
        t.expect("}")?;
        t.mark()?;
    }

    let mut b = Builder::default();
    for f in sides.iter().filter(|f| !filled[f.volume]) {
        let mut outlines = Vec::new();
        for start in &f.outlines {
            let mut outline: Vec<V3> = Vec::new();
            let mut c = *start;
            for step in 0.. {
                let p = points[sources[around[c].edge]];
                if outline.last() != Some(&p) {
                    outline.push(p);
                }
                c = around[c].next;
                if c == *start {
                    break;
                }
                if step > corners {
                    return Err("The outline of a facet is not closed".into());
                }
            }
            if outline.len() > 1 && outline.first() == outline.last() {
                outline.pop();
            }
            if outline.len() >= 3 {
                outlines.push(outline);
            }
        }
        add_facet(&outlines, f.normal, &mut b);
    }
    Ok(b.build())
}

/// Adds a flat face that may have holes.
fn add_facet(outlines: &[Vec<V3>], normal: V3, b: &mut Builder) {
    let size = normal.map(f64::abs);
    let axis = (0..3).fold(0, |a, i| if size[i] > size[a] { i } else { a });
    // Seen along the axis from the side to which the normal points.
    let (mut u, mut v) = ((axis + 1) % 3, (axis + 2) % 3);
    if normal[axis] < 0.0 {
        std::mem::swap(&mut u, &mut v);
    }
    let flat = |o: &Vec<V3>| Outline { points: o.iter().map(|p| [p[u], p[v]]).collect(), positive: true };
    let polygon = Polygon { outlines: outlines.iter().map(flat).collect(), sanitized: true, convexity: 1 };
    let points: Vec<V3> = outlines.iter().flatten().copied().collect();
    for t in polygon.triangulate() {
        let face = t.map(|i| b.vertex(points[i as usize]));
        b.add_face(face, UNSET);
    }
}

/// The number of edges that have a face on one side only.
fn open_edges(mesh: &Mesh) -> usize {
    let mut open: HashSet<[u32; 2]> = HashSet::new();
    for f in &mesh.faces {
        for (i, a) in f.iter().enumerate() {
            let b = f[(i + 1) % f.len()];
            if !open.remove(&[b, *a]) {
                open.insert([*a, b]);
            }
        }
    }
    open.len()
}

pub fn read(source: &Source) -> Logged<Mesh> {
    let Some(data) = source.read()? else { return Ok(Mesh::default()) };
    match parse(&String::from_utf8_lossy(&data)) {
        Ok(mesh) => {
            let open = open_edges(&mesh);
            if open > 0 {
                log_plain(Group::Error, cat!("Non-manifold mesh encountered: ", open, " unconnected edges"))?;
            }
            Ok(mesh)
        }
        Err(e) => {
            log_plain(Group::Warning, cat!(
                "Failure trying to import '", source.path, "', import() at line ", source.loc.first_line
            ))?;
            log_plain(Group::None, cat!(e))?;
            Ok(Mesh::default())
        }
    }
}
