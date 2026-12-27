//! DXF: outlines as polylines on one layer.

use crate::vector::V2;
use crate::Geometry;
use cygnus_core::numfmt::stream;

/// What drawing programs expect to find before the outlines. The names in
/// braces are the corners of the drawing.
const HEADER: &str = include_str!("dxf_header.txt");

pub fn write(g: &Geometry) -> String {
    match g {
        Geometry::List(l) => l.iter().map(write).collect(),
        Geometry::Polygon(p) => {
            let mut low = [f64::MAX; 2];
            let mut high = [f64::MIN; 2];
            for p in p.points() {
                for i in 0..2 {
                    low[i] = low[i].min(p[i]);
                    high[i] = high[i].max(p[i]);
                }
            }
            let corners = [("{x0}", low[0]), ("{y0}", low[1]), ("{x1}", high[0]), ("{y1}", high[1])];
            let mut out = corners.iter().fold(HEADER.to_string(), |h, (name, x)| h.replace(name, &stream(*x)));
            out += "  0\nSECTION\n  2\nENTITIES\n";
            for o in &p.outlines {
                out += &entity(&o.points);
            }
            out + "  0\nENDSEC\n  0\nEOF\n"
        }
        _ => String::new(),
    }
}

fn entity(points: &[V2]) -> String {
    let (kind, class) = match points.len() {
        1 => ("POINT", "AcDbPoint"),
        2 => ("LINE", "AcDbLine"),
        _ => ("LWPOLYLINE", "AcDbPolyline"),
    };
    let mut out = format!("  0\n{kind}\n100\nAcDbEntity\n  8\n0\n100\n{class}\n");
    if kind == "LWPOLYLINE" {
        out += &format!(" 90\n{}\n 70\n1\n", points.len());
    }
    for (i, p) in points.iter().enumerate() {
        // The second point of a line has codes of its own.
        let second = usize::from(kind == "LINE" && i == 1);
        out += &format!(" {}\n{}\n {}\n{}\n", 10 + second, stream(p[0]), 20 + second, stream(p[1]));
    }
    out
}
