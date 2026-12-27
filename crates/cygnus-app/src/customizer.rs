//! The customizer: controls for the parameters of a design, and their sets.

use crate::engine::{Control, Field};
use crate::i18n::tr;
use crate::{float, menus, settings, ui};
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::{NSEdgeInsets, NSObjectProtocol};
use cygnus_core::customizer::{read_sets, write_sets, ParameterSet};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::{Rc, Weak};

type Set = (String, Vec<(String, String)>);

/// The parameters of one document and the sets saved with it.
#[derive(Default)]
pub struct Parameters {
    pub fields: Vec<Field>,
    pub sets: Vec<Set>,
    /// The set in use, or that of the design itself.
    pub current: Option<usize>,
    /// Not saved yet.
    pub modified: bool,
    /// The file could not be read.
    unreadable: bool,
    /// The values in the design as it was saved.
    saved: HashMap<String, String>,
}

/// The file that belongs to a design.
pub fn sets_file(design: &str) -> String {
    format!("{}.json", design.strip_suffix(".scad").unwrap_or(design))
}

impl Parameters {
    pub fn load(&mut self, design: &str) {
        let path = sets_file(design);
        *self = Parameters::default();
        if !std::path::Path::new(&path).exists() {
            return;
        }
        let text = |b: &[u8]| String::from_utf8_lossy(b).into_owned();
        match read_sets(&path) {
            Some(sets) => {
                let set = |s: &ParameterSet| {
                    (text(&s.name), s.values.iter().map(|(n, v)| (n.to_string(), text(v))).collect())
                };
                self.sets = sets.iter().map(set).collect();
            }
            None => self.unreadable = true,
        }
    }

    /// Writes the sets next to the design. Without any there is no file.
    pub fn save(&mut self, design: &str, asks: bool) -> std::io::Result<()> {
        let path = sets_file(design);
        if self.unreadable && asks {
            let question = |t: &str| tr(t).replace("%1", &path);
            let answer = if self.sets.is_empty() {
                let q = "%1 was found, but was unreadable. Do you want to delete %1?";
                ui::ask("Deleting last preset", &question(q), &["No", "Yes"], true)
            } else {
                let q = "%1 was found, but was unreadable. Do you want to overwrite %1?";
                ui::ask("Saving presets", &question(q), &["Cancel", "Save"], true)
            };
            if answer != 1 {
                return Ok(());
            }
            self.unreadable = false;
        }
        if self.sets.is_empty() {
            self.modified = false;
            // Only what was a file of sets is removed.
            if read_sets_quietly(&path) {
                std::fs::remove_file(path)?;
            }
            return Ok(());
        }
        let known: HashSet<&str> = self.fields.iter().map(|f| f.name.as_str()).collect();
        let set = |(name, values): &Set| {
            // Values of parameters that are gone are left out.
            let kept = values.iter().filter(|v| known.is_empty() || known.contains(v.0.as_str()));
            ParameterSet {
                name: name.as_bytes().into(),
                values: kept.map(|(n, v)| (Rc::from(n.as_str()), v.as_bytes().into())).collect(),
            }
        };
        let sets: Vec<ParameterSet> = self.sets.iter().map(set).collect();
        std::fs::write(path, write_sets(&sets))?;
        self.modified = false;
        Ok(())
    }

    /// The values to use, unless the design's own ones count.
    pub fn values(&self) -> Option<Vec<(String, String)>> {
        self.sets.get(self.current?).map(|s| s.1.clone())
    }

    /// Notes the values of a design that is as it was saved, or else only those that are new.
    pub fn remember(&mut self, all: bool) {
        for f in &self.fields {
            if all || !self.saved.contains_key(&f.name) {
                self.saved.insert(f.name.clone(), f.default.clone());
            }
        }
    }

    /// The value before the user changed it: the design's own one for a set.
    fn original(&self, f: &Field) -> Option<String> {
        let old = if self.current.is_some() { &f.default } else { self.saved.get(&f.name)? };
        let (now, numbers) = (self.value(f), matches!(f.control, Control::Numbers { .. }));
        let same = now == *old || numbers && self::numbers(&now) == self::numbers(old);
        (!same).then(|| old.clone())
    }

    fn value(&self, f: &Field) -> String {
        let set = self.current.and_then(|c| self.sets.get(c));
        let found = set.and_then(|s| s.1.iter().rev().find(|v| v.0 == f.name));
        found.map_or_else(|| f.default.clone(), |v| v.1.clone())
    }

    fn create(&mut self, name: String) {
        let values = self.fields.iter().map(|f| (f.name.clone(), self.value(f))).collect();
        self.sets.push((name, values));
        self.current = Some(self.sets.len() - 1);
        self.modified = true;
    }

    /// True if a set was made, because the design's own values stay as they are.
    fn change(&mut self, name: &str, value: String) -> bool {
        let made = self.current.is_none();
        if made {
            let free = |n: &String| self.sets.iter().all(|s| s.0 != *n);
            let name = (1..).map(|i| format!("{} {i}", tr("New set ").trim_end())).find(free);
            self.create(name.unwrap_or_default());
        }
        if let Some(set) = self.current.and_then(|c| self.sets.get_mut(c)) {
            match set.1.iter_mut().find(|v| v.0 == name) {
                Some(v) => v.1 = value,
                None => set.1.push((name.into(), value)),
            }
        }
        self.modified = true;
        made
    }
}

fn read_sets_quietly(path: &str) -> bool {
    let text = std::fs::read(path).unwrap_or_default();
    cygnus_core::json::parse(&text).is_ok_and(|j| j.get("parameterSets").is_some())
}

/// The groups in order, each with the global parameters at its end.
fn groups(fields: &[Field]) -> Vec<(String, Vec<usize>)> {
    let mut out: Vec<(String, Vec<usize>)> = Vec::new();
    let mut global = Vec::new();
    for (i, f) in fields.iter().enumerate() {
        match f.group.as_str() {
            "Global" => global.push(i),
            "Hidden" => {}
            g => match out.iter_mut().find(|o| o.0 == g) {
                Some(o) => o.1.push(i),
                None => out.push((g.into(), vec![i])),
            },
        }
    }
    if out.is_empty() && !global.is_empty() {
        return vec![("Global".into(), global)];
    }
    out.iter_mut().for_each(|o| o.1.extend(&global));
    out
}

pub enum Event {
    /// Show the design with the new values, now or after a while.
    Preview(bool),
    /// There is something to save.
    Modified,
    /// Write the new value of a parameter into the design.
    Write(Field, String),
}

/// How often the values change while a control moves is not a new list of parameters.
fn same_controls(old: &[Field], new: &[Field]) -> bool {
    old.len() == new.len() && old.iter().zip(new).all(|(a, b)| {
        let numbers = |f: &Field| numbers(&f.default);
        // Without a step of its own the number of digits decides.
        let fits = match &b.control {
            Control::Numbers { step, .. } => {
                let (a, b) = (numbers(a), numbers(b));
                a.len() == b.len() && (step.is_some() || smallest(&a) <= smallest(&b))
            }
            _ => true,
        };
        fits && is_color(a) == is_color(b) && (&a.name, &a.description, &a.group, &a.control) == (&b.name, &b.description, &b.group, &b.control)
    })
}

/// Whether a parameter is a colour: three or four parts from 0 to 1, and a name that says so.
fn is_color(f: &Field) -> bool {
    let name = f.name.to_lowercase();
    let parts = numbers(&f.default);
    matches!(f.control, Control::Numbers { vector: true, .. })
        && (name.contains("color") || name.contains("colour"))
        && matches!(parts.len(), 3 | 4)
        && parts.iter().all(|p| (0.0..=1.0).contains(p))
}

/// The name of a parameter as words: `wall_height` and `wallHeight` are both "wall height".
fn words(name: &str) -> String {
    let all: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (i, c) in all.iter().enumerate() {
        let next_small = all.get(i + 1).is_some_and(|n| n.is_lowercase());
        let after_small = i > 0 && (all[i - 1].is_lowercase() || all[i - 1].is_ascii_digit());
        match c {
            '_' => out.push(' '),
            c if c.is_uppercase() && after_small => {
                out.push(' ');
                // Short forms such as ID stay as they are.
                if next_small { out.extend(c.to_lowercase()) } else { out.push(*c) }
            }
            c => out.push(*c),
        }
    }
    out
}

/// The room for a value beside its name: the same in all rows.
fn share(value: &NSView, row: &NSView) {
    let c = value.widthAnchor().constraintEqualToAnchor_multiplier(&row.widthAnchor(), 0.5);
    c.setPriority(700.0);
    c.setActive(true);
}

/// The numbers in a value.
fn numbers(v: &str) -> Vec<f64> {
    v.trim_matches(['[', ']', ' ']).split(',').filter_map(|n| n.trim().parse().ok()).collect()
}

type Setter = (usize, String, Box<dyn Fn(&str)>);

/// What is needed to show a parameter.
struct Parts {
    input: Retained<NSView>,
    /// Below the name and the number.
    slider: Option<Retained<NSView>>,
    /// Beside the name while the slider moves.
    range: Option<Retained<NSTextField>>,
    /// Takes as much room as there is for values.
    wide: bool,
    /// Stands below the name, as it needs all the room.
    long: bool,
    /// Whose arrows are seen only in the row being used.
    spinners: Rc<RefCell<Vec<ui::Spinner>>>,
    using: Rc<Using>,
}

/// Whether the pointer is in a row, and whether the keyboard is.
#[derive(Default)]
struct Using {
    pointer: Cell<bool>,
    keyboard: Cell<bool>,
}

pub struct Customizer {
    me: Weak<Customizer>,
    pub view: Retained<NSStackView>,
    list: Retained<NSStackView>,
    presets: Retained<NSPopUpButton>,
    /// The line with the set in use, if there are any.
    set: Retained<NSStackView>,
    /// The button for all that is rarely needed. It stands beside the name of the panel.
    pub menu: Retained<NSButton>,
    state: RefCell<Rc<RefCell<Parameters>>>,
    /// Show new values in the controls of a parameter. The number tells them apart.
    setters: RefCell<Vec<Setter>>,
    /// Dots beside the names of parameters.
    dots: RefCell<Vec<(String, Retained<NSButton>)>>,
    shown: RefCell<Vec<Field>>,
    closed: RefCell<HashSet<String>>,
    /// Answers whether it could be done.
    handler: Box<dyn Fn(Event) -> bool>,
    /// While values are shown that the user did not enter.
    quiet: Cell<bool>,
}

const DETAILS: [&str; 4] = ["Show Details", "Inline Details", "Hide Details", "Description Only"];

impl Customizer {
    pub fn new(handler: impl Fn(Event) -> bool + 'static) -> Rc<Customizer> {
        Rc::new_cyclic(|me: &Weak<Customizer>| {
            let weak = me.clone();
            let presets = ui::choice(&[tr("<design default>")], 0, move |i| {
                if let Some(c) = weak.upgrade() {
                    c.state().borrow_mut().current = i.checked_sub(1);
                    c.show_values();
                    c.preview(true);
                }
            });
            let anchor = Rc::new(RefCell::new(objc2::rc::Weak::<NSButton>::default()));
            let (weak, at) = (me.clone(), anchor.clone());
            let menu = menus::icon_button("more", "Sets of values and how parameters are shown", move || {
                if let (Some(c), Some(b)) = (weak.upgrade(), at.borrow().load()) {
                    float::open_menu(&c.options(), &b, false);
                }
            });
            *anchor.borrow_mut() = objc2::rc::Weak::new(&*menu);
            let label = ui::label("Set of values");
            let set = ui::row(&[&label, &ui::spacer(), &presets]);
            ui::name_controls(&presets, &tr("Set of values"));
            set.setEdgeInsets(NSEdgeInsets { top: 0.0, left: 20.0, bottom: 0.0, right: 6.0 });
            share(&presets, &set);
            set.setHidden(true);
            let list = ui::column(&[]);
            ui::inset(&list, 6.0);
            let content = ui::column(&[&set, &list]);
            ui::stretch(&content, &[&set, &list]);
            let scroll = ui::scrolling(&content);
            let view = ui::column(&[&scroll]);
            ui::inset(&view, 6.0);
            ui::stretch(&view, &[&scroll]);
            Customizer {
                me: me.clone(),
                view,
                list,
                presets,
                set,
                menu,
                state: RefCell::default(),
                setters: RefCell::default(),
                dots: RefCell::default(),
                shown: RefCell::default(),
                closed: RefCell::default(),
                handler: Box::new(handler),
                quiet: Cell::new(false),
            }
        })
    }

    fn state(&self) -> Rc<RefCell<Parameters>> {
        self.state.borrow().clone()
    }

    fn preview(&self, now: bool) {
        if settings::flag("customizer/autoPreview") {
            (self.handler)(Event::Preview(now));
        }
    }

    /// Shows the parameters of a document. Also when they may have changed.
    pub fn show(&self, state: Rc<RefCell<Parameters>>) {
        *self.state.borrow_mut() = state;
        self.show_sets();
        let same = same_controls(&self.shown.borrow(), &self.state().borrow().fields);
        if same {
            self.show_values();
        } else {
            self.rebuild();
        }
    }

    /// What the button beside the name of the panel offers.
    fn options(&self) -> Retained<NSMenu> {
        let call = |f: fn(&Customizer)| {
            let me = self.me.clone();
            move || {
                if let Some(c) = me.upgrade() {
                    f(&c);
                }
            }
        };
        let state = self.state();
        let (any, chosen) = (!state.borrow().fields.is_empty(), state.borrow().current.is_some());
        let line = || NSMenuItem::separatorItem(ui::mtm());
        let menu = ui::menu("");
        ui::add_item(&menu, &tr("Add new preset"), any, call(Self::add));
        ui::add_item(&menu, &tr("Rename..."), chosen, call(Self::rename));
        ui::add_item(&menu, &tr("Remove current preset"), chosen, call(Self::remove));
        menu.addItem(&line());
        ui::add_item(&menu, &tr("Collapse All"), any, call(|c| c.collapse(true)));
        ui::add_item(&menu, &tr("Expand All"), any, call(|c| c.collapse(false)));
        menu.addItem(&line());
        let now = (settings::number("customizer/details") as usize).min(3);
        for (i, name) in DETAILS.iter().enumerate() {
            let again = call(|c| c.rebuild());
            ui::add_item(&menu, &tr(name), true, move || {
                settings::set("customizer/details", &i.to_string());
                again();
            });
            if let Some(m) = menu.itemAtIndex(menu.numberOfItems() - 1).filter(|_| i == now) {
                m.setState(NSControlStateValueOn);
            }
        }
        menu.addItem(&line());
        let automatic = settings::flag("customizer/autoPreview");
        let refresh = call(|c| c.preview(true));
        ui::add_item(&menu, &tr("Automatic Preview"), true, move || {
            settings::set_flag("customizer/autoPreview", !automatic);
            refresh();
        });
        if let Some(m) = menu.itemAtIndex(menu.numberOfItems() - 1).filter(|_| automatic) {
            m.setState(NSControlStateValueOn);
        }
        menu
    }

    fn show_sets(&self) {
        let state = self.state();
        let s = state.borrow();
        let names: Vec<String> = [tr("<design default>")].into_iter().chain(s.sets.iter().map(|s| s.0.clone())).collect();
        ui::set_items(&self.presets, &names, s.current.map_or(0, |c| c + 1));
        self.set.setHidden(s.sets.is_empty());
    }

    fn show_values(&self) {
        self.quiet.set(true);
        let state = self.state();
        let s = state.borrow();
        for (_, name, set) in self.setters.borrow().iter() {
            if let Some(f) = s.fields.iter().find(|f| f.name == *name) {
                set(&s.value(f));
            }
        }
        self.quiet.set(false);
        self.show_dots(&s);
    }

    /// Marks what is not as it was.
    fn show_dots(&self, s: &Parameters) {
        for (name, dot) in self.dots.borrow().iter() {
            let old = s.fields.iter().find(|f| f.name == *name).and_then(|f| s.original(f));
            dot.setAlphaValue(if old.is_some() { 1.0 } else { 0.0 });
            dot.setEnabled(old.is_some());
            let tip = old.map(|o| tr("Changed. Click to go back to %1").replace("%1", &o));
            dot.setToolTip(tip.as_deref().map(ui::ns).as_deref());
            dot.setAccessibilityLabel(tip.as_deref().map(ui::ns).as_deref());
            dot.setAccessibilityElement(tip.is_some());
        }
    }

    /// Goes back to the value before the changes.
    fn restore(&self, name: &str) {
        let state = self.state();
        let field = state.borrow().fields.iter().find(|f| f.name == name).cloned();
        let old = field.and_then(|f| state.borrow().original(&f));
        if let Some(old) = old {
            self.entered(usize::MAX, name, old, true);
        }
    }

    fn add(&self) {
        let name = ui::ask_text("Create new set of parameter", "Enter name of the parameter set", "");
        if let Some(name) = name {
            self.state().borrow_mut().create(name.trim().into());
            self.show_sets();
            (self.handler)(Event::Modified);
        }
    }

    fn rename(&self) {
        let state = self.state();
        let Some(current) = state.borrow().current else { return };
        let old = state.borrow().sets[current].0.clone();
        if let Some(name) = ui::ask_text("Rename the set of parameters", "Enter name of the parameter set", &old) {
            let mut s = state.borrow_mut();
            s.sets[current].0 = name;
            s.modified = true;
            drop(s);
            self.show_sets();
            (self.handler)(Event::Modified);
        }
    }

    fn remove(&self) {
        let state = self.state();
        let mut s = state.borrow_mut();
        let Some(current) = s.current else { return };
        s.sets.remove(current);
        // The next one, or else the one before.
        s.current = if current < s.sets.len() { Some(current) } else { current.checked_sub(1) };
        s.modified = true;
        drop(s);
        self.show_sets();
        self.show_values();
        (self.handler)(Event::Modified);
        self.preview(true);
    }

    fn collapse(&self, all: bool) {
        let state = self.state();
        let names = groups(&state.borrow().fields).into_iter().map(|g| g.0);
        *self.closed.borrow_mut() = if all { names.collect() } else { HashSet::new() };
        self.rebuild();
    }

    /// The user entered a value in one of the controls.
    fn entered(&self, control: usize, name: &str, value: String, now: bool) {
        if self.quiet.get() {
            return;
        }
        let state = self.state();
        let own = state.borrow().current.is_none().then(|| state.borrow().fields.iter().find(|f| f.name == name).cloned());
        // Without a set it is the design that changes.
        let written = own.flatten().is_some_and(|f| (self.handler)(Event::Write(f, value.clone())));
        if written {
            if let Some(f) = state.borrow_mut().fields.iter_mut().find(|f| f.name == name) {
                f.default = value.clone();
            }
        } else if state.borrow_mut().change(name, value.clone()) {
            self.show_sets();
        }
        self.quiet.set(true);
        for (i, n, set) in self.setters.borrow().iter() {
            if n == name && *i != control {
                set(&value);
            }
        }
        self.quiet.set(false);
        self.show_dots(&state.borrow());
        if !written {
            (self.handler)(Event::Modified);
        }
        self.preview(now);
    }

    pub fn has_focus(&self) -> bool {
        let Some(w) = self.view.window() else { return false };
        // Typing happens in an editor that stands in for the field.
        let view = w.firstResponder().and_then(|r| r.downcast::<NSView>().ok());
        view.is_some_and(|v| v.isDescendantOf(&self.view))
    }

    fn rebuild(&self) {
        for v in self.list.arrangedSubviews().iter() {
            v.removeFromSuperview();
        }
        self.setters.borrow_mut().clear();
        self.dots.borrow_mut().clear();
        let state = self.state();
        let fields = state.borrow().fields.clone();
        let size = settings::number("advanced/customizerFontSize");
        let font = ui::font(&settings::text("advanced/customizerFontFamily"), size);
        for (name, members) in groups(&fields) {
            let closed = self.closed.borrow().contains(&name);
            let content = ui::column(&[]);
            for i in members {
                let v = self.control(&fields[i], &font);
                content.addArrangedSubview(&v);
                ui::stretch(&content, &[&v]);
            }
            content.setHidden(closed);
            let arrow = |closed: bool| if closed { "▸" } else { "▾" };
            let head = ui::button(&format!("{} {name}", arrow(closed)), || {});
            head.setBordered(false);
            head.setFont(Some(&ui::bolder(&font)));
            let (me, title) = (self.me.clone(), name.clone());
            let (weak, body) = (objc2::rc::Weak::new(&*head), content.clone());
            ui::on(&head, move || {
                let (Some(c), Some(head)) = (me.upgrade(), weak.load()) else { return };
                let mut all = c.closed.borrow_mut();
                let closed = !all.remove(&title);
                if closed {
                    all.insert(title.clone());
                }
                body.setHidden(closed);
                head.setTitle(&ui::ns(&format!("{} {title}", arrow(closed))));
            });
            self.list.addArrangedSubview(&head);
            self.list.addArrangedSubview(&content);
            ui::stretch(&self.list, &[&content]);
        }
        if fields.is_empty() {
            self.list.addArrangedSubview(&ui::note("The design has no parameters, or has not been previewed yet."));
        }
        *self.shown.borrow_mut() = fields;
        self.show_values();
    }

    fn control(&self, f: &Field, font: &NSFont) -> Retained<NSView> {
        let id = self.setters.borrow().len();
        let (me, name) = (self.me.clone(), f.name.clone());
        let enter = move |value: String, now: bool| {
            if let Some(c) = me.upgrade() {
                c.entered(id, &name, value, now);
            }
        };
        let (mut below, mut range, mut wide, mut long) = (None, None, false, false);
        let (arrows, using) = (Rc::new(RefCell::new(Vec::<ui::Spinner>::new())), Rc::new(Using::default()));
        let (input, set): (Retained<NSView>, Box<dyn Fn(&str)>) = match &f.control {
            Control::Check => {
                let b = ui::check("", false, move |on| enter(on.to_string(), true));
                (b.clone().into_super().into_super(), Box::new(move |v| ui::set_checked(&b, v == "true")))
            }
            Control::Text { longest } => {
                let longest = longest.unwrap_or(usize::MAX);
                let t = ui::field("", move |v| enter(v.chars().take(longest).collect(), false));
                wide = true;
                (t.clone().into_super().into_super(), Box::new(move |v| t.setStringValue(&ui::ns(v))))
            }
            Control::Choice(items) => {
                let values: Vec<String> = items.iter().map(|i| i.1.clone()).collect();
                let labels: Vec<String> = items.iter().map(|i| i.0.clone()).collect();
                let chosen = values.clone();
                let p = ui::choice(&labels, 0, move |i| enter(chosen[i].clone(), true));
                p.setContentCompressionResistancePriority_forOrientation(200.0, NSLayoutConstraintOrientation::Horizontal);
                wide = true;
                let view = p.clone();
                let set = move |v: &str| {
                    // As values and as labels, since both may be in a file.
                    let at = values.iter().position(|x| x == v).or(labels.iter().position(|x| x == v));
                    p.selectItemAtIndex(at.unwrap_or(0) as isize);
                };
                (view.into_super().into_super().into_super(), Box::new(set))
            }
            Control::Numbers { .. } if is_color(f) => {
                let parts = numbers(&f.default).len();
                let well = NSColorWell::new(ui::mtm());
                ui::width(&well, 44.0);
                ui::height(&well, 22.0);
                if well.respondsToSelector(objc2::sel!(setSupportsAlpha:)) {
                    well.setSupportsAlpha(parts == 4);
                }
                let weak = objc2::rc::Weak::new(&*well);
                ui::on(&well, move || {
                    let Some(c) = weak.load().and_then(|w| w.color().colorUsingColorSpace(&NSColorSpace::sRGBColorSpace())) else { return };
                    let all = [c.redComponent(), c.greenComponent(), c.blueComponent(), c.alphaComponent()];
                    let all: Vec<String> = all[..parts].iter().map(|v| ui::shown((v * 1000.0).round() / 1000.0)).collect();
                    enter(format!("[{}]", all.join(", ")), false);
                });
                let view = well.clone();
                let set = move |v: &str| {
                    let new = numbers(v);
                    if new.len() == parts {
                        let part = |i: usize| new.get(i).map_or(1.0, |v| *v as f32);
                        well.setColor(&ui::of_color([part(0), part(1), part(2), part(3)]));
                    }
                };
                (view.into_super().into_super(), Box::new(set))
            }
            Control::Numbers { min, max, step, vector } => {
                let start = numbers(&f.default);
                let limits = [min.unwrap_or(-1e300), max.unwrap_or(1e300), step.unwrap_or_else(|| smallest(&start))];
                let values = Rc::new(RefCell::new(start.clone()));
                let row = ui::row(&[]);
                row.setSpacing(4.0);
                // Two or three fit beside the name.
                long = start.len() > 3;
                let room = if *vector { 48.0 } else { 70.0 };
                let quiet = |s: ui::Spinner| {
                    // The row keeps them, not their own fields.
                    let (arrows, using) = (Rc::downgrade(&arrows), using.clone());
                    s.with_quiet_arrows(room, move |on| {
                        using.keyboard.set(on);
                        if let Some(a) = arrows.upgrade() {
                            show_arrows(&a.borrow(), &using);
                        }
                    })
                };
                let mut spinners = Vec::new();
                let mut slider = None;
                for (i, v) in start.iter().enumerate() {
                    let (values, enter, vector) = (values.clone(), enter.clone(), *vector);
                    let change = move |v: f64| {
                        values.borrow_mut()[i] = v;
                        let all: Vec<String> = values.borrow().iter().map(|n| ui::shown(*n)).collect();
                        enter(if vector { format!("[{}]", all.join(", ")) } else { all.join("") }, false);
                    };
                    if let (Some(min), Some(max), false) = (min, max, vector) {
                        let bar = NSSlider::new(ui::mtm());
                        bar.setMinValue(*min);
                        bar.setMaxValue(*max);
                        bar.setDoubleValue(*v);
                        bar.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
                        let (weak, moved) = (objc2::rc::Weak::new(&*bar), change.clone());
                        let s = quiet(ui::Spinner::new(*v, limits, move |v| {
                            if let Some(b) = weak.load() {
                                b.setDoubleValue(v);
                            }
                            moved(v);
                        }));
                        let (weak, number) = (objc2::rc::Weak::new(&*bar), s.clone());
                        let [low, high, step] = limits;
                        let ends = ui::label(&format!("{} – {}", ui::shown(low), ui::shown(high)));
                        ends.setFont(Some(font));
                        ends.setTextColor(Some(&crate::look::soft()));
                        ends.setHidden(true);
                        let (shown, last) = (ends.clone(), Rc::new(Cell::new(0u32)));
                        range = Some(ends);
                        ui::on(&bar, move || {
                            let Some(b) = weak.load() else { return };
                            // Where it ends matters while it moves.
                            shown.setHidden(false);
                            last.set(last.get() + 1);
                            let (ends, last, now) = (shown.clone(), last.clone(), last.get());
                            ui::after(1.0, move || {
                                if last.get() == now {
                                    ends.setHidden(true);
                                }
                            });
                            // To the next step, without noise in the last digits.
                            let v = low + ((b.doubleValue() - low) / step).round() * step;
                            let v = (v * 1e9).round() / 1e9;
                            number.set(v);
                            change(v);
                        });
                        bar.setAccessibilityLabel(Some(&ui::ns(&words(&f.name))));
                        below = Some(bar.clone().into_super().into_super());
                        row.addArrangedSubview(&s.view);
                        spinners.push(s);
                        slider = Some(bar);
                    } else {
                        let s = quiet(ui::Spinner::new(*v, limits, change));
                        row.addArrangedSubview(&s.view);
                        spinners.push(s);
                    }
                }
                arrows.borrow_mut().extend(spinners.iter().cloned());
                let set = move |v: &str| {
                    let new = numbers(v);
                    if new.len() == values.borrow().len() {
                        for (s, v) in spinners.iter().zip(&new) {
                            s.set(*v);
                        }
                        if let (Some(s), Some(v)) = (&slider, new.first()) {
                            s.setDoubleValue(*v);
                        }
                        *values.borrow_mut() = new;
                    }
                };
                (row.into_super(), Box::new(set))
            }
        };
        self.setters.borrow_mut().push((id, f.name.clone(), set));
        self.with_labels(f, font, &Parts { input, slider: below, range, wide, long, spinners: arrows, using })
    }

    fn with_labels(&self, f: &Field, font: &NSFont, parts: &Parts) -> Retained<NSView> {
        let title = words(&f.name);
        let name = ui::label(&title);
        name.setFont(Some(font));
        // The code has the exact name.
        name.setToolTip(Some(&ui::ns(if f.description.is_empty() { &f.name } else { &f.description })));
        name.setContentCompressionResistancePriority_forOrientation(300.0, NSLayoutConstraintOrientation::Horizontal);
        let description = ui::note(&f.description);
        description.setFont(Some(font));
        let bold = ui::bolder(font);
        let (me, own) = (self.me.clone(), f.name.clone());
        let dot = ui::button("●", move || {
            if let Some(c) = me.upgrade() {
                c.restore(&own);
            }
        });
        dot.setBordered(false);
        dot.setFont(Some(&NSFont::systemFontOfSize(8.0)));
        dot.setContentTintColor(Some(&NSColor::controlAccentColor()));
        ui::width(&dot, 10.0);
        self.dots.borrow_mut().push((f.name.clone(), dot.clone()));
        let row = |label: &NSTextField| -> Retained<NSView> {
            label.setContentHuggingPriority_forOrientation(300.0, NSLayoutConstraintOrientation::Horizontal);
            ui::name_controls(&parts.input, &title);
            let r = ui::row(&[&dot, label, &ui::spacer()]);
            r.setSpacing(4.0);
            parts.range.iter().for_each(|v| r.addArrangedSubview(v));
            let below: Option<&NSView> = if parts.long { Some(&parts.input) } else { parts.slider.as_deref() };
            if !parts.long {
                r.addArrangedSubview(&parts.input);
            }
            if parts.wide {
                share(&parts.input, &r);
            }
            let Some(below) = below else { return r.into_super() };
            let line = if parts.long { ui::row(&[&ui::spacer(), below]) } else { ui::row(&[below]) };
            line.setEdgeInsets(NSEdgeInsets { top: 0.0, left: 14.0, bottom: 0.0, right: 0.0 });
            let c = ui::column(&[&r, &line]);
            c.setSpacing(2.0);
            ui::stretch(&c, &[&r, &line]);
            c.into_super()
        };
        let row = |label: &NSTextField| {
            let v = row(label);
            if !parts.spinners.borrow().is_empty() {
                let (spinners, using) = (parts.spinners.clone(), parts.using.clone());
                ui::on_pointer(&v, move |on| {
                    using.pointer.set(on);
                    show_arrows(&spinners.borrow(), &using);
                });
            }
            v
        };
        if f.description.is_empty() {
            name.setFont(Some(&bold));
            return row(&name);
        }
        match settings::number("customizer/details") as usize {
            0 => {
                name.setFont(Some(&bold));
                let r = row(&name);
                let words = ui::row(&[&description]);
                words.setEdgeInsets(NSEdgeInsets { top: 0.0, left: 14.0, bottom: 0.0, right: 0.0 });
                let c = ui::column(&[&r, &words]);
                c.setSpacing(2.0);
                ui::stretch(&c, &[&r, &words]);
                c.into_super()
            }
            1 => {
                name.setStringValue(&ui::ns(&format!("{title} - {}", f.description)));
                row(&name)
            }
            3 => {
                name.setStringValue(&ui::ns(&f.description));
                row(&name)
            }
            _ => row(&name),
        }
    }
}

fn show_arrows(spinners: &[ui::Spinner], using: &Using) {
    let on = using.pointer.get() || using.keyboard.get();
    spinners.iter().for_each(|s| s.show_arrows(on));
}

/// The step of a parameter without one: a unit of its last digit.
fn smallest(values: &[f64]) -> f64 {
    let digits = values.iter().map(|v| ui::shown(*v).split_once('.').map_or(0, |p| p.1.len())).max();
    10f64.powi(-(digits.unwrap_or(0).min(6) as i32))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn field(name: &str, group: &str, default: &str) -> Field {
        let control = Control::Text { longest: None };
        Field { name: name.into(), description: String::new(), group: group.into(), control, default: default.into() }
    }

    #[test]
    fn global_parameters_are_in_every_group() {
        let f = [field("a", "Global", ""), field("b", "One", ""), field("c", "Hidden", ""), field("d", "Two", "")];
        assert_eq!(groups(&f), [("One".to_string(), vec![1, 0]), ("Two".to_string(), vec![3, 0])]);
        assert_eq!(groups(&f[..1]), [("Global".to_string(), vec![0])]);
    }

    #[test]
    fn changes_make_sets_and_survive() {
        let mut p = Parameters { fields: vec![field("a", "G", "1"), field("b", "G", "2")], ..Default::default() };
        assert_eq!(p.values(), None);
        assert!(p.change("a", "5".into()));
        assert!(!p.change("b", "6".into()));
        assert_eq!(p.sets[0].0, "New set 1");
        let design = std::env::temp_dir().join(format!("cygnus-app-{}.scad", std::process::id()));
        let design = design.to_string_lossy();
        p.save(&design, false).unwrap();
        let mut q = Parameters::default();
        q.load(&design);
        assert_eq!(q.sets, p.sets);
        assert!(q.current.is_none() && !p.modified);
        // Without sets the file goes as well.
        q.sets.clear();
        q.save(&design, false).unwrap();
        assert!(!std::path::Path::new(&sets_file(&design)).exists());
    }

    #[test]
    fn changed_values_are_known() {
        let mut p = Parameters { fields: vec![field("a", "G", "1"), field("b", "G", "2")], ..Default::default() };
        p.remember(false);
        assert_eq!(p.original(&p.fields[0]), None);
        p.fields[0].default = "5".into();
        p.remember(false);
        assert_eq!(p.original(&p.fields[0]), Some("1".into()));
        p.remember(true);
        assert_eq!(p.original(&p.fields[0]), None);
        // With a set the design's own values are the originals.
        p.change("b", "9".into());
        assert_eq!(p.original(&p.fields[1]), Some("2".into()));
    }

    #[test]
    fn controls_stay_while_values_change() {
        let number = |v: &str, max| Field {
            control: Control::Numbers { min: None, max, step: None, vector: false },
            ..field("a", "G", v)
        };
        assert!(same_controls(&[number("1.5", None)], &[number("2", None)]));
        assert!(!same_controls(&[number("2", None)], &[number("1.5", None)]));
        assert!(!same_controls(&[number("2", None)], &[number("2", Some(9.0))]));
        assert!(!same_controls(&[number("2", None)], &[]));
    }

    #[test]
    fn colors_are_known() {
        let number = |name: &str, v: &str, vector| Field {
            control: Control::Numbers { min: None, max: None, step: None, vector },
            ..field(name, "G", v)
        };
        assert!(is_color(&number("wallColor", "[0.2, 0.5, 1]", true)));
        assert!(is_color(&number("colour", "[0.2, 0.5, 1, 0.5]", true)));
        // Not so for other lists, other numbers and other names.
        assert!(!is_color(&number("color", "[0.2, 0.5]", true)));
        assert!(!is_color(&number("color", "[20, 50, 100]", true)));
        assert!(!is_color(&number("size", "[0.2, 0.5, 1]", true)));
        assert!(!is_color(&number("color", "0.5", false)));
        // The control changes with it.
        assert!(!same_controls(&[number("color", "[0, 1, 1]", true)], &[number("color", "[0, 1, 2]", true)]));
    }

    #[test]
    fn names_are_words() {
        assert_eq!(words("wall_height"), "wall height");
        assert_eq!(words("heightOfRing"), "height of ring");
        assert_eq!(words("innerID"), "inner ID");
        assert_eq!(words("Width"), "Width");
        assert_eq!(words("M3Screw"), "M3 screw");
        assert_eq!(words("count"), "count");
    }

    #[test]
    fn steps() {
        assert_eq!(smallest(&[1.0]), 1.0);
        assert_eq!(smallest(&[0.25, 3.5]), 0.01);
    }
}
