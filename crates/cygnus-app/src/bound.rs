//! Controls that show a setting and change it.

use crate::{settings, ui, window};
use objc2::rc::Retained;
use objc2_app_kit::*;
use cygnus_core::color;

/// The names of what can be chosen, as stored and as shown.
pub type Names<'a> = &'a [(&'a str, &'a str)];

/// Tells the windows, but not for each key that is pressed.
pub fn changed() {
    thread_local!(static LAST: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });
    let now = LAST.with(|l| {
        l.set(l.get() + 1);
        l.get()
    });
    ui::after(0.2, move || {
        if LAST.with(|l| l.get()) == now {
            window::settings_changed();
        }
    });
}

pub fn flag(key: &'static str, title: &str) -> Retained<NSButton> {
    ui::check(title, settings::flag(key), move |on| {
        settings::set_flag(key, on);
        changed();
    })
}

pub fn text(key: &'static str, hint: &str) -> Retained<NSTextField> {
    let f = ui::field(&settings::text(key), move |t| {
        settings::set(key, &t);
        changed();
    });
    f.setPlaceholderString(Some(&ui::ns(&crate::i18n::tr(hint))));
    f.widthAnchor().constraintGreaterThanOrEqualToConstant(260.0).setActive(true);
    f
}

pub fn number(key: &'static str, limits: [f64; 3]) -> Retained<NSStackView> {
    let s = ui::Spinner::new(settings::number(key), limits, move |v| {
        settings::set(key, &ui::shown(v));
        changed();
    });
    ui::width(&s.field, 70.0);
    s.view
}

/// What is stored is among `values`, and the user sees `names`.
pub fn choice_of(key: &'static str, values: Vec<String>, names: &[String]) -> Retained<NSPopUpButton> {
    let now = settings::text(key);
    let at = values.iter().position(|v| *v == now).unwrap_or(0);
    ui::choice(names, at, move |i| {
        settings::set(key, &values[i]);
        changed();
    })
}

pub fn choice(key: &'static str, names: Names) -> Retained<NSPopUpButton> {
    let shown: Vec<String> = names.iter().map(|n| crate::i18n::tr(n.1)).collect();
    choice_of(key, names.iter().map(|n| n.0.into()).collect(), &shown)
}

pub fn color(key: &'static str) -> Retained<NSStackView> {
    let show = move || {
        let c = color::parse(settings::text(key).as_bytes()).unwrap_or([0.0, 0.0, 0.0, 1.0]);
        ui::of_color(c)
    };
    let well = NSColorWell::new(ui::mtm());
    well.setColor(&show());
    ui::width(&well, 44.0);
    ui::height(&well, 22.0);
    let weak = objc2::rc::Weak::new(&*well);
    ui::on(&well, move || {
        let Some(c) = weak.load().and_then(|w| w.color().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())) else {
            return;
        };
        let [r, g, b] = [c.redComponent(), c.greenComponent(), c.blueComponent()].map(|v| (v * 255.0).round() as u8);
        settings::set(key, &format!("#{r:02x}{g:02x}{b:02x}"));
    });
    let weak = objc2::rc::Weak::new(&*well);
    let reset = ui::button("Reset", move || {
        settings::set(key, settings::default(key));
        if let Some(w) = weak.load() {
            w.setColor(&show());
        }
    });
    ui::row(&[&well, &reset])
}

/// The family and the size of a font.
pub fn font(family: &'static str, size: &'static str) -> Retained<NSStackView> {
    let families = NSFontManager::sharedFontManager(ui::mtm()).availableFontFamilies();
    let mut names: Vec<String> = families.iter().map(|f| f.to_string()).collect();
    if !names.iter().any(|n| n == ui::MONO) {
        names.insert(0, ui::MONO.into());
    }
    let mut values = names.clone();
    let mut shown = names;
    if settings::default(family).is_empty() {
        values.insert(0, String::new());
        shown.insert(0, crate::i18n::tr("Default"));
    }
    ui::row(&[&choice_of(family, values, &shown), &number(size, [6.0, 72.0, 1.0])])
}

/// Controls with a title above them.
pub fn group(title: &str, views: &[&NSView]) -> Retained<NSStackView> {
    let c = ui::column(&[&ui::heading(title)]);
    c.setSpacing(6.0);
    views.iter().for_each(|v| c.addArrangedSubview(v));
    c
}
