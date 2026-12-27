//! `dxf_dim()` and `dxf_cross()`.

use crate::builtins::Env;
use crate::cat;
use crate::context::Stop;
use crate::curve::Discretizer;
use crate::dxf::{self, Drawing, Options};
use crate::math::{atan2, cos, sin};
use crate::params::Args;
use crate::value::Value;
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::SystemTime;

/// What a result depends on. Numbers are kept as bits.
type Key = (String, [Vec<u8>; 2], [u64; 3], Option<SystemTime>, u64);

thread_local! {
    static KNOWN: RefCell<HashMap<Key, Vec<f64>>> = RefCell::default();
}

pub fn dim(env: &Env, args: Args) -> Result<Value, Stop> {
    read(env, args, |drawing, asked| {
        let all = asked.name.is_empty();
        let Some(d) = drawing.dimensions.iter().find(|d| all || d.name == asked.name) else {
            let what = cat!("Can't find dimension '", asked.name, "' in '", asked.file, "', layer '", asked.layer, "'!");
            return Err(what);
        };
        let c = &d.coords;
        let between = |a: usize, b: usize| [c[a][0] - c[b][0], c[a][1] - c[b][1]];
        let length = |[x, y]: [f64; 2]| (x * x + y * y).sqrt();
        // These mix up the axes, as the original does.
        let angle = |[x, y]: [f64; 2]| atan2(x, y);
        Ok(vec![match d.kind & 7 {
            0 => {
                let [x, y] = between(4, 3);
                (x * cos(d.angle) + y * sin(d.angle)).abs()
            }
            1 => length(between(4, 3)),
            2 => (angle(between(0, 5)) - angle(between(4, 3))).abs(),
            3 | 4 => length(between(5, 0)),
            6 => c[3][if d.kind & 64 != 0 { 0 } else { 1 }],
            _ => return Err(cat!(
                "Dimension '", asked.name, "' in '", asked.file, "', layer '", asked.layer, "' has unsupported type!"
            )),
        }])
    })
}

pub fn cross(env: &Env, args: Args) -> Result<Value, Stop> {
    read(env, args, |drawing, asked| {
        let lines: Vec<_> = drawing.paths.iter().filter(|p| p.points.len() == 2).take(2).collect();
        let found = if let [a, b] = lines.as_slice() {
            let ([p1, p2], [p3, p4]) = ([a.points[0], a.points[1]], [b.points[0], b.points[1]]);
            let d = (p4[1] - p3[1]) * (p2[0] - p1[0]) - (p4[0] - p3[0]) * (p2[1] - p1[1]);
            let u = ((p4[0] - p3[0]) * (p1[1] - p3[1]) - (p4[1] - p3[1]) * (p1[0] - p3[0])) / d;
            (d != 0.0).then(|| vec![p1[0] + u * (p2[0] - p1[0]), p1[1] + u * (p2[1] - p1[1])])
        } else {
            None
        };
        found.ok_or_else(|| cat!("Can't find cross in '", asked.file, "', layer '", asked.layer, "'!"))
    })
}

struct Asked {
    file: Vec<u8>,
    layer: Vec<u8>,
    name: Vec<u8>,
}

/// Finds the numbers in a drawing, or says why there are none.
type Find = fn(&Drawing, &Asked) -> Result<Vec<f64>, Vec<u8>>;

fn read(env: &Env, args: Args, find: Find) -> Result<Value, Stop> {
    let p = env.session.parameters(args, env.loc, &[], &["file", "layer", "origin", "scale", "name"])?;
    let raw = match p.find("file") {
        Some(f) => env.session.deep(f.text())?,
        None => Vec::new(),
    };
    let given = p.get("origin");
    let origin = given.vec2();
    if p.find("origin").is_some() && !origin.is_some_and(|o| o.iter().all(|x| x.is_finite())) {
        env.warn(cat!(env.name, "(..., origin=", env.session.deep(given.echo_text())?, ") could not be converted"))?;
    }
    let origin = origin.unwrap_or_default();
    let scale = p.number("scale", 1.0);
    let path = env.file(&raw);
    let Ok(meta) = std::fs::metadata(&path) else {
        env.warn(cat!("Can't open DXF file '", raw, "'!"))?;
        return Ok(Value::UNDEF);
    };
    let asked = Asked { file: raw, layer: p.string("layer", ""), name: p.string("name", "") };
    let numbers = [origin[0], origin[1], scale].map(f64::to_bits);
    let names = [asked.layer.clone(), asked.name.clone()];
    let key: Key = (format!("{} {path}", env.name), names, numbers, meta.modified().ok(), meta.len());
    let known = KNOWN.with(|k| k.borrow().get(&key).cloned());
    let result = match known {
        Some(r) => r,
        None => {
            env.session.depends_on(path.clone());
            // The original has always used 36 segments here.
            let curve = Discretizer { fn_: 36.0, fs: 2.0, fa: 12.0, fe: 0.0 };
            let drawing = dxf::read(&path, &Options { curve, layer: &asked.layer, origin, scale })?;
            match find(&drawing, &asked) {
                Ok(r) => {
                    KNOWN.with(|k| k.borrow_mut().insert(key, r.clone()));
                    r
                }
                Err(why) => {
                    env.warn(why)?;
                    return Ok(Value::UNDEF);
                }
            }
        }
    };
    Ok(match result.as_slice() {
        [one] => Value::Number(*one),
        many => Value::numbers(many),
    })
}
