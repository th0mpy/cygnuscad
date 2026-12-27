use super::{number, point, trim, words, Source};
use crate::mesh::Mesh;
use crate::Logged;
use cygnus_core::color::Color;

struct Reader<'a> {
    source: &'a Source<'a>,
    data: &'a [u8],
    number: usize,
    line: &'a [u8],
}

impl<'a> Reader<'a> {
    fn fail<T>(&self, what: &str) -> Logged<Option<T>> {
        self.source.error(self.number, what, self.line)?;
        Ok(None)
    }

    /// Goes to the next line that has anything besides comments.
    fn next(&mut self, what: &str) -> Logged<Option<()>> {
        loop {
            self.number += 1;
            if self.data.is_empty() {
                self.line = &[];
                return self.fail(what);
            }
            let end = self.data.iter().position(|b| *b == b'\n');
            let (line, rest) = match end {
                Some(i) => (&self.data[..i], &self.data[i + 1..]),
                None => (self.data, &self.data[..0]),
            };
            self.data = rest;
            let end = line.iter().position(|b| *b == b'#').unwrap_or(line.len());
            self.line = trim(&line[..end]);
            if !self.line.is_empty() {
                return Ok(Some(()));
            }
        }
    }
}

/// Removes `word` from the start of the line if it is there.
fn take(line: &mut &[u8], word: &str) -> bool {
    match line.strip_prefix(word.as_bytes()) {
        Some(rest) => {
            *line = rest;
            true
        }
        None => false,
    }
}

pub fn read(source: &Source) -> Logged<Mesh> {
    let Ok(data) = std::fs::read(source.path) else {
        source.error(0, "File error", b"")?;
        return Ok(Mesh::default());
    };
    let mut reader = Reader { source, data: &data, number: 0, line: &[] };
    Ok(parse(&mut reader)?.unwrap_or_default())
}

/// `None` after telling what is wrong.
fn parse(r: &mut Reader) -> Logged<Option<Mesh>> {
    const NO_HEADER: &str = "bad header: end of file";
    if r.next(NO_HEADER)?.is_none() {
        return Ok(None);
    }
    let mut dimension = 3;
    let mut line = r.line;
    for prefix in ["ST", "C", "N"] {
        take(&mut line, prefix);
    }
    let four = take(&mut line, "4");
    let any = take(&mut line, "n");
    if take(&mut line, "OFF") {
        if take(&mut line, " BINARY") {
            r.line = trim(line);
            return r.fail("binary OFF format not supported");
        }
        r.line = trim(line);
        dimension += four as u32;
        if any {
            if r.line.is_empty() && r.next(NO_HEADER)?.is_none() {
                return Ok(None);
            }
            let word = words(r.line)[0];
            let Some(n) = number::<u32>(word) else { return r.fail("bad header: bad data for Ndim") };
            dimension = (n + dimension).saturating_sub(3);
            r.line = trim(&r.line[word.len()..]);
        }
    }
    if dimension != 3 {
        return r.fail(&format!("unhandled vertex dimensions ({dimension})"));
    }
    if r.line.is_empty() && r.next(NO_HEADER)?.is_none() {
        return Ok(None);
    }
    let counts = words(r.line);
    if counts.len() < 3 {
        return r.fail("bad header: missing data");
    }
    let count = |i: usize| number::<usize>(counts[i]);
    let (Some(vertices), Some(faces), Some(_)) = (count(0), count(1), count(2)) else {
        return r.fail("bad header: bad data");
    };
    if vertices < 1 || faces < 1 || r.data.is_empty() {
        return r.fail("bad header: not enough data");
    }
    let mut mesh = Mesh::default();
    for _ in 0..vertices {
        if r.data.is_empty() {
            break;
        }
        if r.next("reading vertices: end of file")?.is_none() {
            return Ok(None);
        }
        let words = words(r.line);
        if words.len() < 3 {
            return r.fail("can't parse vertex: not enough data");
        }
        let Some(p) = point(&words) else { return r.fail("can't parse vertex: bad data") };
        mesh.vertices.push(p);
    }
    for _ in 0..faces {
        if r.data.is_empty() {
            break;
        }
        if r.next("reading faces: end of file")?.is_none() {
            return Ok(None);
        }
        let words = words(r.line);
        let Some(n) = number::<usize>(words[0]) else { return r.fail("can't parse face: bad data") };
        if words.len() - 1 < n {
            return r.fail("can't parse face: missing indices");
        }
        let mut face = Vec::new();
        for word in &words[1..=n] {
            let Some(v) = number::<i32>(word) else { return r.fail("can't parse face: bad data") };
            if usize::try_from(v).is_ok_and(|v| v < mesh.vertices.len()) {
                face.push(v as u32);
            } else {
                // Shown as the original's unsigned 64-bit number.
                r.fail::<()>(&format!("ignored bad face vertex index: {}", v as i64 as u64))?;
            }
        }
        mesh.faces.push(face);
        if words.len() >= n + 4 {
            let mut color: Color = [0.0, 0.0, 0.0, 1.0];
            for (c, word) in color.iter_mut().zip(&words[n + 1..]) {
                *c = if word.contains(&b'.') {
                    match number::<f32>(word) {
                        Some(x) => ((x * 255.0) as i32) as f32 / 255.0,
                        None => {
                            r.fail::<()>("Parse error")?;
                            0.0
                        }
                    }
                } else {
                    let Some(x) = number::<i32>(word) else { return r.fail("can't parse face: bad data") };
                    x as f32 / 255.0
                };
            }
            mesh.face_colors.resize(mesh.faces.len() - 1, -1);
            mesh.face_colors.push(mesh.colors.len() as i32);
            mesh.colors.push(color);
        }
    }
    if !mesh.face_colors.is_empty() {
        mesh.face_colors.resize(mesh.faces.len(), -1);
    }
    Ok(Some(mesh))
}
