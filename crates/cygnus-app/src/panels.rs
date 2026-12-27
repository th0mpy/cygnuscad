//! The panels for animation, the viewport, fonts and colours.

use crate::i18n::tr;
use crate::swatch::{Named, Swatches};
use crate::table::{Look, Table};
use crate::{menus, settings, ui};
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::*;
use cygnus_core::camera::Camera;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// What a button of an input device can do with the animation.
pub const STEPS: [(&str, &str); 6] = [
    ("start", "Move to beginning (first frame)"),
    ("back", "Step one frame back"),
    ("toggle", "Toggle pause/unpause"),
    ("pause", "Pause animation"),
    ("forward", "Step one frame forward"),
    ("end", "Move to end (last frame)"),
];

/// Runs through the values of `$t`.
pub struct Animate {
    me: Weak<Animate>,
    pub view: Retained<NSScrollView>,
    time_field: Retained<NSTextField>,
    fps: Retained<NSTextField>,
    steps: Retained<NSTextField>,
    dump: Retained<NSButton>,
    play: RefCell<Option<Retained<NSButton>>>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    time: Cell<f64>,
    step: Cell<i64>,
    /// Where writing pictures began.
    first: Cell<Option<i64>>,
    /// Shows the design at the new time. False if it is still busy.
    changed: Box<dyn Fn() -> bool>,
}

impl Animate {
    pub fn new(changed: impl Fn() -> bool + 'static) -> Rc<Animate> {
        Rc::new_cyclic(|me: &Weak<Animate>| {
            let call = |f: fn(&Animate)| {
                let me = me.clone();
                move || {
                    if let Some(a) = me.upgrade() {
                        f(&a);
                    }
                }
            };
            let text = |f: fn(&Animate)| {
                let run = call(f);
                let t = ui::field("", move |_| run());
                ui::width(&t, 70.0);
                t
            };
            let time_field = text(|a| {
                a.time.set(a.time_field.stringValue().to_string().trim().parse().unwrap_or(0.0f64).clamp(0.0, 1.0));
                (a.changed)();
            });
            time_field.setStringValue(&ui::ns("0"));
            let (fps, steps) = (text(Self::start), text(Self::start));
            let dump = ui::check("Dump Pictures", false, |_| {});
            let icon = |name, tip, f| menus::icon_button(name, tip, call(f));
            let play = icon("animate-disabled", "press to start animation", |a: &Animate| a.perform("toggle"));
            let buttons = ui::row(&[
                &icon("vcr-control-start", "Move to beginning (first frame)", |a: &Animate| a.perform("start")),
                &icon("vcr-control-step-back", "Step one frame back", |a: &Animate| a.perform("back")),
                &play,
                &icon("vcr-control-step-forward", "Step one frame forward", |a: &Animate| a.perform("forward")),
                &icon("vcr-control-end", "Move to end (last frame)", |a: &Animate| a.perform("end")),
            ]);
            let form = ui::form(&[("Time:", &time_field), ("FPS:", &fps), ("Steps:", &steps)]);
            let all = ui::column(&[&buttons, &form, &dump]);
            ui::inset(&all, 12.0);
            Animate {
                me: me.clone(),
                view: ui::scrolling(&all),
                time_field,
                fps,
                steps,
                dump,
                play: RefCell::new(Some(play)),
                timer: RefCell::default(),
                time: Cell::new(0.0),
                step: Cell::new(0),
                first: Cell::new(None),
                changed: Box::new(changed),
            }
        })
    }

    pub fn time(&self) -> f64 {
        self.time.get()
    }

    /// Does one of `STEPS`.
    pub fn perform(&self, step: &str) {
        match step {
            "start" => self.go(|_, _| 0),
            "back" => self.go(|s, _| s - 1),
            "forward" => self.go(|s, _| s + 1),
            "end" => self.go(|_, n| n - 1),
            "toggle" if !self.is_running() => self.start(),
            _ => self.pause(),
        }
    }

    fn count(&self) -> i64 {
        self.steps.stringValue().to_string().trim().parse().unwrap_or(0).max(0)
    }

    pub fn is_running(&self) -> bool {
        self.timer.borrow().is_some()
    }

    fn start(&self) {
        self.pause();
        self.first.set(None);
        let fps: f64 = self.fps.stringValue().to_string().trim().parse().unwrap_or(0.0);
        let steps = self.count();
        if fps > 0.0 && steps > 0 {
            self.step.set((self.time.get() * steps as f64) as i64 % steps);
            let me = self.me.clone();
            let tick = move || {
                if let Some(a) = me.upgrade() {
                    a.tick();
                }
            };
            *self.timer.borrow_mut() = Some(ui::timer((1.0 / fps).max(0.001), true, tick));
        }
        self.show_state();
    }

    pub fn pause(&self) {
        if let Some(t) = self.timer.take() {
            t.invalidate();
        }
        self.show_state();
    }

    fn show_state(&self) {
        if let Some(b) = &*self.play.borrow() {
            let name = if self.is_running() { "animate-pause" } else { "animate-play" };
            b.setImage(menus::icon(name).as_deref());
        }
    }

    fn tick(&self) {
        let steps = self.count();
        if steps == 0 {
            return;
        }
        let (step, time) = (self.step.get(), self.time.get());
        self.step.set((step + 1) % steps);
        self.time.set(self.step.get() as f64 / steps as f64);
        if (self.changed)() {
            self.time_field.setStringValue(&ui::ns(&format!("{:.5}", self.time.get())));
        } else {
            // The last frame is not finished, so this one has to wait.
            self.step.set(step);
            self.time.set(time);
        }
    }

    fn go(&self, to: fn(i64, i64) -> i64) {
        self.pause();
        let steps = self.count();
        if steps > 0 {
            self.step.set(to(self.step.get(), steps).rem_euclid(steps));
            self.time.set(self.step.get() as f64 / steps as f64);
            self.time_field.setStringValue(&ui::ns(&format!("{:.5}", self.time.get())));
            (self.changed)();
        }
    }

    /// The number of the picture to write for a finished frame, if any.
    pub fn frame_to_write(&self) -> Option<i64> {
        if !ui::checked(&self.dump) || !self.is_running() {
            return None;
        }
        match self.first.get() {
            Some(f) if f == self.step.get() => {
                self.first.set(None);
                ui::set_checked(&self.dump, false);
                return None;
            }
            Some(_) => {}
            None => self.first.set(Some(self.step.get())),
        }
        Some(self.step.get())
    }
}

/// The camera in numbers.
pub struct Viewport {
    pub view: Retained<NSScrollView>,
    /// Translation, rotation, distance and angle of view.
    spinners: Vec<ui::Spinner>,
    size: [ui::Spinner; 2],
    lock: Retained<NSButton>,
}

impl Viewport {
    /// `moved` gets a change of the camera, `resized` a new shape of the view.
    pub fn new(moved: impl Fn(usize, f64) + Clone + 'static, resized: impl Fn() + Clone + 'static) -> Viewport {
        let spinner = |i: usize, step: f64| {
            let moved = moved.clone();
            let limits = match i {
                6 => [0.001, 1e300, step],
                7 => [0.01, 180.0, step],
                _ => [-1e300, 1e300, step],
            };
            ui::Spinner::new(0.0, limits, move |v| moved(i, v))
        };
        let spinners: Vec<ui::Spinner> = (0..8).map(|i| spinner(i, 1.0)).collect();
        let r = resized.clone();
        let lock = ui::check("Lock", false, move |_| r());
        let side = |v: f64| {
            let resized = resized.clone();
            ui::Spinner::new(v, [1.0, 8192.0, 1.0], move |_| resized())
        };
        let size = [side(800.0), side(600.0)];
        let three = |i: usize| ui::row(&[&spinners[i].view, &spinners[i + 1].view, &spinners[i + 2].view]);
        let form = ui::form(&[
            ("Aspect ratio", &ui::row(&[&size[0].view, &ui::label(":"), &size[1].view, &lock])),
            ("Translation", &three(0)),
            ("Rotation", &three(3)),
            ("Distance", &spinners[6].view),
            ("FOV", &spinners[7].view),
        ]);
        let all = ui::column(&[&form]);
        ui::inset(&all, 8.0);
        Viewport { view: ui::scrolling(&all), spinners, size, lock }
    }

    pub fn show(&self, c: &Camera) {
        let values = [&c.translation()[..], &c.rotation(), &[c.distance, c.fov]].concat();
        for (s, v) in self.spinners.iter().zip(values) {
            s.set((v * 1e4).round() / 1e4);
        }
    }

    /// Width and height that the view has to keep in relation.
    pub fn ratio(&self) -> Option<[f64; 2]> {
        let value = |s: &ui::Spinner| s.field.stringValue().to_string().trim().parse().unwrap_or(1.0f64).max(1.0);
        ui::checked(&self.lock).then(|| [value(&self.size[0]), value(&self.size[1])])
    }

    pub fn show_size(&self, size: [f64; 2]) {
        if !ui::checked(&self.lock) {
            self.size.iter().zip(size).for_each(|(s, v)| s.set(v.round()));
        }
    }
}

const SAMPLE: &str = "The quick brown fox jumps over the lazy dog";

/// `*` and `?` stand for any characters.
fn wildcard(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let mut reach = vec![false; t.len() + 1];
    reach[0] = true;
    for c in p {
        let old = reach.clone();
        for i in 0..=t.len() {
            reach[i] = match c {
                '*' => old[..=i].iter().any(|r| *r),
                '?' => i > 0 && old[i - 1],
                c => i > 0 && old[i - 1] && t[i - 1] == c,
            };
        }
    }
    reach[t.len()]
}

/// A name against what was typed, as text, with wildcards, or as an expression.
fn matches(kind: usize, pattern: &str, text: &str) -> bool {
    if pattern.is_empty() {
        return true;
    }
    match kind {
        0 => text.to_lowercase().contains(&pattern.to_lowercase()),
        1 => wildcard(&format!("*{}*", pattern.to_lowercase()), &text.to_lowercase()),
        _ => {
            let options = NSStringCompareOptions::RegularExpressionSearch | NSStringCompareOptions::CaseInsensitiveSearch;
            ui::ns(text).rangeOfString_options(&ui::ns(pattern), options).length > 0
        }
    }
}

const KINDS: [&str; 3] = ["Fixed", "Wildcard", "RegExp"];

fn kind_choice(key: &'static str, changed: impl Fn() + 'static) -> Retained<NSPopUpButton> {
    let kind = settings::text(key);
    let at = KINDS.iter().position(|k| k.to_lowercase() == kind).unwrap_or(0);
    ui::choice(&KINDS.map(tr), at, move |i| {
        settings::set(key, &KINDS[i].to_lowercase());
        changed();
    })
}

/// All fonts that designs can use.
pub struct FontList {
    pub view: Retained<NSStackView>,
    table: Table,
    all: RefCell<Option<Vec<cygnus_fonts::Entry>>>,
    /// All styles of each family.
    shown: RefCell<Vec<Vec<cygnus_fonts::Entry>>>,
    count: Retained<NSTextField>,
    name: Retained<NSTextField>,
    kind: Retained<NSPopUpButton>,
    characters: Retained<NSTextField>,
    any: Retained<NSPopUpButton>,
    sample: Retained<NSTextField>,
    size: ui::Spinner,
    chosen: [Retained<NSTextField>; 2],
    /// The styles of the chosen family.
    style: Retained<NSPopUpButton>,
    family: Cell<Option<usize>>,
}

/// Which of the styles of a family to start with.
fn usual(all: &[cygnus_fonts::Entry]) -> usize {
    let at = |name: &str| all.iter().position(|e| e.style == name);
    at("Regular").or(at("Book")).or(at("Roman")).unwrap_or(0)
}

/// The names of the families, or nothing while they are being read. Then `ready` is told.
pub fn families(ready: impl FnOnce() + 'static) -> Option<Rc<Vec<String>>> {
    thread_local!(static ALL: RefCell<Option<Rc<Vec<String>>>> = const { RefCell::new(None) });
    let known = ALL.with(|a| a.borrow().clone());
    if known.is_none() {
        let folder = crate::resources::folder();
        ui::background(
            move || {
                if let Some(f) = folder {
                    cygnus_fonts::set_bundled(&std::path::Path::new(&f).join("fonts"));
                }
                let mut all: Vec<String> = cygnus_fonts::list("").into_iter().map(|e| e.family).collect();
                all.sort();
                all.dedup();
                all
            },
            move |all| {
                ALL.set(Some(Rc::new(all)));
                ready();
            },
        );
    }
    known
}

fn read_only() -> Retained<NSTextField> {
    let t = NSTextField::textFieldWithString(&ui::ns(""), ui::mtm());
    t.setEditable(false);
    // A long name must not make the panel wider.
    t.setContentCompressionResistancePriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
    t.widthAnchor().constraintGreaterThanOrEqualToConstant(48.0).setActive(true);
    t
}

impl FontList {
    /// `insert` gets the name of a font that was chosen with a double click.
    pub fn new(insert: impl Fn(&str) + 'static) -> Rc<FontList> {
        Rc::new_cyclic(|me: &Weak<FontList>| {
            let call = |f: fn(&FontList)| {
                let me = me.clone();
                move || {
                    if let Some(l) = me.upgrade() {
                        f(&l);
                    }
                }
            };
            let edited = || {
                let f = call(Self::fill);
                move |_: String| f()
            };
            let table = Table::new(&[("Font name", 160.0), ("Sample", 320.0)]);
            table.view.setAccessibilityLabel(Some(&ui::ns(&tr("Fonts"))));
            let (name, characters, sample) = (ui::field("", edited()), ui::field("", edited()), ui::field(SAMPLE, edited()));
            let kind = kind_choice("fontList/filter-type", call(Self::fill));
            let refresh = call(Self::fill);
            let any = ui::choice(&[tr("All"), tr("Any")], 0, move |_| refresh());
            let refresh = call(Self::fill);
            let size = ui::Spinner::new(13.0, [4.0, 100.0, 1.0], move |_| refresh());
            let count = ui::label("");
            // Typed text must not make the panel wider either.
            for t in [&name, &characters, &sample] {
                t.setContentCompressionResistancePriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
            }
            let chosen = [read_only(), read_only()];
            let weak = me.clone();
            let style = ui::choice(&[], 0, move |i| {
                if let Some(l) = weak.upgrade() {
                    l.show_file(i);
                }
            });
            style.setContentCompressionResistancePriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
            style.widthAnchor().constraintGreaterThanOrEqualToConstant(90.0).setActive(true);
            let copy = |i: usize| {
                let me = me.clone();
                ui::button("Copy", move || {
                    if let Some(l) = me.upgrade() {
                        ui::copy(&l.chosen[i].stringValue().to_string());
                    }
                })
            };
            let folder = call(|l| {
                let path = l.chosen[1].stringValue().to_string();
                if !path.is_empty() {
                    let urls = NSArray::from_retained_slice(&[ui::to_url(&path)]);
                    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
                }
            });
            let rows = [
                ui::row(&[&chosen[0], &copy(0)]),
                ui::row(&[&style, &ui::button("Copy", call(|l| ui::copy(&l.style.titleOfSelectedItem().map_or(String::new(), |t| t.to_string()))))]),
                ui::row(&[&chosen[1], &copy(1), &ui::button("Open Folder", folder)]),
            ];
            let filter = ui::form(&[
                ("Filter", &count),
                ("Font name", &ui::row(&[&name, &kind])),
                ("Characters", &ui::row(&[&characters, &any])),
                ("Sample text", &ui::row(&[&sample, &size.view])),
            ]);
            let selection = ui::form(&[("Font name", &rows[0]), ("Style", &rows[1]), ("File", &rows[2])]);
            for t in [&name, &characters, &sample, &chosen[0], &chosen[1]] {
                t.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
            }
            let view = ui::column(&[&filter, &table.scroll, &selection]);
            ui::inset(&view, 6.0);
            ui::stretch(&view, &[&filter, &table.scroll, &selection]);
            let weak = me.clone();
            table.on_select(move |i| {
                if let Some(l) = weak.upgrade() {
                    l.choose(i);
                }
            });
            let weak = me.clone();
            table.on_open(move |i| {
                let Some(l) = weak.upgrade() else { return };
                l.choose(i);
                let at = l.style.indexOfSelectedItem().max(0) as usize;
                let entry = l.shown.borrow().get(i).and_then(|f| f.get(at)).cloned();
                if let Some(e) = entry {
                    insert(&format!("\"{}:style={}\"", e.family, e.style));
                }
            });
            FontList {
                view, table, all: RefCell::default(), shown: RefCell::default(), count, name, kind, characters, any, sample, size, chosen, style, family: Cell::new(None),
            }
        })
    }

    /// Reads the fonts when they are needed for the first time.
    pub fn open(&self) {
        if self.all.borrow().is_none() {
            if let Some(f) = crate::resources::folder() {
                cygnus_fonts::set_bundled(&std::path::Path::new(&f).join("fonts"));
            }
            *self.all.borrow_mut() = Some(cygnus_fonts::list(""));
            self.fill();
        }
    }

    /// Shows the styles of a family, first the one that it is usually written in.
    fn choose(&self, i: usize) {
        let shown = self.shown.borrow();
        // The style that was chosen stays.
        if self.family.get() == Some(i) {
            return;
        }
        let Some(all) = shown.get(i) else { return };
        self.family.set(Some(i));
        self.chosen[0].setStringValue(&ui::ns(&all[0].family));
        let styles: Vec<String> = all.iter().map(|e| e.style.clone()).collect();
        let at = usual(all);
        ui::set_items(&self.style, &styles, at);
        drop(shown);
        self.show_file(at);
    }

    fn show_file(&self, style: usize) {
        let shown = self.shown.borrow();
        if let Some(e) = self.family.get().and_then(|i| shown.get(i)).and_then(|f| f.get(style)) {
            self.chosen[1].setStringValue(&ui::ns(&e.path.to_string_lossy()));
        }
    }

    fn fill(&self) {
        let characters = self.characters.stringValue().to_string();
        let found = if characters.is_empty() {
            self.all.borrow().clone().unwrap_or_default()
        } else if self.any.indexOfSelectedItem() == 0 {
            cygnus_fonts::list(&characters)
        } else {
            let mut all: Vec<_> = characters.chars().flat_map(|c| cygnus_fonts::list(&c.to_string())).collect();
            all.sort();
            all.dedup();
            all
        };
        let (pattern, kind) = (self.name.stringValue().to_string(), self.kind.indexOfSelectedItem() as usize);
        let mut shown: Vec<Vec<cygnus_fonts::Entry>> = Vec::new();
        for e in found.into_iter().filter(|e| matches(kind, &pattern, &e.family)) {
            match shown.iter_mut().find(|f| f[0].family == e.family) {
                Some(f) => f.push(e),
                None => shown.push(vec![e]),
            }
        }
        self.count.setStringValue(&ui::ns(&tr("%1 fonts found").replace("%1", &shown.iter().map(Vec::len).sum::<usize>().to_string())));
        let sample = self.sample.stringValue().to_string();
        let size = self.size.field.stringValue().to_string().trim().parse().unwrap_or(13.0f64).clamp(4.0, 100.0);
        let rows = shown.iter().map(|f| vec![f[0].family.clone(), sample.clone()]);
        let look = |f: &Vec<cygnus_fonts::Entry>| {
            let e = &f[usual(f)];
            // SAFETY: there are no attributes that could have a wrong type.
            let d = unsafe { NSFontDescriptor::fontDescriptorWithFontAttributes(None) }.fontDescriptorWithFamily(&ui::ns(&e.family));
            Look { font: NSFont::fontWithDescriptor_size(&d.fontDescriptorWithFace(&ui::ns(&e.style)), size), first: 1, ..Default::default() }
        };
        self.table.view.setRowHeight(size * 1.6);
        self.table.set(rows.collect(), shown.iter().map(look).collect());
        *self.shown.borrow_mut() = shown;
        self.family.set(None);
    }
}

/// Hue from 0 to 1, or -1 for greys, saturation and value.
fn hue([r, g, b]: [f32; 3]) -> f32 {
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let d = max - min;
    if d == 0.0 {
        return -1.0;
    }
    let h = if max == r { (g - b) / d } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
    (h / 6.0).rem_euclid(1.0)
}

const SORTS: [(&str, &str); 4] = [
    ("alphabetical", "Alphabetically"),
    ("by_color", "By color"),
    ("by_color_warmth", "By color warmth"),
    ("by_lightness", "By lightness"),
];

/// What colours are ordered by, as in the original.
fn sort_value(kind: usize, [r, g, b]: [f32; 3]) -> [f32; 2] {
    let h = hue([r, g, b]);
    let (max, min) = (r.max(g).max(b), r.min(g).min(b));
    let light = (max + min) / 2.0;
    match kind {
        1 => {
            let l = (0.299 * r * r + 0.587 * g * g + 0.114 * b * b).sqrt();
            // This one starts with the highest.
            [-(100.0 * (8.0 * h.abs()).floor() + 10.0 * l), 0.0]
        }
        2 => {
            let d = max - min;
            let s = if d == 0.0 { 0.0 } else { d / (1.0 - (2.0 * light - 1.0).abs()) };
            let grey = if s < 0.2 { 1.0 } else { 0.0 };
            let h = (8.0 * h).floor() * (1.0 - grey);
            let l = if h as i32 % 2 == 0 { light } else { 1.0 - light };
            [grey, 1000.0 * h + l]
        }
        _ => [light, h.max(0.0)],
    }
}

/// Web colours with a part of the name, in the order of the rainbow.
pub fn web_colors(part: &str) -> Vec<Named> {
    let mut all: Vec<Named> = cygnus_core::color::list(true).map(|c| (c.0.to_string(), c.1)).collect();
    all.retain(|c| c.1[3] == 255 && c.0.contains(&part.to_lowercase()));
    let value = |c: [u8; 4]| sort_value(2, [c[0], c[1], c[2]].map(|v| v as f32 / 255.0));
    all.sort_by(|a, b| value(a.1).partial_cmp(&value(b.1)).unwrap_or(std::cmp::Ordering::Equal));
    all
}

/// Named colours.
pub struct ColorList {
    pub view: Retained<NSStackView>,
    grid: Retained<Swatches>,
    shown: RefCell<Vec<Named>>,
    count: Retained<NSTextField>,
    name: Retained<NSTextField>,
    kind: Retained<NSPopUpButton>,
    chosen: [Retained<NSTextField>; 5],
    samples: [Retained<NSTextField>; 2],
}

impl ColorList {
    /// `insert` gets the name of a colour that was chosen with a double click.
    pub fn new(insert: impl Fn(&str) + 'static) -> Rc<ColorList> {
        Rc::new_cyclic(|me: &Weak<ColorList>| {
            let refresh = || {
                let me = me.clone();
                move || {
                    if let Some(l) = me.upgrade() {
                        l.fill();
                    }
                }
            };
            let flag = |title: &str, key: &'static str| {
                let f = refresh();
                ui::check(title, settings::flag(key), move |on| {
                    settings::set_flag(key, on);
                    f();
                })
            };
            let (web, xkcd) = (flag("Web Colors", "colorList/enable-web-colors"), flag("XKCD Colors", "colorList/enable-xkcd-colors"));
            let f = refresh();
            let name = ui::field("", move |_| f());
            let kind = kind_choice("colorList/filter-type", refresh());
            let f = refresh();
            let order = [tr("Ascending"), tr("Descending")];
            let direction = ui::choice(&order, !settings::flag("colorList/sort-ascending") as usize, move |i| {
                settings::set_flag("colorList/sort-ascending", i == 0);
                f();
            });
            let f = refresh();
            let stored = settings::text("colorList/sort-type");
            let at = SORTS.iter().position(|s| s.0 == stored).unwrap_or(0);
            let sort = ui::choice(&SORTS.map(|s| tr(s.1)), at, move |i| {
                settings::set("colorList/sort-type", SORTS[i].0);
                f();
            });
            let grid = Swatches::new(false);
            let scroll = NSScrollView::new(ui::mtm());
            scroll.setHasVerticalScroller(true);
            scroll.setAutohidesScrollers(true);
            scroll.setDrawsBackground(false);
            scroll.setDocumentView(Some(&grid));
            let chosen: [Retained<NSTextField>; 5] = std::array::from_fn(|_| read_only());
            let samples = [read_only(), read_only()];
            samples.iter().for_each(|s| s.setStringValue(&ui::ns(&tr("Sample Text"))));
            let copy = |i: usize| {
                let me = me.clone();
                ui::button("Copy", move || {
                    if let Some(l) = me.upgrade() {
                        ui::copy(&l.chosen[i].stringValue().to_string());
                    }
                })
            };
            let count = ui::label("");
            let filter = ui::form(&[
                ("Filter", &count),
                ("Color name", &ui::row(&[&name, &kind])),
                ("", &ui::row(&[&web, &xkcd])),
                ("Sort", &ui::row(&[&sort, &direction])),
            ]);
            let selection = ui::form(&[
                ("Color name", &ui::row(&[&chosen[0], &copy(0)])),
                ("RGB", &ui::row(&[&chosen[1], &copy(1)])),
                ("", &ui::row(&[&chosen[2], &chosen[3], &chosen[4]])),
                ("As foreground", &samples[0]),
                ("As background", &samples[1]),
            ]);
            for t in [&name, &chosen[0], &chosen[1]] {
                t.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
            }
            let view = ui::column(&[&filter, &scroll, &selection]);
            ui::inset(&view, 6.0);
            ui::stretch(&view, &[&filter, &scroll, &selection]);
            let weak = me.clone();
            grid.on_point(move |i| {
                if let Some(l) = weak.upgrade() {
                    l.choose(i);
                }
            });
            let weak = me.clone();
            grid.on_open(move |i| {
                if let Some(c) = weak.upgrade().and_then(|l| l.shown.borrow().get(i).cloned()) {
                    insert(&format!("\"{}\"", c.0));
                }
            });
            ColorList { view, grid, shown: RefCell::default(), count, name, kind, chosen, samples }
        })
    }

    pub fn open(&self) {
        if self.shown.borrow().is_empty() {
            self.fill();
        }
    }

    fn choose(&self, i: usize) {
        let Some((name, c)) = self.shown.borrow().get(i).cloned() else { return };
        let part = |i: usize| format!("{:.3}", c[i] as f32 / 255.0);
        let hex = format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2]);
        let values = [name, hex, part(0), part(1), part(2)];
        self.chosen.iter().zip(values).for_each(|(f, v)| f.setStringValue(&ui::ns(&v)));
        let color = ui::of_color(c.map(|v| v as f32 / 255.0));
        self.samples[0].setTextColor(Some(&color));
        self.samples[1].setBackgroundColor(Some(&color));
    }

    fn fill(&self) {
        let (pattern, kind) = (self.name.stringValue().to_string(), self.kind.indexOfSelectedItem() as usize);
        let mut all: Vec<(String, [u8; 4])> = Vec::new();
        if settings::flag("colorList/enable-web-colors") {
            all.extend(cygnus_core::color::list(true).map(|c| (c.0.to_string(), c.1)));
        }
        if settings::flag("colorList/enable-xkcd-colors") {
            all.extend(cygnus_core::color::list(false).map(|c| (format!("xkcd:{}", c.0), c.1)));
        }
        all.retain(|c| c.1[3] == 255 && matches(kind, &pattern, &c.0));
        let sort = SORTS.iter().position(|s| s.0 == settings::text("colorList/sort-type")).unwrap_or(0);
        all.sort_by(|a, b| a.0.cmp(&b.0));
        if sort > 0 {
            let value = |c: [u8; 4]| sort_value(sort, [c[0], c[1], c[2]].map(|v| v as f32 / 255.0));
            all.sort_by(|a, b| value(a.1).partial_cmp(&value(b.1)).unwrap_or(std::cmp::Ordering::Equal));
        }
        if !settings::flag("colorList/sort-ascending") {
            all.reverse();
        }
        self.count.setStringValue(&ui::ns(&tr("%1 colors found").replace("%1", &all.len().to_string())));
        self.grid.set(all.clone());
        *self.shown.borrow_mut() = all;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters() {
        assert!(matches(0, "BLUE", "cornflowerblue"));
        assert!(matches(1, "c*b?ue", "cornflowerblue"));
        assert!(!matches(1, "c?b", "cornflowerblue"));
        assert!(matches(2, "^corn.*e$", "cornflowerblue"));
        assert!(matches(2, "", "x"));
    }

    #[test]
    fn hues() {
        assert_eq!(hue([1.0, 0.0, 0.0]), 0.0);
        assert!((hue([0.0, 0.0, 1.0]) - 2.0 / 3.0).abs() < 1e-6);
        assert_eq!(hue([0.5; 3]), -1.0);
        // Greys come last by warmth.
        assert!(sort_value(2, [0.5; 3]) > sort_value(2, [0.0, 0.0, 1.0]));
    }
}
