//! Smaller windows: export options, texts, the start screen and so on.

use crate::bound::{self, group};
use crate::{resources, settings, ui};
use objc2::rc::Retained;
use objc2::AnyThread;
use objc2_app_kit::*;
use objc2_foundation::*;
use cygnus_core::format::Format;
use std::cell::RefCell;
use std::collections::HashMap;

thread_local! {
    /// Windows that stay until they are closed.
    static OPEN: RefCell<Vec<Retained<NSWindow>>> = const { RefCell::new(Vec::new()) };
}

/// Shows a window beside the main one.
pub fn show(w: Retained<NSWindow>) {
    w.makeKeyAndOrderFront(None);
    OPEN.with(|o| {
        let mut o = o.borrow_mut();
        o.retain(|w| w.isVisible() || w.isMiniaturized());
        o.push(w);
    });
}

/// Shows a window of which one is enough.
pub fn show_one(w: Retained<NSWindow>) {
    let open = OPEN.with(|o| o.borrow().iter().find(|x| x.isVisible() && x.title() == w.title()).cloned());
    match open {
        Some(w) => w.makeKeyAndOrderFront(None),
        None => show(w),
    }
}

const CLOSABLE: NSWindowStyleMask = NSWindowStyleMask::Titled
    .union(NSWindowStyleMask::Closable)
    .union(NSWindowStyleMask::Miniaturizable)
    .union(NSWindowStyleMask::Resizable);

/// A text that can be read and copied, not changed.
fn reader(size: NSSize) -> (Retained<NSScrollView>, Retained<NSTextView>) {
    let scroll = NSTextView::scrollableTextView(ui::mtm());
    let text = scroll.documentView().and_then(|d| d.downcast::<NSTextView>().ok()).expect("made with a text view");
    text.setEditable(false);
    text.setTextContainerInset(NSSize::new(6.0, 6.0));
    scroll.widthAnchor().constraintGreaterThanOrEqualToConstant(size.width).setActive(true);
    scroll.heightAnchor().constraintGreaterThanOrEqualToConstant(size.height).setActive(true);
    (scroll, text)
}

pub fn text_window(title: &str, content: &str) {
    let (scroll, text) = reader(NSSize::new(600.0, 420.0));
    text.setFont(Some(&ui::font(ui::MONO, 11.0)));
    text.setString(&ui::ns(content));
    text.setUsesFindBar(true);
    show(ui::window(title, &scroll, CLOSABLE));
}

/// A page that comes with the program.
fn page(name: &str) -> Option<Retained<NSAttributedString>> {
    let html = std::fs::read_to_string(resources::find(&format!("html/{name}"))?).ok()?;
    let data = NSData::with_bytes(html.as_bytes());
    // SAFETY: nothing is asked back about the document.
    unsafe { NSAttributedString::initWithHTML_documentAttributes(NSAttributedString::alloc(), &data, None) }
}

/// Shows a page, always dark on light since that is how they are written.
fn page_view(name: &str, size: NSSize) -> Retained<NSScrollView> {
    let (scroll, text) = reader(size);
    // SAFETY: the name is a constant.
    let light = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameAqua });
    scroll.setAppearance(light.as_deref());
    if let (Some(p), Some(store)) = (page(name), unsafe { text.textStorage() }) {
        store.setAttributedString(&p);
    }
    scroll
}

pub fn library_info(gpu: &str) {
    let more = format!("Input drivers: {}\n", crate::input::drivers());
    let info = cygnus_core::info::describe(&more, resources::folder().as_deref());
    text_window(&crate::about::own("OpenSCAD Detailed Library and Build Information"), &format!("{info}\nGraphics: {gpu}\n"));
}

/// The part of the settings that belongs to a format.
fn prefix(format: Format) -> Option<&'static str> {
    match format {
        Format::ThreeMf => Some("export-3mf"),
        Format::Pdf => Some("export-pdf"),
        Format::Svg => Some("export-svg"),
        _ => None,
    }
}

pub fn export_settings(format: Format) -> HashMap<String, String> {
    prefix(format).map(settings::section).unwrap_or_default()
}

fn paint(fill: &'static str, fill_color: &'static str, stroke: &'static str, stroke_color: &'static str, width: &'static str) -> Retained<NSStackView> {
    group("Fill and Stroke", &[
        &ui::row(&[&bound::flag(fill, "Fill Geometry"), &bound::color(fill_color)]),
        &ui::row(&[&bound::flag(stroke, "Stroke Outline"), &bound::color(stroke_color)]),
        &ui::row(&[&ui::label("Stroke Width:"), &bound::number(width, [0.01, 10.0, 0.1]), &ui::label("mm")]),
    ])
}

pub fn has_options(format: Format) -> bool {
    prefix(format).is_some()
}

/// The controls for the options of a format, if it has any.
pub fn options_of(format: Format) -> Option<Retained<NSStackView>> {
    let content = match format {
        Format::ThreeMf => three_mf(),
        Format::Pdf => pdf(),
        Format::Svg => ui::column(&[&paint(
            "export-svg/fill", "export-svg/fill-color", "export-svg/stroke", "export-svg/stroke-color", "export-svg/stroke-width",
        )]),
        _ => return None,
    };
    content.setSpacing(12.0);
    Some(content)
}

/// Asks how to export. False if the user changes their mind.
pub fn export_options(format: Format) -> bool {
    let Some(prefix) = prefix(format) else { return true };
    if format != Format::Svg && !settings::flag(&format!("{prefix}/always-show-dialog")) {
        return true;
    }
    let Some(content) = options_of(format) else { return true };
    match format {
        Format::ThreeMf => content.addArrangedSubview(&bound::flag("export-3mf/always-show-dialog", "Always show dialog")),
        Format::Pdf => content.addArrangedSubview(&bound::flag("export-pdf/always-show-dialog", "Always show dialog")),
        _ => {}
    }
    let before: Vec<_> = settings::keys(prefix).into_iter().map(|k| (settings::text(&k), k)).collect();
    let title = match format {
        Format::ThreeMf => "Export 3MF Options",
        Format::Pdf => "Export PDF Options",
        _ => "Export SVG Options",
    };
    let go_on = ui::dialog(title, &content, &["OK", "Cancel"]) == 0;
    if !go_on {
        before.iter().for_each(|(v, k)| settings::set(k, v));
    }
    go_on
}

fn three_mf() -> Retained<NSStackView> {
    const UNITS: bound::Names = &[
        ("micron", "Micron"), ("millimeter", "Millimeter (default)"), ("centimeter", "Centimeter"),
        ("meter", "Meter"), ("inch", "Inch"), ("foot", "Foot"),
    ];
    const COLORS: bound::Names = &[
        ("model", "Use colors from model and color scheme"),
        ("none", "No colors"),
        ("selected-only", "Use selected color for all objects"),
    ];
    let format = ui::form(&[
        ("Unit", &bound::choice("export-3mf/unit", UNITS)),
        ("Colors", &bound::choice("export-3mf/color-mode", COLORS)),
        ("", &bound::color("export-3mf/color")),
        ("Export colors as", &bound::choice("export-3mf/material-type", &[("color", "Color"), ("basematerial", "Base Material")])),
        ("Decimal precision", &bound::number("export-3mf/decimal-precision", [1.0, 16.0, 1.0])),
    ]);
    let meta = ui::column(&[
        &bound::flag("export-3mf/add-meta-data", "Meta data"),
        &ui::note("The fields Title, Application and CreationDate are always filled in the exported file when meta data is enabled."),
        &bound::text("export-3mf/meta-data-title", "Title, leave empty to use the file name"),
        &bound::text("export-3mf/meta-data-designer", "Designer"),
        &bound::text("export-3mf/meta-data-description", "Description"),
        &bound::text("export-3mf/meta-data-copyright", "Copyright"),
        &bound::text("export-3mf/meta-data-license-terms", "License terms"),
        &bound::text("export-3mf/meta-data-rating", "Rating"),
    ]);
    ui::width(&meta, 420.0);
    ui::column(&[&format, &meta])
}

fn pdf() -> Retained<NSStackView> {
    const SIZES: bound::Names = &[
        ("a6", "A6 (105 x 148 mm)"), ("a5", "A5 (148 x 210 mm)"), ("a4", "A4 (210x297 mm)"), ("a3", "A3 (297x420 mm)"),
        ("letter", "Letter (8.5x11 in)"), ("legal", "Legal (8.5x14 in)"), ("tabloid", "Tabloid (11x17 in)"),
    ];
    const WAYS: bound::Names =
        &[("portrait", "Portrait (Vertical)"), ("landscape", "Landscape (Horizontal)"), ("auto", "Auto")];
    const GRIDS: bound::Names = &[("2", "2mm"), ("2.5", "2.5mm"), ("4", "4mm"), ("5", "5mm"), ("10", "10mm")];
    let size = ui::form(&[
        ("Page Size", &bound::choice("export-pdf/paper-size", SIZES)),
        ("Page Orientation", &bound::choice("export-pdf/orientation", WAYS)),
    ]);
    let notes = group("Annotations", &[
        &bound::flag("export-pdf/show-filename", "Show Design Filename"),
        &bound::flag("export-pdf/show-scale", "Show Scale"),
        &bound::flag("export-pdf/show-scale-message", "Show Scale Usage"),
        &ui::row(&[&bound::flag("export-pdf/show-grid", "Show Grid"), &bound::choice("export-pdf/grid-size", GRIDS)]),
    ]);
    let meta = ui::column(&[
        &bound::flag("export-pdf/add-meta-data", "Meta data"),
        &ui::note("The fields Title, Creator and CreateDate are always filled in the exported file when meta data is enabled."),
        &bound::text("export-pdf/meta-data-title", "Title, leave empty to use the file name"),
        &bound::text("export-pdf/meta-data-author", "Author"),
        &bound::text("export-pdf/meta-data-subject", "Subject"),
        &bound::text("export-pdf/meta-data-keywords", "Keywords"),
    ]);
    ui::width(&meta, 420.0);
    let paint = paint(
        "export-pdf/fill", "export-pdf/fill-color", "export-pdf/stroke", "export-pdf/stroke-color", "export-pdf/stroke-width",
    );
    ui::column(&[&size, &notes, &paint, &meta])
}

/// The page that describes a way of printing.
pub fn print_page(name: &str) -> Retained<NSScrollView> {
    page_view(name, NSSize::new(420.0, 170.0))
}
