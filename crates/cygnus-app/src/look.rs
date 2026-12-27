//! The look of the program: one light and one dark design for the editor, the
//! panels and the view, chosen by the system.

use crate::theme::Theme;
use crate::ui;
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::NSArray;
use cygnus_render::scheme::{rgb, Scheme};
use std::ptr::NonNull;

/// The choice in the lists of colours that follows the system.
pub const AUTOMATIC: &str = "Automatic";

/// Corners of controls, and of what floats over the view.
pub const CONTROL_RADIUS: f64 = 6.0;
pub const FLOAT_RADIUS: f64 = 10.0;

/// Yellow is for the model and for the one main button. Text on it is always dark.
pub const ACCENT: u32 = 0xf5c518;
const INK: [u32; 2] = [0x1d1d1f, 0xececee];
const SOFT: [u32; 2] = [0x58595d, 0xabaeb6];
const PANEL: [u32; 2] = [0xfbfbfa, 0x1c1d20];

fn is_dark(a: &NSAppearance) -> bool {
    // SAFETY: the names are constants.
    let names = unsafe { [NSAppearanceNameAqua, NSAppearanceNameDarkAqua] };
    let best = a.bestMatchFromAppearancesWithNames(&NSArray::from_slice(&names));
    best.is_some_and(|b| *b == *names[1])
}

/// Whether the system is in dark mode.
pub fn dark() -> bool {
    is_dark(&NSApplication::sharedApplication(ui::mtm()).effectiveAppearance())
}

pub fn plain(color: u32) -> Retained<NSColor> {
    ui::of_color(rgb(color))
}

/// A colour that changes by itself together with the system.
fn both([light, night]: [u32; 2]) -> Retained<NSColor> {
    let provider = block2::RcBlock::new(move |a: NonNull<NSAppearance>| {
        // SAFETY: the appearance is valid during the call.
        let color = plain(if is_dark(unsafe { a.as_ref() }) { night } else { light });
        NonNull::new(Retained::autorelease_ptr(color)).expect("a colour is not null")
    });
    // SAFETY: the block returns a colour that stays valid for the caller.
    unsafe { NSColor::colorWithName_dynamicProvider(None, &provider) }
}

/// Behind the editor, the panels and the tools.
pub fn panel() -> Retained<NSColor> {
    both(PANEL)
}

/// How much of a panel hides what is behind it. Text stays easy to read whatever that is.
const COVER: f64 = 0.84;

/// The ground of a panel in front of the design, which shines through a little. Not so for those
/// who want less transparency or more contrast.
pub fn glass() -> Retained<NSBox> {
    let view = NSBox::new(ui::mtm());
    view.setBoxType(NSBoxType::Custom);
    view.setTitlePosition(NSTitlePosition::NoTitle);
    view.setBorderWidth(0.0);
    cover(&view);
    // SAFETY: the name is a constant.
    let changed = unsafe { NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification };
    let weak = objc2::rc::Weak::new(&*view);
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    ui::observe_in(&center, &view, changed, move || weak.load().iter().for_each(|v| cover(v)));
    view
}

fn cover(view: &NSBox) {
    let system = NSWorkspace::sharedWorkspace();
    let solid = system.accessibilityDisplayShouldReduceTransparency() || system.accessibilityDisplayShouldIncreaseContrast();
    let color = if solid { panel() } else { glazed() };
    view.setFillColor(&color);
}

fn glazed() -> Retained<NSColor> {
    let provider = block2::RcBlock::new(move |a: NonNull<NSAppearance>| {
        // SAFETY: the appearance is valid during the call.
        let color = plain(PANEL[is_dark(unsafe { a.as_ref() }) as usize]).colorWithAlphaComponent(COVER);
        NonNull::new(Retained::autorelease_ptr(color)).expect("a colour is not null")
    });
    // SAFETY: the block returns a colour that stays valid for the caller.
    unsafe { NSColor::colorWithName_dynamicProvider(None, &provider) }
}

pub fn ink() -> Retained<NSColor> {
    both(INK)
}

/// Text that matters less. Not so for those who want more contrast.
pub fn soft() -> Retained<NSColor> {
    let strong = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldIncreaseContrast();
    both(if strong { INK } else { SOFT })
}

/// For the name of a panel or a file, which may be the one in front.
pub fn name(front: bool) -> Retained<NSColor> {
    if front { ink() } else { soft() }
}

/// A side of the view cube, with light on it from 0 to 1.
pub fn cube(light: f64, marked: bool) -> Retained<NSColor> {
    let grey = |dark: f64, bright: f64| {
        let v = ((dark + (bright - dark) * light) * 255.0) as u32;
        v << 16 | v << 8 | v
    };
    // The names on it have to be readable on each.
    both(if marked { [grey(0.66, 0.80), grey(0.36, 0.42)] } else { [grey(0.80, 0.99), grey(0.20, 0.34)] })
}

/// Shows whether a button is switched on.
pub fn mark(b: &NSButton, on: bool) {
    b.setContentTintColor(Some(&name(on)));
    b.setWantsLayer(true);
    if let Some(l) = b.layer() {
        // Seen on light and on dark panels.
        let back = on.then(|| NSColor::colorWithWhite_alpha(0.5, 0.22).CGColor());
        l.setCornerRadius(CONTROL_RADIUS);
        l.setBackgroundColor(back.as_deref());
    }
}

/// The colours of the view.
pub fn scheme(dark: bool) -> Scheme {
    let pick = |[light, night]: [u32; 2]| rgb(if dark { night } else { light });
    Scheme {
        name: AUTOMATIC.into(),
        index: 0,
        listed: true,
        background: pick([0xf4f4f2, 0x34363b]),
        background_stop: pick([0xdcdddc, 0x1f2023]),
        axes: pick(SOFT),
        face: rgb(0xf7cb2d),
        cutout: rgb(0xb98a1c),
        face_2d: rgb(0xf7cb2d),
        edge_2d: pick([0x7a5e06, 0xfff0b8]),
        crosshair: pick([0xa34e00, 0xff9f43]),
        studio: true,
    }
}

/// The colours of the editor.
pub fn theme(dark: bool) -> Theme {
    Theme::parse(if dark { NIGHT } else { DAY }).expect("the colours are complete")
}

const DAY: &str = r##"{
    "name": "Automatic", "index": 0, "paper": "#fbfbfa", "text": "#1d1d1f",
    "caret": { "foreground": "#1d1d1f", "line-background": "#f1f1f0" },
    "colors": {
        "keywords": "#7a3ea8", "transformations": "#7a3ea8", "models": "#1a559f", "functions": "#1a559f",
        "booleans": "#7a3ea8", "number": "#a3350f", "string": "#25602c", "operator": "#1d1d1f",
        "variables": "#1d1d1f", "special-variables": "#8a4300", "comment": "#58595d",
        "selection-background": "#cfe0f7", "selection-foreground": "#1d1d1f",
        "margin-background": "#fbfbfa", "margin-foreground": "#58595d",
        "matched-brace-background": "#dcdde0", "unmatched-brace-background": "#ffc9bd",
        "error-marker": "#c92a1e", "error-indicator": "#fdf0ee"
    }
}"##;

const NIGHT: &str = r##"{
    "name": "Automatic", "index": 0, "paper": "#1c1d20", "text": "#ececee",
    "caret": { "foreground": "#ececee", "line-background": "#25262a" },
    "colors": {
        "keywords": "#c79bf0", "transformations": "#c79bf0", "models": "#86b9f5", "functions": "#86b9f5",
        "booleans": "#c79bf0", "number": "#f29e7a", "string": "#93cf95", "operator": "#ececee",
        "variables": "#ececee", "special-variables": "#ffb870", "comment": "#abaeb6",
        "selection-background": "#35507a", "selection-foreground": "#ffffff",
        "margin-background": "#1c1d20", "margin-foreground": "#abaeb6",
        "matched-brace-background": "#45474e", "unmatched-brace-background": "#7a3328",
        "error-marker": "#ff6a5c", "error-indicator": "#3a2220"
    }
}"##;

/// The symbols of the system in place of the original's pictures.
const SYMBOLS: &[(&str, &str)] = &[
    ("new", "doc.badge.plus"),
    ("open", "folder"),
    ("save", "square.and.arrow.down"),
    ("undo", "arrow.uturn.backward"),
    ("redo", "arrow.uturn.forward"),
    ("indent", "increase.indent"),
    ("unindent", "decrease.indent"),
    ("zoom-text-in", "textformat.size.larger"),
    ("zoom-text-out", "textformat.size.smaller"),
    ("preview", "eye"),
    ("render", "cube.fill"),
    ("export-3d", "square.and.arrow.up"),
    ("export-2d", "arrow.up.doc"),
    ("export-png", "photo"),
    ("send", "printer"),
    ("measure-distance", "ruler"),
    ("measure-angle", "angle"),
    ("section", "square.split.diagonal"),
    ("flip", "arrow.left.arrow.right"),
    ("throwntogether", "square.on.square.dashed"),
    ("show-edges", "cube.transparent"),
    ("axes", "move.3d"),
    ("grid", "grid"),
    ("scalemarkers", "lines.measurement.horizontal"),
    ("crosshairs", "plus.viewfinder"),
    ("view-top", "square.tophalf.filled"),
    ("view-bottom", "square.bottomhalf.filled"),
    ("view-left", "square.lefthalf.filled"),
    ("view-right", "square.righthalf.filled"),
    ("view-front", "square.inset.filled"),
    ("view-back", "square.dashed"),
    ("zoom-all", "arrow.up.left.and.arrow.down.right"),
    ("reset-view", "arrow.counterclockwise"),
    ("zoom-in", "plus.magnifyingglass"),
    ("zoom-out", "minus.magnifyingglass"),
    ("perspective", "perspective"),
    ("orthogonal", "cube"),
    ("animate-disabled", "play"),
    ("animate-play", "play.fill"),
    ("animate-pause", "pause.fill"),
    ("vcr-control-start", "backward.end.fill"),
    ("vcr-control-step-back", "backward.frame.fill"),
    ("vcr-control-step-forward", "forward.frame.fill"),
    ("vcr-control-end", "forward.end.fill"),
    ("close", "xmark"),
    ("more", "ellipsis.circle"),
    ("search", "magnifyingglass"),
    ("connected", "dot.radiowaves.left.and.right"),
    ("panel-left", "sidebar.left"),
    ("panel-right", "sidebar.right"),
    ("log", "text.alignleft"),
    ("appearance", "circle.lefthalf.filled"),
    ("prefsGeneral", "gearshape"),
    ("prefsControllers", "gamecontroller"),
    ("prefs3DView", "cube"),
    ("prefsEditor", "curlybraces"),
    ("prefsFeatures", "flask"),
    ("prefs3DPrint", "printer"),
    ("prefsAdvanced", "gearshape.2"),
    ("prefsInputAxis", "move.3d"),
    ("prefsInputButtons", "gamecontroller"),
    ("prefsInput", "computermouse"),
    ("prefsDialogs", "macwindow"),
    ("prefsUpdate", "arrow.down.circle"),
    ("prefsNetwork", "network"),
    ("prefsAi", "sparkles"),
];

/// The symbol for one of the names above, `size` points high as text would be.
pub fn symbol(name: &str, size: f64) -> Option<Retained<NSImage>> {
    let name = match name {
        "export-dxf" | "export-svg" | "export-pdf" => "export-2d",
        n if n.starts_with("export-") && n != "export-png" => "export-3d",
        n => n,
    };
    let name = SYMBOLS.iter().find(|s| s.0 == name)?.1;
    let image = NSImage::imageWithSystemSymbolName_accessibilityDescription(&ui::ns(name), None)?;
    // SAFETY: the weight is a constant.
    let weight = unsafe { NSFontWeightRegular };
    image.imageWithSymbolConfiguration(&NSImageSymbolConfiguration::configurationWithPointSize_weight(size, weight))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cygnus_core::json::{self, Json};

    /// How well text can be read, from 1 to 21.
    fn contrast(a: [f32; 4], b: [f32; 4]) -> f32 {
        let light = |c: [f32; 4]| {
            let part = |v: f32| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
            0.2126 * part(c[0]) + 0.7152 * part(c[1]) + 0.0722 * part(c[2])
        };
        let (a, b) = (light(a) + 0.05, light(b) + 0.05);
        a.max(b) / a.min(b)
    }

    /// A panel in front of black, of white and of nothing else.
    fn behind(panel: [f32; 4]) -> [[f32; 4]; 3] {
        let cover = COVER as f32;
        [0.0, 1.0].map(|b| panel.map(|c| c * cover + b * (1.0 - cover))).into_iter().chain([panel]).collect::<Vec<_>>().try_into().unwrap()
    }

    #[test]
    fn text_can_be_read() {
        for file in [DAY, NIGHT] {
            let j = json::parse(file.as_bytes()).unwrap();
            let color = |path: &[&str]| {
                let found = path.iter().try_fold(&j, |j, k| j.get(k)).unwrap();
                let Json::String(s) = found else { panic!() };
                cygnus_core::color::parse(s).unwrap()
            };
            let papers = [&["paper"][..], &["caret", "line-background"], &["colors", "error-indicator"]].map(color);
            // The ground is that of the panels, with anything behind it.
            let papers = behind(papers[0]).into_iter().chain(papers[1..].iter().copied());
            for name in [
                "keywords", "transformations", "models", "functions", "booleans", "number", "string", "operator",
                "variables", "special-variables", "comment",
            ] {
                for paper in papers.clone() {
                    let c = contrast(color(&["colors", name]), paper);
                    assert!(c >= 4.5, "{name}: {c}");
                }
            }
            for paper in papers {
                assert!(contrast(color(&["colors", "margin-foreground"]), paper) >= 4.5);
            }
            let selected = ["selection-foreground", "selection-background"].map(|n| color(&["colors", n]));
            assert!(contrast(selected[0], selected[1]) >= 4.5);
        }
        for i in 0..2 {
            for paper in behind(rgb(PANEL[i])) {
                assert!(contrast(rgb(INK[i]), paper) >= 4.5);
                assert!(contrast(rgb(SOFT[i]), paper) >= 4.5);
            }
        }
        assert!(contrast(rgb(INK[0]), rgb(ACCENT)) >= 4.5);
        // The darkest and the brightest side of the view cube.
        assert!(contrast(rgb(INK[0]), rgb(0xa8a8a8)) >= 4.5);
        assert!(contrast(rgb(INK[1]), rgb(0x6b6b6b)) >= 4.5);
    }

    #[test]
    fn symbols_exist() {
        for (name, symbol) in SYMBOLS {
            let found = NSImage::imageWithSystemSymbolName_accessibilityDescription(&ui::ns(symbol), None);
            assert!(found.is_some(), "{name}: {symbol}");
        }
    }
}
