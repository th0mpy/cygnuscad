//! The sheet that asks how to export, while the design is being rendered.

use crate::engine::{Extent, Result3d};
use crate::i18n::tr;
use crate::menus::Command;
use crate::window::Window;
use crate::{badge, bound, dialogs, float, look, settings, ui};
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::*;
use cygnus_core::format::Format;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

type Choices = &'static [(Format, &'static str, &'static str)];

/// The formats with what they are good for.
const SOLID: Choices = &[
    (Format::ThreeMf, "3MF", "For printing"),
    (Format::BinaryStl, "STL", "For printing"),
    (Format::Obj, "OBJ", "For 3D programs"),
    (Format::Off, "OFF", "For meshes"),
    (Format::Pov, "POV", "For POV-Ray"),
    (Format::Wrl, "WRL", "For VRML"),
];
const FLAT: Choices = &[
    (Format::Svg, "SVG", "For cutters and the web"),
    (Format::Dxf, "DXF", "For cutters and CAD"),
    (Format::Pdf, "PDF", "For paper"),
];
const ALWAYS: Choices = &[
    (Format::Png, "Image", "PNG of this view"),
    (Format::Csg, "CSG", "The design, worked out"),
];

/// Kept in one place, as files of both kinds end in `.stl`.
const STL_KIND: &str = "export-stl/kind";

/// What came of rendering the design.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outcome {
    pub result: Option<Result3d>,
    pub extent: Option<Extent>,
    /// Whether it encloses a volume, once that is known.
    pub closed: Option<bool>,
    pub problems: usize,
}

impl Outcome {
    /// What to say about it, and whether that is good.
    fn text(&self) -> (String, bool) {
        let result = match self.result {
            Some(r) if !r.empty => r,
            _ if self.problems > 0 => return (tr("The design has a problem that has to be solved first."), false),
            _ => return (tr("The design is empty."), false),
        };
        let size = self.extent.as_ref().map_or(String::new(), |e| format!("{} · ", badge::size(e)));
        let (what, good) = match (result.dimension, self.closed) {
            (3, None) => (tr("solid"), true),
            (3, Some(true)) => (tr("solid, ready to print"), true),
            (3, Some(false)) => (tr("the surface has gaps or crosses itself, so it may not print"), false),
            _ => (tr("flat"), true),
        };
        (format!("{size}{what}"), good)
    }

    fn formats(&self) -> Vec<(Format, &'static str, &'static str)> {
        let fits = match self.result {
            Some(r) if r.empty => return Vec::new(),
            Some(r) if r.dimension == 3 => SOLID,
            Some(_) => FLAT,
            None => return Vec::new(),
        };
        fits.iter().chain(ALWAYS).copied().collect()
    }
}

/// The key that says with which format to begin.
fn first_key(format: Format) -> Option<&'static str> {
    let has = |c: Choices| c.iter().any(|f| f.0 == format);
    match () {
        _ if has(SOLID) || format == Format::AsciiStl => Some("advanced/toolbarExport3D"),
        _ if has(FLAT) => Some("advanced/toolbarExport2D"),
        _ => None,
    }
}

pub struct Sheet {
    me: Weak<Sheet>,
    owner: std::rc::Weak<Window>,
    ns: Retained<NSWindow>,
    all: Retained<NSStackView>,
    text: Retained<NSTextField>,
    progress: Retained<NSProgressIndicator>,
    formats: Retained<NSStackView>,
    buttons: RefCell<Vec<(Format, Retained<NSButton>)>>,
    more: Retained<NSButton>,
    options: Retained<NSStackView>,
    print: Retained<NSButton>,
    export: Retained<NSButton>,
    format: Cell<Option<Format>>,
}

impl Sheet {
    pub fn open(owner: &Window, name: &str) -> Rc<Sheet> {
        let title = ui::label(&tr("Export %1").replace("%1", name));
        title.setFont(Some(&ui::interface_font(4.0, true)));
        title.setLineBreakMode(NSLineBreakMode::ByTruncatingMiddle);
        let text = ui::note("Rendering…");
        text.setTextColor(Some(&look::soft()));
        let progress = NSProgressIndicator::new(ui::mtm());
        progress.setIndeterminate(false);
        progress.setMaxValue(1.0);
        let formats = ui::column(&[]);
        formats.setSpacing(8.0);
        let options = ui::column(&[]);
        options.setHidden(true);
        let weak = owner.weak();
        let sheet = Rc::new_cyclic(|me: &Weak<Sheet>| {
            let call = |f: fn(&Sheet)| {
                let me = me.clone();
                move || {
                    if let Some(s) = me.upgrade() {
                        f(&s);
                    }
                }
            };
            let more = ui::button("Options for This Format", call(|s| s.toggle_options()));
            more.setBordered(false);
            let print = ui::button("Send to 3D Printer...", call(|s| {
                s.close();
                if let Some(w) = s.owner.upgrade() {
                    w.perform(Command::Print);
                }
            }));
            let cancel = ui::button("Cancel", call(|s| {
                let owner = s.owner.upgrade();
                s.close();
                if let Some(w) = owner {
                    w.stop_rendering();
                }
            }));
            cancel.setKeyEquivalent(&ui::ns("\u{1b}"));
            let export = float::main_button("Export...", 26.0, call(|s| s.go()));
            export.setKeyEquivalent(&ui::ns("\r"));
            let last = ui::row(&[&print, &ui::spacer(), &cancel, &export]);
            let all = ui::column(&[&title, &text, &progress, &formats, &more, &options, &last]);
            all.setSpacing(12.0);
            ui::inset(&all, 20.0);
            ui::stretch(&all, &[&title, &text, &progress, &formats, &options, &last]);
            ui::width(&all, 480.0);
            let ns = ui::window("Export", &all, NSWindowStyleMask::Titled);
            Sheet {
                me: me.clone(),
                owner: weak,
                ns,
                all,
                text,
                progress,
                formats,
                buttons: RefCell::default(),
                more,
                options,
                print,
                export,
                format: Cell::new(None),
            }
        });
        sheet.choose(None);
        sheet.print.setHidden(true);
        sheet.fit();
        owner.ns.beginSheet_completionHandler(&sheet.ns, None);
        sheet
    }

    pub fn close(&self) {
        if let Some(w) = self.ns.sheetParent() {
            w.endSheet(&self.ns);
        }
        if let Some(w) = self.owner.upgrade() {
            w.forget_sheet();
        }
    }

    pub fn show_progress(&self, part: f64) {
        self.progress.setDoubleValue(part);
    }

    /// Shows what fits the design, when that is known.
    pub fn show(&self, o: &Outcome) {
        let (text, good) = o.text();
        let sign = if good { "" } else { "⚠︎ " };
        let font = ui::interface_font(0.0, false);
        let all = ui::styled(sign, &font, Some(&NSColor::systemOrangeColor()), None);
        all.appendAttributedString(&ui::styled(&text, &font, Some(&look::soft()), None));
        self.text.setAttributedStringValue(&all);
        self.progress.setHidden(true);
        let solid = o.result.is_some_and(|r| r.dimension == 3 && !r.empty);
        self.print.setHidden(!solid);
        let formats = o.formats();
        if self.buttons.borrow().len() != formats.len() {
            self.list(&formats);
        }
        self.fit();
    }

    fn list(&self, formats: &[(Format, &'static str, &'static str)]) {
        for v in self.formats.arrangedSubviews().iter() {
            v.removeFromSuperview();
        }
        let mut all = Vec::new();
        for line in formats.chunks(4) {
            let row = ui::row(&[]);
            row.setSpacing(8.0);
            for (format, name, what) in line {
                let (me, f) = (self.me.clone(), *format);
                let b = ui::button("", move || {
                    if let Some(s) = me.upgrade() {
                        s.choose(Some(f));
                    }
                });
                let words = ui::styled(name, &ui::interface_font(0.0, true), Some(&NSColor::labelColor()), None);
                let small = ui::styled(&format!("\n{}", tr(what)), &ui::interface_font(-3.0, false), Some(&look::soft()), None);
                words.appendAttributedString(&small);
                b.setButtonType(NSButtonType::MomentaryChange);
                b.setAttributedTitle(&words);
                b.setBordered(false);
                b.setWantsLayer(true);
                if let Some(cell) = b.cell() {
                    cell.setWraps(true);
                }
                b.setAccessibilityLabel(Some(&ui::ns(&format!("{name}, {}", tr(what)))));
                ui::width(&b, 104.0);
                ui::height(&b, 56.0);
                row.addArrangedSubview(&b);
                all.push((*format, b));
            }
            self.formats.addArrangedSubview(&row);
        }
        let first = ["advanced/toolbarExport3D", "advanced/toolbarExport2D"].map(|k| Format::by_name(&settings::text(k)));
        let binary = |f: Format| if f == Format::AsciiStl { Format::BinaryStl } else { f };
        let usual = formats.iter().find(|f| first.iter().flatten().any(|u| binary(*u) == f.0)).or(formats.first());
        let usual = usual.map(|f| f.0);
        *self.buttons.borrow_mut() = all;
        self.choose(usual);
    }

    fn choose(&self, format: Option<Format>) {
        self.format.set(format);
        for (f, b) in self.buttons.borrow().iter() {
            let on = Some(*f) == format;
            if let Some(l) = b.layer() {
                l.setCornerRadius(look::FLOAT_RADIUS);
                l.setBackgroundColor(Some(&NSColor::grayColor().colorWithAlphaComponent(0.18).CGColor()));
                l.setBorderColor(Some(&look::plain(look::ACCENT).CGColor()));
                l.setBorderWidth(if on { 2.0 } else { 0.0 });
            }
            // For those who listen to the screen.
            // SAFETY: a number is a value that buttons have.
            unsafe { b.setAccessibilityValue(Some(&NSNumber::numberWithBool(on))) };
        }
        self.export.setEnabled(format.is_some());
        self.export.setAlphaValue(if format.is_some() { 1.0 } else { 0.5 });
        self.more.setHidden(!format.is_some_and(|f| f == Format::BinaryStl || dialogs::has_options(f)));
        self.fill_options(!self.options.isHidden());
    }

    fn toggle_options(&self) {
        self.fill_options(self.options.isHidden());
    }

    fn fill_options(&self, open: bool) {
        for v in self.options.arrangedSubviews().iter() {
            v.removeFromSuperview();
        }
        let content = self.format.get().and_then(|f| match f {
            Format::BinaryStl => Some(ui::column(&[&bound::choice(STL_KIND, &[("binstl", "Binary, smaller"), ("asciistl", "Text (ascii)")])])),
            f => dialogs::options_of(f),
        });
        let open = open && content.is_some();
        if let Some(c) = content.filter(|_| open) {
            self.options.addArrangedSubview(&c);
        }
        self.options.setHidden(!open);
        let sign = if open { "▾" } else { "▸" };
        self.more.setTitle(&ui::ns(&format!("{sign} {}", tr("Options for This Format"))));
        self.fit();
    }

    /// As large as what is in it, growing downwards.
    fn fit(&self) {
        let size = self.all.fittingSize();
        let mut frame = self.ns.frame();
        let new = self.ns.frameRectForContentRect(NSRect::new(NSPoint::ZERO, size)).size;
        frame.origin.y += frame.size.height - new.height;
        frame.size = new;
        self.ns.setFrame_display(frame, true);
    }

    fn go(&self) {
        let Some(chosen) = self.format.get() else { return };
        let format = if chosen == Format::BinaryStl && settings::text(STL_KIND) == "asciistl" { Format::AsciiStl } else { chosen };
        if let Some(key) = first_key(format) {
            settings::set(key, format.name());
        }
        let owner = self.owner.upgrade();
        self.close();
        if let Some(w) = owner {
            ui::later(move || w.export_ready(format));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_fits() {
        let extent = Some(Extent { size: [40.0, 20.0, 5.0], flat: false, exact: true });
        let solid = Outcome { result: Some(Result3d { dimension: 3, empty: false }), extent, closed: Some(true), problems: 0 };
        assert_eq!(solid.text(), ("40 × 20 × 5 mm · solid, ready to print".into(), true));
        assert!(!Outcome { closed: Some(false), ..solid }.text().1);
        assert!(solid.formats().iter().any(|f| f.0 == Format::ThreeMf) && solid.formats().iter().all(|f| f.0 != Format::Svg));
        let flat = Outcome { result: Some(Result3d { dimension: 2, empty: false }), ..solid };
        assert!(flat.formats().iter().any(|f| f.0 == Format::Svg) && flat.formats().iter().all(|f| f.0 != Format::Obj));
        let none = Outcome { result: None, extent: None, closed: None, problems: 1 };
        assert!(none.formats().is_empty() && !none.text().1);
        assert_eq!(first_key(Format::AsciiStl), Some("advanced/toolbarExport3D"));
        assert_eq!(first_key(Format::Png), None);
    }
}
