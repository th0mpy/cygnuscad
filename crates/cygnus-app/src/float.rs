//! What floats over the 3D view: its surface, its buttons and the four tools.

use crate::i18n::tr;
use crate::{look, menus, ui};
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::*;

/// The distance to the edges of the view.
pub const MARGIN: f64 = 12.0;

/// A piece of glass with round corners.
pub fn surface() -> Retained<NSVisualEffectView> {
    let view = NSVisualEffectView::new(ui::mtm());
    view.setMaterial(NSVisualEffectMaterial::WindowBackground);
    view.setBlendingMode(NSVisualEffectBlendingMode::WithinWindow);
    view.setState(NSVisualEffectState::Active);
    view.setWantsLayer(true);
    if let Some(l) = view.layer() {
        l.setCornerRadius(look::FLOAT_RADIUS);
        l.setMasksToBounds(true);
        l.setBorderWidth(0.5);
        l.setBorderColor(Some(&NSColor::grayColor().CGColor()));
    }
    view.setTranslatesAutoresizingMaskIntoConstraints(false);
    view
}

/// The one main button, in yellow. Its words are always dark.
pub fn main_button(title: &str, high: f64, f: impl Fn() + 'static) -> Retained<NSButton> {
    let b = ui::button("", f);
    b.setBordered(false);
    b.setWantsLayer(true);
    if let Some(l) = b.layer() {
        l.setCornerRadius(look::CONTROL_RADIUS);
        l.setBackgroundColor(Some(&look::plain(look::ACCENT).CGColor()));
    }
    ui::height(&b, high);
    b.setAlignment(NSTextAlignment::Center);
    set_main_title(&b, title);
    b
}

/// A plain title would turn grey when the window is behind others.
pub fn set_main_title(b: &NSButton, title: &str) {
    let text = ui::styled(&tr(title), &ui::interface_font(0.0, true), Some(&NSColor::blackColor()), None);
    if *b.attributedTitle() == **text {
        return;
    }
    // Room on both sides of the words, which a button without a border lacks.
    let wide = text.size().width.ceil() + 24.0;
    match b.constraints().iter().find(|c| c.firstAttribute() == NSLayoutAttribute::Width) {
        Some(c) => c.setConstant(wide),
        None => ui::width(b, wide),
    }
    b.setAttributedTitle(&text);
    b.setAccessibilityLabel(Some(&ui::ns(&tr(title))));
}

/// Opens a menu above or below a view.
pub fn open_menu(menu: &NSMenu, at: &NSView, above: bool) {
    let high = at.bounds().size.height;
    let y = if above { -menu.size().height - 8.0 } else { high + 6.0 };
    // Buttons count from the top, other views from the bottom.
    let y = if at.isFlipped() { y } else { high - y };
    menu.popUpMenuPositioningItem_atLocation_inView(None, NSPoint::new(0.0, y), Some(at));
}

/// Tools for the view, in the middle of its lower edge.
pub struct Tools {
    pub view: Retained<NSVisualEffectView>,
    fit: Retained<NSButton>,
    pub measure: Retained<NSButton>,
    section: Retained<NSButton>,
    pub looks: Retained<NSButton>,
}

impl Tools {
    pub fn new(fit: impl Fn() + 'static, measure: impl Fn() + 'static, section: impl Fn() + 'static, looks: impl Fn() + 'static) -> Tools {
        let fit = menus::icon_button("zoom-all", "Fit the design into the view", fit);
        let measure = menus::icon_button("measure-distance", "Measure", measure);
        let section = menus::icon_button("section", "Section view: look inside", section);
        let looks = menus::icon_button("appearance", "Appearance: stage, axes, edges, perspective, colors", looks);
        let row = ui::row(&[&fit, &measure, &section, &looks]);
        row.setSpacing(4.0);
        ui::inset(&row, 4.0);
        let view = surface();
        ui::fill(&view, &row);
        let tools = Tools { view, fit, measure, section, looks };
        tools.show(false, false, None);
        tools
    }

    /// Whether there is something to look at, and whether it is being measured
    /// or cut open. Nothing if it cannot be cut.
    pub fn show(&self, something: bool, measuring: bool, cut: Option<bool>) {
        self.section.setEnabled(cut.is_some());
        self.fit.setEnabled(something);
        self.measure.setEnabled(something);
        for (b, on) in [(&self.fit, false), (&self.measure, measuring), (&self.section, cut == Some(true)), (&self.looks, false)] {
            look::mark(b, on);
            b.setContentTintColor(Some(&look::ink()));
        }
    }
}
