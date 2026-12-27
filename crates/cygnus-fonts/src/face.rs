//! A font at the size the original uses for all text.

use harfrust::font::charmap::{Encoding, EncodingKind};
use harfrust::font::glyph::outline::{DrawMemory, DrawOptions, OutlineGlyph, PathSink, UnscaledOutlineSink};
use harfrust::font::Font;
use harfrust::{Buffer, Feature, FontFuncs, GlyphId, Language, Script, ShapeOptions, ShaperFont};
use read_fonts::tables::glyf::PointFlags;
use read_fonts::types::NameId;
use read_fonts::TableProvider;

pub use harfrust::Direction;

/// The size of an em in the units used here: 100000 units at 100 dots per
/// inch, where a point is 1/72 inch.
const EM: i64 = 138_889;
/// Results are divided by this.
const UNIT: f64 = 1e5;

/// Points in units of the text size.
type Point = [f64; 2];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Segment {
    Move(Point),
    Line(Point),
    Quadratic(Point, Point),
    Cubic(Point, Point, Point),
}

/// All lengths are for a text size of one.
#[derive(Clone, Debug)]
pub struct Glyph {
    pub offset: Point,
    pub advance: Point,
    pub outline: Vec<Segment>,
    /// The lowest and highest corner, if there is anything to see.
    pub bounds: Option<[Point; 2]>,
}

pub struct Text<'a> {
    pub text: &'a str,
    pub direction: Direction,
    /// ISO 15924 code.
    pub script: &'a str,
    pub language: &'a str,
}

/// Lengths are for a text size of one.
#[derive(Clone, Debug)]
pub struct Metrics {
    pub ascent: f64,
    pub descent: f64,
    pub max_ascent: f64,
    pub max_descent: f64,
    pub interline: f64,
    pub family: String,
    pub style: String,
}

pub struct Face {
    font: Font,
    features: Vec<Feature>,
    encoding: Option<Encoding>,
    /// Characters below 256 are found at 0xf000.
    is_symbol: bool,
    /// Turns font units into the units used here, in 1/65536.
    scale: i64,
}

/// Rounds half away from zero.
fn mul_fix(x: i64, scale: i64) -> i64 {
    let product = x * scale;
    (product.abs() + 0x8000) / 0x10000 * product.signum()
}

fn div_fix(x: i64, scale: i64) -> i64 {
    ((x.abs() << 16) + scale / 2) / scale * x.signum()
}

fn round_down(x: i64) -> i64 {
    x & !63
}

/// Prefers Unicode, then symbols, then old Macintosh fonts.
fn choose_encoding(font: &Font) -> Option<Encoding> {
    let all: Vec<Encoding> = font.charmap().encodings().collect();
    let is_full = |e: &&Encoding| matches!(e.sfnt_ids(), Some((3, 10) | (0, 4)));
    let last = |kind| all.iter().rev().find(|e| e.kind() == kind);
    let full = all.iter().rev().filter(|e| e.kind() == EncodingKind::Unicode).find(is_full);
    full.or_else(|| last(EncodingKind::Unicode)).or_else(|| last(EncodingKind::MsSymbol)).copied()
}

/// Collects the points of an outline, in font units.
#[derive(Default)]
struct Points(Vec<Vec<([i64; 2], PointFlags)>>);

impl UnscaledOutlineSink for Points {
    fn start_contour(&mut self) {
        self.0.push(Vec::new());
    }

    fn point(&mut self, x: i32, y: i32, flags: PointFlags) {
        if let Some(contour) = self.0.last_mut() {
            contour.push(([x.into(), y.into()], flags));
        }
    }

    fn end_contour(&mut self) {}
}

/// An outline in the units used here, before the final division.
#[derive(Default)]
struct Outline {
    segments: Vec<Segment>,
    /// Around all points, including those off the curve.
    bounds: Option<[[i64; 2]; 2]>,
}

impl Outline {
    fn seen(&mut self, p: [i64; 2]) {
        let [low, high] = self.bounds.get_or_insert([p, p]);
        for i in 0..2 {
            low[i] = low[i].min(p[i]);
            high[i] = high[i].max(p[i]);
        }
    }

    /// Follows a contour of a TrueType font. Between two control points
    /// there is a point on the curve that is not stored.
    fn contour(&mut self, points: &[([i64; 2], PointFlags)]) {
        let real = |p: [i64; 2]| p.map(|x| x as f64 / UNIT);
        let middle = |a: [i64; 2], b: [i64; 2]| [(a[0] + b[0]) / 2, (a[1] + b[1]) / 2];
        let (Some(first), Some(last)) = (points.first(), points.last()) else { return };
        points.iter().for_each(|p| self.seen(p.0));
        let (start, rest) = if first.1.is_on_curve() {
            (first.0, &points[1..])
        } else if last.1.is_on_curve() {
            (last.0, &points[..points.len() - 1])
        } else {
            (middle(first.0, last.0), points)
        };
        self.segments.push(Segment::Move(real(start)));
        let mut controls: Vec<[i64; 2]> = Vec::new();
        for (p, flags) in rest {
            if !flags.is_on_curve() {
                if let ([c], true) = (controls.as_slice(), flags.is_off_curve_quad()) {
                    let on = middle(*c, *p);
                    self.segments.push(Segment::Quadratic(real(*c), real(on)));
                    controls.clear();
                }
                controls.push(*p);
                continue;
            }
            self.segment(&controls, *p);
            controls.clear();
        }
        self.segment(&controls, start);
    }

    fn segment(&mut self, controls: &[[i64; 2]], to: [i64; 2]) {
        let real = |p: [i64; 2]| p.map(|x| x as f64 / UNIT);
        self.segments.push(match controls {
            [] => Segment::Line(real(to)),
            [c] => Segment::Quadratic(real(*c), real(to)),
            [c, d, ..] => Segment::Cubic(real(*c), real(*d), real(to)),
        });
    }
}

/// Scales the outlines of fonts that are not TrueType.
struct Scaled<'a> {
    outline: &'a mut Outline,
    scale: f64,
    start: Option<[i64; 2]>,
}

impl Scaled<'_> {
    fn scaled(&mut self, x: f32, y: f32) -> [i64; 2] {
        let p = [x, y].map(|x| (f64::from(x) * self.scale).round() as i64);
        self.outline.seen(p);
        p
    }
}

impl PathSink for Scaled<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let p = self.scaled(x, y);
        self.start = Some(p);
        self.outline.segments.push(Segment::Move(p.map(|x| x as f64 / UNIT)));
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let p = self.scaled(x, y);
        self.outline.segment(&[], p);
    }

    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        let (c, p) = (self.scaled(cx, cy), self.scaled(x, y));
        self.outline.segment(&[c], p);
    }

    fn curve_to(&mut self, cx: f32, cy: f32, dx: f32, dy: f32, x: f32, y: f32) {
        let (c, d, p) = (self.scaled(cx, cy), self.scaled(dx, dy), self.scaled(x, y));
        self.outline.segment(&[c, d], p);
    }

    fn close(&mut self) {
        if let Some(p) = self.start {
            self.outline.segment(&[], p);
        }
    }
}

impl Face {
    pub(crate) fn new<'a>(font: Font, features: impl Iterator<Item = &'a str>) -> Self {
        let encoding = choose_encoding(&font);
        let symbols = encoding.filter(|e| e.kind() == EncodingKind::MsSymbol);
        let is_symbol = symbols.is_some_and(|e| font.charmap().codes(e).next().is_some_and(|c| c.0 >= 0xf000));
        let em = i64::from(font.units_per_em());
        let scale = ((EM << 16) + em / 2) / em;
        Face { features: features.filter_map(|f| f.parse().ok()).collect(), encoding, is_symbol, scale, font }
    }

    /// Text for a symbol font has to be valid, unlike other text.
    pub fn is_symbol(&self) -> bool {
        self.is_symbol
    }

    fn outline(&self, glyph: GlyphId) -> Outline {
        let mut out = Outline::default();
        match self.font.outline_glyphs().get(glyph) {
            Some(g @ OutlineGlyph::Glyf(_)) => {
                let mut points = Points::default();
                if g.draw_unscaled(DrawMemory::Scratch, &mut points).is_err() {
                    return out;
                }
                let shift = mul_fix(self.left(glyph), self.scale);
                for contour in &mut points.0 {
                    for (p, _) in contour.iter_mut() {
                        *p = p.map(|x| mul_fix(x, self.scale));
                        p[0] -= shift;
                    }
                    out.contour(contour);
                }
            }
            Some(g) => {
                let scale = self.scale as f64 / 65536.0;
                let mut sink = Scaled { outline: &mut out, scale, start: None };
                if g.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut sink).is_err() {
                    return Outline::default();
                }
            }
            None => {}
        }
        out
    }

    /// Where the origin of a TrueType glyph is in its own coordinates. This is
    /// almost always zero.
    fn left(&self, glyph: GlyphId) -> i64 {
        if !self.font.normalized_coords().is_empty() {
            return 0;
        }
        let tables = self.font.tables();
        let left = || {
            let glyf = tables.glyf().ok()?;
            let x_min = tables.loca(None).ok()?.get_glyf(glyph, &glyf).ok()??.x_min();
            Some(i64::from(x_min) - i64::from(tables.hmtx().ok()?.side_bearing(glyph)?))
        };
        left().unwrap_or(0)
    }

    fn has_vertical_metrics(&self) -> bool {
        self.font.tables().vmtx().is_ok_and(|t| !t.v_metrics().is_empty())
    }

    /// The height of a line for fonts without vertical metrics, in font units.
    fn vertical_advance(&self) -> i64 {
        let m = self.font.metrics();
        let line = m.typo_line.or(m.hhea_line).unwrap_or_default();
        f64::from(line.ascender.to_f32() - line.descender.to_f32()).round() as i64
    }

    pub fn shape(&self, text: &Text) -> Vec<Glyph> {
        let mut buffer = Buffer::new();
        if self.is_symbol {
            let codes = text.text.chars().map(u32::from);
            codes.for_each(|c| buffer.push(if c < 0x100 { 0xf000 + c } else { c }, 0));
        } else {
            buffer.push_str(text.text);
        }
        buffer.set_direction(text.direction);
        buffer.set_script(text.script.parse::<Script>().ok());
        buffer.set_language(text.language.parse::<Language>().ok());
        let em = i64::from(self.font.units_per_em());
        let size = ((self.scale * em + 0x8000) >> 16) as i32;
        let shaper = ShaperFont::new(&self.font).with_scale(size).with_font_funcs(Some(self));
        if harfrust::shape(&shaper, &mut buffer, ShapeOptions::new().features(&self.features)).is_err() {
            return Vec::new();
        }
        let real = |x: i32, y: i32| [f64::from(x) / UNIT, f64::from(y) / UNIT];
        let glyphs = buffer.glyph_infos().iter().zip(buffer.glyph_positions());
        glyphs
            .map(|(info, p)| {
                let outline = self.outline(GlyphId::new(info.glyph_id));
                let bounds = outline.bounds.map(|[low, high]| [low.map(round_down), high.map(|x| round_down(x + 63))]);
                let visible = bounds.filter(|[low, high]| low[0] < high[0] && low[1] < high[1]);
                Glyph {
                    offset: real(p.x_offset, p.y_offset),
                    advance: real(p.x_advance, p.y_advance),
                    outline: outline.segments,
                    bounds: visible.map(|b| b.map(|p| p.map(|x| x as f64 / UNIT))),
                }
            })
            .collect()
    }

    pub fn metrics(&self) -> Metrics {
        let m = self.font.metrics();
        let is_used = |l: &harfrust::font::metrics::LineBox| l.ascender.to_f32() != 0.0 || l.descender.to_f32() != 0.0;
        let typo = m.typo_line.filter(is_used);
        let hhea = m.hhea_line.filter(is_used);
        let line = if m.use_typo_metrics { typo.or(hhea) } else { hhea.or(typo) };
        let line = line.or_else(|| {
            m.win_line.map(|w| harfrust::font::metrics::LineBox {
                ascender: w.ascender,
                descender: w.descender,
                ..Default::default()
            })
        });
        let line = line.unwrap_or_default();
        let [ascender, descender, gap] = [line.ascender, line.descender, line.line_gap].map(|x| x.to_f32() as i64);
        let scaled = |x: i64| mul_fix(x, self.scale) as f64 / UNIT;
        let names = self.font.names();
        let name = |ids: [NameId; 3]| -> String {
            let found = ids.iter().find_map(|id| names.get(*id)?.english_or_first());
            found.map(|n| n.name().chars().collect()).unwrap_or_default()
        };
        Metrics {
            ascent: scaled(ascender),
            descent: scaled(descender),
            max_ascent: scaled(m.bounds.y_max.to_f32() as i64),
            max_descent: scaled(m.bounds.y_min.to_f32() as i64),
            interline: scaled(ascender - descender + gap),
            family: name([NameId::WWS_FAMILY_NAME, NameId::TYPOGRAPHIC_FAMILY_NAME, NameId::FAMILY_NAME]),
            style: name([NameId::WWS_SUBFAMILY_NAME, NameId::TYPOGRAPHIC_SUBFAMILY_NAME, NameId::SUBFAMILY_NAME]),
        }
    }
}

/// Answers questions of the shaper the way FreeType would.
impl FontFuncs for Face {
    fn nominal_glyph(&self, font: &ShaperFont, c: u32) -> Option<GlyphId> {
        let Some(encoding) = self.encoding else { return font.default_nominal_glyph(c) };
        let map = self.font.charmap();
        let is_low = c < 0x100 && encoding.kind() == EncodingKind::MsSymbol;
        map.map_code(encoding, c).or_else(|| if is_low { map.map_code(encoding, 0xf000 + c) } else { None })
    }

    fn glyph_h_advance(&self, _: &ShaperFont, glyph: GlyphId) -> i32 {
        let advance = f64::from(self.font.glyph_metrics().h_advance(glyph)).round();
        mul_fix(advance as i64, self.scale) as i32
    }

    fn glyph_v_advance(&self, font: &ShaperFont, glyph: GlyphId) -> i32 {
        if self.has_vertical_metrics() {
            return font.default_glyph_v_advance(glyph);
        }
        -mul_fix(self.vertical_advance(), self.scale) as i32
    }

    fn glyph_v_origin(&self, font: &ShaperFont, glyph: GlyphId) -> (i32, i32) {
        if self.has_vertical_metrics() {
            return font.default_glyph_v_origin(glyph);
        }
        // Centres the glyph in the height of a line.
        let [low, high] = self.outline(glyph).bounds.unwrap_or_default();
        let height = div_fix(high[1] - low[1], self.scale);
        let top = mul_fix((self.vertical_advance() - height) / 2, self.scale);
        (self.glyph_h_advance(font, glyph) / 2, (high[1] + top) as i32)
    }
}
