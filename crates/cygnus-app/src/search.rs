//! Looks for commands, settings, designs and examples by their names.

use crate::i18n::{self, tr};
use crate::table::{Look, Table};
use crate::{look, menus, prefs, settings, ui, window};
use objc2::rc::Retained;
use objc2::runtime::{NSObjectProtocol, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::RefCell;
use std::rc::Rc;

const USED: &str = "search/used";

/// Something that can be found.
#[derive(Clone)]
struct Entry {
    title: String,
    /// Where it belongs, such as a menu or a page.
    place: String,
    key: String,
    /// Other words for it.
    more: String,
    usable: bool,
    action: Action,
}

#[derive(Clone)]
enum Action {
    Command(menus::Command),
    Setting(prefs::Setting),
    File(String),
    /// The sheet with all formats.
    Export,
}

/// How many of those used last come first.
const LAST: usize = 5;
/// What most want to do next.
const USUAL: [&str; 5] = ["export", "Render", "MeasureDistance", "MeasureAngle", "Section"];

impl Entry {
    /// Stays the same in every language.
    fn key(&self) -> String {
        match &self.action {
            Action::Command(c) => format!("{c:?}"),
            Action::Setting(s) => format!("setting {} {}", s.page, i18n::original(&s.title).unwrap_or_else(|| s.title.clone())),
            Action::File(path) => format!("file {path}"),
            Action::Export => "export".into(),
        }
    }
}

/// What was used last comes first, then the usual, then the rest as it was.
fn in_order(entries: Vec<Entry>, last: &[String]) -> Vec<Entry> {
    let mut all: Vec<(usize, Entry)> = entries
        .into_iter()
        .map(|e| {
            let key = e.key();
            let first = last.iter().map(String::as_str).chain(USUAL);
            // A recent file can also be an example. One of them is enough at the top.
            (first.into_iter().position(|k| k == key).unwrap_or(usize::MAX), e)
        })
        .collect();
    all.sort_by_key(|e| e.0);
    all.dedup_by(|b, a| a.0 == b.0 && a.0 != usize::MAX);
    all.into_iter().map(|e| e.1).collect()
}

/// How well an entry fits what was typed, the smaller the better. Every word
/// has to be somewhere in it.
fn rank(e: &Entry, query: &str) -> Option<usize> {
    let title = e.title.to_lowercase();
    let mut all = 0;
    for word in query.to_lowercase().split_whitespace() {
        let starts = |text: &str| text.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(word));
        all += match () {
            _ if title.starts_with(word) => 0,
            _ if starts(&title) => 1,
            _ if starts(&e.more.to_lowercase()) => 3,
            _ if title.contains(word) => 4,
            _ if starts(&e.place.to_lowercase()) => 6,
            _ => return None,
        };
    }
    Some(all * 100 + title.chars().count().min(99) + if e.usable { 0 } else { 50 })
}

fn found(entries: &[Entry], query: &str) -> Vec<Entry> {
    let mut out: Vec<(usize, &Entry)> = entries.iter().filter_map(|e| Some((rank(e, query)?, e))).collect();
    if !query.trim().is_empty() {
        out.sort_by_key(|e| e.0);
    }
    out.into_iter().map(|e| e.1.clone()).take(200).collect()
}

fn entries() -> Vec<Entry> {
    let mut out: Vec<Entry> = menus::listed()
        .into_iter()
        .map(|l| {
            let usable = window::state(l.command).0;
            Entry { title: l.title, place: l.place, key: l.key, more: l.original, usable, action: Action::Command(l.command) }
        })
        .collect();
    out.push(Entry {
        title: tr("Export"),
        place: tr("File"),
        key: String::new(),
        more: "Save as STL 3MF PDF SVG DXF".into(),
        usable: window::current().is_some(),
        action: Action::Export,
    });
    let name = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
    let file = |p: String, place: String| Entry {
        title: name(&p), place, key: String::new(), more: String::new(), usable: true, action: Action::File(p),
    };
    out.extend(menus::recent().into_iter().map(|p| file(p, tr("Recent Files"))));
    for (group, files) in menus::examples() {
        out.extend(files.into_iter().map(|p| file(p, format!("{}, {}", tr("Examples"), tr(&group)))));
    }
    out.extend(prefs::names().into_iter().map(|s| Entry {
        place: [tr("Settings"), tr(s.page), s.group.clone()].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", "),
        key: String::new(),
        more: i18n::original(&s.title).unwrap_or_default(),
        usable: true,
        title: s.title.clone(),
        action: Action::Setting(s),
    }));
    in_order(out, &settings::list(USED))
}

struct State {
    entries: Vec<Entry>,
    shown: RefCell<Vec<Entry>>,
    list: Table,
}

define_class!(
    /// The window with the field and the list. It closes when it is left.
    #[unsafe(super(NSPanel, NSWindow, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADSearch"]
    #[ivars = State]
    struct Panel;

    unsafe impl NSObjectProtocol for Panel {}

    unsafe impl NSWindowDelegate for Panel {
        #[unsafe(method(windowDidResignKey:))]
        fn left(&self, _: &NSNotification) {
            // It stays while the user looks something up in another program.
            ui::later(|| {
                if NSApplication::sharedApplication(ui::mtm()).isActive() {
                    close();
                }
            });
        }
    }

    unsafe impl NSControlTextEditingDelegate for Panel {
        #[unsafe(method(controlTextDidChange:))]
        fn typed(&self, n: &NSNotification) {
            if let Some(f) = n.object().and_then(|o| o.downcast::<NSTextField>().ok()) {
                self.show(&f.stringValue().to_string());
            }
        }

        #[unsafe(method(control:textView:doCommandBySelector:))]
        fn key(&self, _: &NSControl, _: &NSTextView, command: Sel) -> bool {
            let list = &self.ivars().list;
            let (at, mut known) = (list.selected(), true);
            let last = list.len().saturating_sub(1);
            if command == sel!(moveDown:) {
                list.select(at.map_or(0, |a| (a + 1).min(last)));
            } else if command == sel!(moveUp:) {
                list.select(at.map_or(0, |a| a.saturating_sub(1)));
            } else if command == sel!(insertNewline:) {
                self.choose(at.unwrap_or(0));
            } else if command == sel!(cancelOperation:) {
                close();
            } else {
                known = false;
            }
            known
        }
    }

    unsafe impl NSTextFieldDelegate for Panel {}
);

impl Panel {
    fn show(&self, query: &str) {
        let s = self.ivars();
        let new = found(&s.entries, query);
        let rows = new.iter().map(|e| vec![e.title.clone(), if e.key.is_empty() { e.place.clone() } else { format!("{}   {}", e.place, e.key) }]);
        let looks = new.iter().map(|e| Look { color: (!e.usable).then(NSColor::disabledControlTextColor), ..Look::default() });
        s.list.set(rows.collect(), looks.collect());
        if !new.is_empty() {
            s.list.select(0);
        }
        *s.shown.borrow_mut() = new;
    }

    fn choose(&self, row: usize) {
        let Some(e) = self.ivars().shown.borrow().get(row).filter(|e| e.usable).cloned() else { return };
        let mut used = settings::list(USED);
        used.retain(|k| *k != e.key());
        used.insert(0, e.key());
        used.truncate(LAST);
        settings::set(USED, &used.join("\n"));
        close();
        // When the window behind it has the keyboard again.
        ui::later(move || match &e.action {
            Action::Command(c) => window::perform(*c),
            Action::Setting(s) => prefs::show_setting(s),
            Action::File(path) => window::open_file(path),
            Action::Export => {
                if let Some(w) = window::current() {
                    w.offer_exports();
                }
            }
        });
    }
}

thread_local!(static OPEN: RefCell<Option<Retained<Panel>>> = const { RefCell::new(None) });

fn close() {
    if let Some(p) = OPEN.take() {
        p.setDelegate(None);
        p.orderOut(None);
        if let Some(w) = window::current() {
            w.ns.makeKeyWindow();
        }
    }
}

/// Opens it over the window in front, or closes it.
pub fn toggle() {
    if OPEN.with(|o| o.borrow().is_some()) {
        return close();
    }
    let list = Table::new(&[("", 330.0), ("", 250.0)]);
    list.view.setAccessibilityLabel(Some(&ui::ns(&tr("Commands, settings, examples"))));
    list.scroll.setHasHorizontalScroller(false);
    list.view.setRowHeight(ui::row_height() + 6.0);
    let field = NSTextField::textFieldWithString(&ui::ns(""), ui::mtm());
    field.setPlaceholderString(Some(&ui::ns(&tr("Search commands, settings, examples"))));
    field.setAccessibilityLabel(Some(&ui::ns(&tr("Search commands, settings, examples"))));
    field.setFont(Some(&ui::interface_font(4.0, false)));
    field.setBordered(false);
    field.setDrawsBackground(false);
    field.setFocusRingType(NSFocusRingType::None);
    let icon = NSImageView::new(ui::mtm());
    icon.setImage(look::symbol("search", 16.0).as_deref());
    icon.setContentTintColor(Some(&look::soft()));
    ui::width(&icon, 22.0);
    let first = ui::row(&[&icon, &field]);
    let all = ui::column(&[&first, &ui::separator(), &list.scroll]);
    all.setSpacing(10.0);
    ui::inset(&all, 14.0);
    ui::stretch(&all, &[&first, &list.scroll]);
    ui::width(&all, 640.0);
    ui::height(&all, 420.0);

    let state = State { entries: entries(), shown: RefCell::default(), list };
    let panel = Panel::alloc(ui::mtm()).set_ivars(state);
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::FullSizeContentView;
    let size = NSRect::new(NSPoint::ZERO, NSSize::new(640.0, 420.0));
    // SAFETY: this is how a window is initialised. It is released with the last reference.
    let panel: Retained<Panel> = unsafe {
        let p: Retained<Panel> = msg_send![
            super(panel), initWithContentRect: size, styleMask: style, backing: NSBackingStoreType::Buffered, defer: false
        ];
        p.setReleasedWhenClosed(false);
        p
    };
    panel.setTitle(&ui::ns(&tr("Search")));
    panel.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    panel.setTitlebarAppearsTransparent(true);
    panel.setBackgroundColor(Some(&look::panel()));
    panel.setContentView(Some(&all));
    panel.setDelegate(Some(ProtocolObject::from_ref(&*panel)));
    // SAFETY: the panel lives longer than the field in it.
    unsafe { field.setDelegate(Some(ProtocolObject::from_ref(&*panel))) };
    let weak = Rc::new(objc2::rc::Weak::new(&*panel));
    let choose = weak.clone();
    panel.ivars().list.on_click(move |row| {
        if let Some(p) = choose.load() {
            p.choose(row);
        }
    });
    match window::current().map(|w| w.ns.frame()) {
        Some(f) => {
            let x = f.origin.x + (f.size.width - size.size.width) / 2.0;
            panel.setFrameTopLeftPoint(NSPoint::new(x, f.origin.y + f.size.height - 60.0));
        }
        None => panel.center(),
    }
    panel.show("");
    panel.makeKeyAndOrderFront(None);
    panel.makeFirstResponder(Some(&field));
    OPEN.set(Some(panel));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(title: &str, more: &str, usable: bool) -> Entry {
        let action = Action::File(String::new());
        Entry { title: title.into(), place: "View".into(), key: String::new(), more: more.into(), usable, action }
    }

    #[test]
    fn the_best_comes_first() {
        let all = [entry("Parameters", "Customizer", true), entry("Show Edges", "", true), entry("Edges", "", false), entry("Hedge", "", true)];
        let titles = |q: &str| found(&all, q).into_iter().map(|e| e.title).collect::<Vec<_>>();
        assert_eq!(titles("edge"), ["Edges", "Show Edges", "Hedge"]);
        assert_eq!(titles("custom"), ["Parameters"]);
        assert_eq!(titles("edges show"), ["Show Edges"]);
        assert_eq!(titles("view").len(), 4);
        assert_eq!(titles("").len(), 4);
        assert!(titles("nothing").is_empty());
    }

    #[test]
    fn what_was_used_comes_first() {
        let command = |c: menus::Command| Entry { action: Action::Command(c), ..entry(&format!("{c:?}"), "", true) };
        let file = |p: &str| Entry { action: Action::File(p.into()), ..entry(p, "", true) };
        let all = vec![
            command(menus::Command::About),
            command(menus::Command::Section),
            command(menus::Command::Render),
            file("a.scad"),
            file("b.scad"),
            Entry { action: Action::Export, ..entry("Export", "", true) },
            file("b.scad"),
        ];
        let titles = |last: &[&str]| {
            let last: Vec<String> = last.iter().map(|l| l.to_string()).collect();
            in_order(all.clone(), &last).into_iter().map(|e| e.title).collect::<Vec<_>>()
        };
        assert_eq!(titles(&[])[..4], ["Export", "Render", "Section", "About"]);
        assert_eq!(titles(&["file b.scad", "Section", "gone"]), ["b.scad", "Section", "Export", "Render", "About", "a.scad"]);
    }
}
