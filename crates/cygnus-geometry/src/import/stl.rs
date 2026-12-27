use super::{lines, point, words, Source};
use crate::mesh::{Builder, Mesh};
use crate::Logged;
use cygnus_core::cat;
use cygnus_core::diag::{log, Group};

const HEADER: usize = 84;
const FACET: usize = 50;

pub fn read(source: &Source) -> Logged<Mesh> {
    let Some(data) = source.read()? else { return Ok(Mesh::default()) };
    let count = data.get(80..HEADER).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]) as usize);
    if count.is_some_and(|n| data.len() == HEADER + FACET * n) {
        return Ok(read_binary(&data[HEADER..]));
    }
    if data.starts_with(b"solid") {
        return read_text(source, &data);
    }
    log(Group::Error, source.loc, "", cat!("STL format not recognized in '", source.path, "'."))?;
    Ok(Mesh::default())
}

fn read_binary(data: &[u8]) -> Mesh {
    let mut b = Builder::default();
    for facet in data.chunks_exact(FACET) {
        // The first three numbers are the normal.
        let at = |i: usize| f32::from_le_bytes([facet[i], facet[i + 1], facet[i + 2], facet[i + 3]]) as f64;
        let corner = |n: usize| [at(12 * n), at(12 * n + 4), at(12 * n + 8)];
        b.add_points(&[corner(1), corner(2), corner(3)]);
    }
    b.build()
}

fn read_text(source: &Source, data: &[u8]) -> Logged<Mesh> {
    let mut b = Builder::default();
    let mut corners = Vec::new();
    let mut lines = lines(data).skip(1);
    let mut last = (1, &data[..0]);
    let ended = loop {
        let Some((i, line)) = lines.next() else { break false };
        last = (i, line);
        let is = |word: &str| line.starts_with(word.as_bytes());
        if line.is_empty() || is("solid") || is("facet") || is("endfacet") {
            continue;
        } else if line == b"outer loop" {
            corners.clear();
        } else if line == b"endloop" {
            if corners.len() < 3 {
                source.error(i, "missing vertex", line)?;
            }
        } else if is("endsolid") {
            break true;
        } else if corners.len() >= 3 {
            source.error(i, "extra vertex", line)?;
            return Ok(Mesh::default());
        } else if let [b"vertex", x, y, z] = words(line)[..] {
            let Some(p) = point(&[x, y, z]) else {
                source.error(i, "can't parse vertex", line)?;
                return Ok(Mesh::default());
            };
            corners.push(p);
            if corners.len() == 3 {
                b.add_points(&corners);
            }
        }
    };
    if !ended {
        source.error(last.0, "file incomplete", last.1)?;
    } else if let Some((i, _)) = lines.find(|(_, l)| l.iter().any(|b| *b != 0 && !b.is_ascii_whitespace())) {
        log(Group::Warning, source.loc, "", cat!(
            "Ignoring data after the first solid, from line ", i, ", importing file '", source.path, "'"
        ))?;
    }
    Ok(b.build())
}
