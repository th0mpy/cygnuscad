//! The output formats and how they are named on the command line.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    AsciiStl,
    BinaryStl,
    Obj,
    Off,
    Wrl,
    ThreeMf,
    Dxf,
    Svg,
    NefDbg,
    Nef3,
    Csg,
    Param,
    Ast,
    Term,
    Echo,
    Png,
    Pdf,
    Pov,
}

/// `stl` is an alias, so it only works for reading a name.
pub const FORMATS: &[(&str, Format)] = &[
    ("asciistl", Format::AsciiStl),
    ("binstl", Format::BinaryStl),
    ("obj", Format::Obj),
    ("off", Format::Off),
    ("wrl", Format::Wrl),
    ("3mf", Format::ThreeMf),
    ("dxf", Format::Dxf),
    ("svg", Format::Svg),
    ("nefdbg", Format::NefDbg),
    ("nef3", Format::Nef3),
    ("csg", Format::Csg),
    ("param", Format::Param),
    ("ast", Format::Ast),
    ("term", Format::Term),
    ("echo", Format::Echo),
    ("png", Format::Png),
    ("pdf", Format::Pdf),
    ("pov", Format::Pov),
];

impl Format {
    pub fn by_name(name: &str) -> Option<Format> {
        let name = if name == "stl" { "asciistl" } else { name };
        FORMATS.iter().find(|f| f.0 == name).map(|f| f.1)
    }

    pub fn name(self) -> &'static str {
        FORMATS.iter().find(|f| f.1 == self).map_or("", |f| f.0)
    }

    /// Formats that do not need the finished geometry.
    pub fn can_preview(self) -> bool {
        matches!(
            self,
            Format::Ast | Format::Csg | Format::Param | Format::Echo | Format::Term | Format::Png
        )
    }
}
