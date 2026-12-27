use super::{lines, number, point, words, Source};
use crate::mesh::{Builder, Mesh};
use crate::Logged;
use cygnus_core::cat;
use cygnus_core::color::UNSET;
use cygnus_core::diag::{log_plain, Group};

/// Texture coordinates, normals, materials, names and groups.
const IGNORED: [&[u8]; 7] = [b"vt", b"vn", b"mtllib", b"usemtl", b"o", b"s", b"g"];

pub fn read(source: &Source) -> Logged<Mesh> {
    let Some(data) = source.read()? else { return Ok(Mesh::default()) };
    let mut b = Builder::default();
    let mut vertices = Vec::new();
    for (i, line) in lines(&data) {
        if line.is_empty() || line.starts_with(b"#") {
            continue;
        }
        let words = words(line);
        if words[0] == b"v" && words.len() >= 4 {
            let Some(p) = point(&words[1..]) else {
                source.error(i, "can't parse vertex", line)?;
                return Ok(Mesh::default());
            };
            vertices.push(b.vertex(p));
        } else if words[0] == b"f" && words.len() >= 2 {
            let mut face = Vec::new();
            for word in &words[1..] {
                let index = word.split(|c| *c == b'/').next().unwrap_or_default();
                let Some(n) = number::<i32>(index) else {
                    source.error(i, "can't parse face", line)?;
                    return Ok(Mesh::default());
                };
                // They start at one; negative ones count from the end.
                let n = if n < 0 { n as i64 + vertices.len() as i64 } else { n as i64 - 1 };
                match usize::try_from(n).ok().and_then(|n| vertices.get(n)) {
                    Some(v) => face.push(*v),
                    None => log_plain(Group::Warning, cat!(
                        "Index ", index, " out of range in file '", source.path, "', line ", i
                    ))?,
                }
            }
            b.add_face(face, UNSET);
        } else if !IGNORED.iter().any(|w| line.starts_with(w)) {
            log_plain(Group::Warning, cat!(
                "Unrecognized line '", line, "' in file '", source.path, "', line ", i
            ))?;
        }
    }
    Ok(b.build())
}
