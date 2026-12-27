//! The console and the error log.

use crate::engine::Line;
use crate::i18n::tr;
use crate::runs::{Done, Runs};
use crate::table::Table;
use crate::{look, settings, ui};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use cygnus_core::diag::Group;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Goes to a line of a file.
type Jump = Rc<dyn Fn(&str, usize)>;

define_class!(
    /// Handles clicks on links in the console.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADLinks"]
    #[ivars = Box<dyn Fn(&str)>]
    struct Links;

    unsafe impl NSObjectProtocol for Links {}
    unsafe impl NSTextDelegate for Links {}

    unsafe impl NSTextViewDelegate for Links {
        #[unsafe(method(textView:clickedOnLink:atIndex:))]
        fn clicked(&self, _: &NSTextView, link: &AnyObject, _: NSUInteger) -> bool {
            let text = link.downcast_ref::<NSString>().map(|s| s.to_string()).unwrap_or_default();
            (self.ivars())(&text);
            true
        }
    }
);

fn back(group: Group) -> Option<Retained<NSColor>> {
    let color = match group {
        Group::Warning | Group::UiWarning | Group::FontWarning | Group::ExportWarning => NSColor::systemOrangeColor(),
        Group::Error | Group::ExportError | Group::ParserError | Group::UiError => NSColor::systemRedColor(),
        Group::Deprecated => NSColor::systemBrownColor(),
        Group::Trace => NSColor::systemGrayColor(),
        Group::Echo => NSColor::systemCyanColor(),
        _ => return None,
    };
    Some(color.colorWithAlphaComponent(0.2))
}

/// A line for each run, or all that the original says.
pub struct Console {
    pub view: Retained<NSStackView>,
    text: Retained<NSTextView>,
    lines: Cell<usize>,
    log: Retained<NSTextView>,
    runs: RefCell<Runs>,
    /// The log will be written again soon.
    due: Cell<bool>,
    me: Weak<Console>,
}

/// Text that can be read and has links. `follow` gets what a link stands for.
fn reading(follow: impl Fn(&str) + 'static) -> (Retained<NSScrollView>, Retained<NSTextView>) {
    let view = NSTextView::scrollableTextView(ui::mtm());
    let text = view.documentView().and_then(|v| v.downcast::<NSTextView>().ok()).expect("made with a text view");
    // The panel behind it has a ground.
    text.setBackgroundColor(&NSColor::clearColor());
    view.setDrawsBackground(false);
    text.setTextContainerInset(NSSize::new(4.0, 4.0));
    text.setEditable(false);
    text.setRichText(true);
    text.setAutomaticLinkDetectionEnabled(false);
    let links = Links::alloc(ui::mtm()).set_ivars(Box::new(follow));
    let links: Retained<Links> = unsafe { msg_send![super(links), init] };
    text.setDelegate(Some(ProtocolObject::from_ref(&*links)));
    ui::attach(&text, sel!(clickedOnLink:), &links);
    (view, text)
}

fn go(jump: &Jump, link: &str) {
    if let Some((line, file)) = link.split_once(':') {
        jump(file, line.parse().unwrap_or(1));
    }
}

impl Console {
    pub fn new(jump: Jump) -> Rc<Console> {
        Rc::new_cyclic(|me: &Weak<Console>| {
            let to = jump.clone();
            let (full, text) = reading(move |l| go(&to, l));
            let underline = NSMutableDictionary::<NSString, AnyObject>::new();
            // SAFETY: the names are constants and the values fit them.
            unsafe {
                let one = NSNumber::new_i32(1);
                underline.setObject_forKey(&*one, ProtocolObject::from_ref(NSUnderlineStyleAttributeName));
                text.setLinkTextAttributes(Some(&underline));
            }
            let weak = me.clone();
            let (short, log) = reading(move |l| match l.strip_prefix("run:").and_then(|n| n.parse().ok()) {
                Some(id) => {
                    if let Some(c) = weak.upgrade() {
                        c.runs.borrow_mut().toggle(id);
                        c.show_runs(false);
                    }
                }
                None => go(&jump, l),
            });
            let hand = NSMutableDictionary::<NSString, AnyObject>::new();
            // SAFETY: the name is a constant and the value fits it.
            unsafe {
                let cursor = NSCursor::pointingHandCursor();
                hand.setObject_forKey(&*cursor, ProtocolObject::from_ref(NSCursorAttributeName));
                log.setLinkTextAttributes(Some(&hand));
            }
            let call = |f: fn(&Console)| {
                let me = me.clone();
                move || {
                    if let Some(c) = me.upgrade() {
                        f(&c);
                    }
                }
            };
            for t in [&text, &log] {
                let menu = ui::menu("");
                ui::add_item(&menu, &tr("Copy All"), true, call(Console::copy));
                ui::add_item(&menu, &tr("Clear"), true, call(Console::clear));
                ui::add_item(&menu, &tr("Save As..."), true, call(Console::save));
                // SAFETY: the menu is kept by the view.
                unsafe { t.setMenu(Some(&menu)) };
            }
            let is_full = settings::flag("console/full");
            full.setHidden(!is_full);
            short.setHidden(is_full);
            let shown = [short.clone(), full.clone()];
            let kind = ui::segments(&[&tr("Runs"), &tr("Full Text")], is_full as usize, move |i| {
                settings::set_flag("console/full", i == 1);
                shown.iter().enumerate().for_each(|(n, v)| v.setHidden(n != i));
            });
            kind.setAccessibilityLabel(Some(&ui::ns(&tr("What the console shows"))));
            let top = ui::row(&[
                &kind, &ui::spacer(), &ui::button("Copy All", call(Console::copy)), &ui::button("Clear", call(Console::clear)),
            ]);
            ui::inset(&top, 4.0);
            let view = ui::column(&[&top, &short, &full]);
            view.setSpacing(0.0);
            ui::stretch(&view, &[&top, &short, &full]);
            Console { view, text, lines: Cell::new(0), log, runs: RefCell::default(), due: Cell::new(false), me: me.clone() }
        })
    }

    pub fn begin(&self, render: bool, live: bool, design: &str) {
        self.runs.borrow_mut().begin(render, live, design);
        self.show_soon();
    }

    pub fn end(&self, done: Done) {
        self.runs.borrow_mut().end(done);
        self.show_soon();
    }

    /// Many changes at once are shown at once.
    fn show_soon(&self) {
        if !self.due.replace(true) {
            let me = self.me.clone();
            ui::after(0.05, move || {
                if let Some(c) = me.upgrade() {
                    c.due.set(false);
                    c.show_runs(true);
                }
            });
        }
    }

    fn show_runs(&self, to_end: bool) {
        // SAFETY: used only here.
        let Some(storage) = (unsafe { self.log.textStorage() }) else { return };
        storage.setAttributedString(&self.runs.borrow().text(back));
        if to_end {
            self.log.scrollRangeToVisible(NSRange::new(storage.length(), 0));
        }
    }

    /// The text of the original, whatever is shown.
    fn copy(&self) {
        ui::copy(&self.text.string().to_string());
    }

    fn save(&self) {
        let title = tr("Save console content");
        if let Some(path) = ui::save_panel(&title, "console.txt") {
            if let Err(e) = std::fs::write(&path, self.text.string().to_string()) {
                ui::ask(&title, &format!("{path}: {e}"), &["OK"], true);
            }
        }
    }

    /// The last lines that are not empty.
    pub fn recent(&self, count: usize) -> String {
        let text = self.text.string().to_string();
        let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
        lines[lines.len().saturating_sub(count)..].join("\n")
    }

    pub fn clear(&self) {
        self.text.setString(&ui::ns(""));
        self.lines.set(0);
        self.runs.borrow_mut().clear();
        self.show_soon();
    }

    pub fn add(&self, new: &[Line]) {
        self.runs.borrow_mut().add(new);
        self.show_soon();
        // SAFETY: used only here.
        let Some(storage) = (unsafe { self.text.textStorage() }) else { return };
        let limit = settings::number("advanced/consoleMaxLines").max(0.0) as usize;
        let font = ui::font(&settings::text("advanced/consoleFontFamily"), settings::number("advanced/consoleFontSize"));
        // More than fits would be thrown away again.
        let skip = if limit > 0 { new.len().saturating_sub(limit) } else { 0 };
        storage.beginEditing();
        for l in &new[skip..] {
            let s = ui::styled(&format!("{}\n", l.text), &font, Some(&look::ink()), back(l.group).as_deref());
            if l.line > 0 {
                let link = ui::ns(&format!("{}:{}", l.line, l.file));
                // SAFETY: text is a valid link.
                unsafe {
                    s.addAttribute_value_range(NSLinkAttributeName, &link, NSRange::new(0, s.length().saturating_sub(1)));
                }
            }
            storage.appendAttributedString(&s);
            self.lines.set(self.lines.get() + 1 + l.text.matches('\n').count());
        }
        if limit > 0 && self.lines.get() > limit + limit / 10 {
            let text = storage.string().to_string();
            let drop = self.lines.get() - limit;
            let end: usize = text.split_inclusive('\n').take(drop).map(|l| l.encode_utf16().count()).sum();
            storage.deleteCharactersInRange(NSRange::new(0, end));
            self.lines.set(limit);
        }
        storage.endEditing();
        self.text.scrollRangeToVisible(NSRange::new(storage.length(), 0));
    }

    /// Changes the font of what is there.
    pub fn apply_settings(&self) {
        let font = ui::font(&settings::text("advanced/consoleFontFamily"), settings::number("advanced/consoleFontSize"));
        self.text.setFont(Some(&font));
        self.show_runs(false);
    }
}

/// As the original names them in this table. Plain output has no name.
fn label(group: Group) -> &'static str {
    match group {
        Group::None | Group::HtmlLink => "",
        Group::UiWarning => "UI-WARNING",
        g => g.name(),
    }
}

const FILTERS: [&str; 9] = [
    "All", "ERROR", "WARNING", "UI-WARNING", "FONT-WARNING", "EXPORT-WARNING", "EXPORT-ERROR", "PARSER-ERROR", "DEPRECATED",
];

/// Warnings and errors only, as a table.
pub struct ErrorLog {
    pub view: Retained<NSStackView>,
    table: Table,
    all: Rc<RefCell<Vec<Line>>>,
    filter: Rc<Cell<usize>>,
    next: Cell<usize>,
    jump: Jump,
}

fn matching(all: &[Line], filter: usize) -> Vec<Line> {
    all.iter().filter(|l| filter == 0 || label(l.group) == FILTERS[filter]).cloned().collect()
}

fn fill(table: &Table, all: &[Line], filter: usize) {
    let rows = matching(all, filter).into_iter().map(|l| {
        let file = l.file.rsplit('/').next().unwrap_or("").to_string();
        let line = if l.line > 0 { l.line.to_string() } else { String::new() };
        vec![label(l.group).to_string(), file, line, l.message]
    });
    table.set(rows.collect(), Vec::new());
}

impl ErrorLog {
    pub fn new(jump: Jump) -> ErrorLog {
        let table = Table::new(&[("Group", 110.0), ("File", 120.0), ("Line", 45.0), ("Info", 600.0)]);
        table.view.setAccessibilityLabel(Some(&ui::ns(&tr("Error-Log"))));
        let all: Rc<RefCell<Vec<Line>>> = Rc::default();
        let filter = Rc::new(Cell::new(0));
        let (t, a, f) = (table.clone(), all.clone(), filter.clone());
        let titles: Vec<String> = FILTERS.iter().map(|f| tr(f)).collect();
        let choice = ui::choice(&titles, 0, move |i| {
            f.set(i);
            fill(&t, &a.borrow(), i);
        });
        let (a, f, j) = (all.clone(), filter.clone(), jump.clone());
        table.on_open(move |row| {
            let line = matching(&a.borrow(), f.get()).get(row).cloned();
            if let Some(l) = line.filter(|l| l.line > 0) {
                j(&l.file, l.line);
            }
        });
        let top = ui::row(&[&ui::label("Show"), &choice]);
        ui::inset(&top, 4.0);
        let view = ui::column(&[&top, &table.scroll]);
        view.setSpacing(0.0);
        ui::stretch(&view, &[&table.scroll]);
        ErrorLog { view, table, all, filter, next: Cell::new(0), jump }
    }

    pub fn clear(&self) {
        self.all.borrow_mut().clear();
        self.next.set(0);
        self.table.set(Vec::new(), Vec::new());
    }

    pub fn add(&self, lines: &[Line]) {
        let wanted = |l: &&Line| FILTERS[1..].contains(&label(l.group));
        let new: Vec<Line> = lines.iter().filter(wanted).cloned().collect();
        if !new.is_empty() {
            self.all.borrow_mut().extend(new);
            fill(&self.table, &self.all.borrow(), self.filter.get());
        }
    }

    /// Selects the next entry with a place and goes there.
    pub fn go_to_next(&self) {
        let shown = matching(&self.all.borrow(), self.filter.get());
        if shown.is_empty() {
            return;
        }
        let row = self.next.get() % shown.len();
        self.next.set(row + 1);
        self.table.select(row);
        if shown[row].line > 0 {
            (self.jump)(&shown[row].file, shown[row].line);
        }
    }
}
