//! Statistics about the result, as messages or in a JSON file.

use crate::evaluate::{self, Backend};
use crate::export::{nef_counts, NefCounts};
use crate::{Geometry, Logged};
use cygnus_core::camera::Camera;
use cygnus_core::cat;
use cygnus_core::diag::{log_plain, Group};
use std::time::Duration;

fn clock(t: Duration) -> String {
    let s = t.as_secs();
    format!("{}:{:02}:{:02}.{:03}", s / 3600, s / 60 % 60, s % 60, t.subsec_millis())
}

/// The corners and the size of the bounding box.
fn bounds(g: &Geometry) -> [(&'static str, Vec<f64>); 3] {
    let b = g.bounds();
    let n = g.dimension() as usize;
    [("Min: ", b.min), ("Max: ", b.max), ("Size:", b.size())].map(|(name, v)| (name, v[..n].to_vec()))
}

fn yes(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

fn say(text: Vec<u8>) -> Logged<()> {
    log_plain(Group::None, text)
}

pub fn messages(enabled: impl Fn(&str) -> bool, g: Option<&Geometry>, camera: &Camera, time: Duration) -> Logged<()> {
    let list = |v: &[f64]| v.iter().map(|x| format!("{x:.2}")).collect::<Vec<_>>().join(", ");
    let [shapes, solids] = evaluate::kept_results();
    say(cat!("Geometries in cache: ", shapes.entries))?;
    say(cat!("Geometry cache size in bytes: ", shapes.bytes))?;
    say(cat!("CGAL Polyhedrons in cache: ", solids.entries))?;
    say(cat!("CGAL cache size in bytes: ", solids.bytes))?;
    say(cat!("Total rendering time: ", clock(time)))?;
    if let Some(g) = g {
        shape_messages(&enabled, g)?;
    }
    if enabled("camera") {
        say(cat!("Camera:"))?;
        say(cat!("   Translation: ", list(&camera.translation())))?;
        say(cat!("   Rotation:    ", list(&camera.rotation())))?;
        say(cat!("   Distance:    ", list(&[camera.distance])))?;
        say(cat!("   FOV:         ", list(&[camera.fov])))?;
    }
    Ok(())
}

fn shape_messages(enabled: impl Fn(&str) -> bool, g: &Geometry) -> Logged<()> {
    let list = |v: &[f64]| v.iter().map(|x| format!("{x:.2}")).collect::<Vec<_>>().join(", ");
    match g {
        Geometry::List(l) => {
            say(cat!("Top level object is a list of objects:"))?;
            say(cat!("   Objects:    ", l.len()))?;
        }
        Geometry::Polygon(p) => {
            say(cat!("Top level object is a 2D object:"))?;
            say(cat!("   Contours:   ", format!("{:6}", p.outlines.len())))?;
        }
        Geometry::Mesh(m) => {
            let kind = if m.triangular { "Triangles: " } else { "Facets:    " };
            say(cat!("Top level object is a 3D object (PolySet):"))?;
            say(cat!("   Convex:       ", yes(m.is_convex())))?;
            say(cat!("   ", kind, format!("{:6}", m.faces.len())))?;
        }
        Geometry::Solid(s) if evaluate::backend() == Backend::Cgal => {
            if let Some(c) = nef_counts(&s.to_mesh()) {
                nef_messages(&c)?;
            }
        }
        Geometry::Solid(s) => {
            say(cat!("   Top level object is a 3D object (manifold):"))?;
            for (name, value) in s.describe() {
                say(cat!("   ", name, value))?;
            }
        }
    }
    if enabled("bounding-box") && !matches!(g, Geometry::List(_)) {
        say(cat!("Bounding box:"))?;
        for (name, v) in bounds(g) {
            say(cat!("   ", name, " ", list(&v)))?;
        }
    }
    if let Geometry::Polygon(p) = g {
        if enabled("area") {
            say(cat!("Measurements:"))?;
            say(cat!("   Area: ", format!("{:.2}", p.area())))?;
        }
    }
    Ok(())
}

fn nef_messages(c: &NefCounts) -> Logged<()> {
    say(cat!("Top level object is a 3D object (Nef polyhedron):"))?;
    say(cat!("   Simple:     ", yes(c.simple)))?;
    for (name, n) in [
        ("Vertices:   ", c.vertices),
        ("Halfedges:  ", c.edges * 2),
        ("Edges:      ", c.edges),
        ("Halffacets: ", c.facets * 2),
        ("Facets:     ", c.facets),
        ("Volumes:    ", c.volumes),
    ] {
        say(cat!("   ", name, format!("{n:6}")))?;
    }
    if !c.simple {
        log_plain(Group::UiWarning, cat!("Object may not be a valid 2-manifold and may need repair!"))?;
    }
    Ok(())
}

/// Keys are in alphabetical order, as in the original.
pub fn json(enabled: impl Fn(&str) -> bool, g: Option<&Geometry>, camera: &Camera, time: Duration) -> String {
    let mut parts = Vec::new();
    if enabled("cache") {
        let [shapes, solids] = evaluate::kept_results()
            .map(|c| format!("{{\"bytes\":{},\"entries\":{},\"max_size\":{}}}", c.bytes, c.entries, c.limit));
        parts.push(format!("\"cache\":{{\"cgal_cache\":{solids},\"geometry_cache\":{shapes}}}"));
    }
    if enabled("camera") {
        parts.push(format!(
            "\"camera\":{{\"distance\":{:?},\"fov\":{:?},\"rotation\":{:?},\"translation\":{:?}}}",
            camera.distance, camera.fov, camera.rotation(), camera.translation()
        ));
    }
    if let Some(g) = g.filter(|g| enabled("geometry") && !matches!(g, Geometry::List(_))) {
        let mut values = Vec::new();
        if enabled("bounding-box") {
            let [(_, min), (_, max), (_, size)] = bounds(g);
            values.push(format!("\"bounding_box\":{{\"max\":{max:?},\"min\":{min:?},\"size\":{size:?}}}"));
        }
        let dimensions = format!("\"dimensions\":{}", g.dimension());
        match g {
            Geometry::Polygon(p) => values.extend([
                format!("\"contours\":{}", p.outlines.len()),
                format!("\"convex\":{}", p.is_convex()),
                dimensions,
            ]),
            Geometry::Mesh(m) => values.extend([
                format!("\"convex\":{}", m.is_convex()),
                dimensions,
                format!("\"facets\":{}", m.faces.len()),
                format!("\"triangular\":{}", m.triangular),
            ]),
            Geometry::Solid(s) if evaluate::backend() == Backend::Cgal => {
                values.push(dimensions);
                if let Some(c) = nef_counts(&s.to_mesh()) {
                    values.push(format!(
                        "\"edges\":{},\"facets\":{},\"simple\":{},\"vertices\":{},\"volumes\":{}",
                        c.edges, c.facets, c.simple, c.vertices, c.volumes
                    ));
                }
            }
            Geometry::Solid(s) => {
                let (vertices, facets) = s.counts();
                let counts = format!("\"facets\":{facets},\"simple\":true,\"vertices\":{vertices}");
                values.extend([dimensions, counts]);
            }
            Geometry::List(_) => {}
        }
        parts.push(format!("\"geometry\":{{{}}}", values.join(",")));
    }
    if enabled("time") {
        let s = time.as_secs();
        parts.push(format!(
            "\"time\":{{\"hours\":{},\"milliseconds\":{},\"minutes\":{},\"seconds\":{},\"time\":\"{}\",\"total\":{}}}",
            s / 3600, time.subsec_millis(), s / 60 % 60, s % 60, clock(time), time.as_millis()
        ));
    }
    if parts.is_empty() { "null".into() } else { format!("{{{}}}", parts.join(",")) }
}
