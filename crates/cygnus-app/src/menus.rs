//! The commands of the program, and the menus that offer them.

use crate::about::{self, NAME};
use crate::i18n::tr;
use crate::{look, resources, ui, window};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol};
use objc2::{define_class, msg_send, sel, AnyThread, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use cygnus_core::format::Format;
use std::cell::RefCell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    New, Open, ClearRecent, Reload, NewWindow, OpenInWindow, Close, Save, SaveAs, SaveCopy, SaveAll,
    PythonRevoke, PythonSelect, PythonCreate,
    Export(Format), LibraryFolder,
    Undo, Redo, Indent, Unindent, ToggleComment, Comment, Uncomment, LineUp, LineDown, TabsToSpaces,
    ToggleBookmark, NextBookmark, PreviousBookmark, NextTab, PreviousTab,
    CopyImage, CopyTranslation, CopyRotation, CopyDistance, CopyFov,
    Find, Replace, FindNext, FindPrevious, FindSelection, NextError, UseSuggestion, FontBigger, FontSmaller,
    Templates, FoldAll, Preferences,
    LiveUpdate, AutoReload, ReloadPreview, Preview, Render, Print, MeasureDistance, MeasureAngle, Section, CheckValidity,
    DisplayAst, DisplayCsg, DisplayProducts, FlushCaches, Cancel,
    ShowPreview, ThrownTogether, Edges, Axes, Grid, Scales, Crosshairs,
    Top, Bottom, Left, Right, Front, Back, Diagonal, Center, ViewAll, ResetView, ZoomIn, ZoomOut,
    Perspective, Orthogonal, HideEditorToolbar, HideViewToolbar,
    Panel(usize), NextWindow, PreviousWindow, JumpTo,
    Search, Welcome, About, Homepage, Documentation, OfflineDocumentation, CheatSheet, OfflineCheatSheet, LibraryInfo,
}

use Command as C;

struct Entry {
    command: Command,
    title: &'static str,
    /// Such as `shift+cmd+s`.
    key: &'static str,
    icon: &'static str,
}

const fn e(command: Command, title: &'static str, key: &'static str, icon: &'static str) -> Entry {
    Entry { command, title, key, icon }
}

pub const PANELS: [&str; 9] = [
    "Editor", "Console", "Customizer", "Animate", "Viewport-Control", "Error-Log", "Font List", "Color List", "AI Chat",
];

const ENTRIES: &[Entry] = &[
    e(C::New, "New File", "cmd+n", "new"),
    e(C::Open, "Open File...", "cmd+o", "open"),
    e(C::ClearRecent, "Clear Recent", "", ""),
    e(C::Reload, "Reload", "cmd+r", ""),
    e(C::NewWindow, "New Window", "", ""),
    e(C::OpenInWindow, "Open in New Window", "", ""),
    e(C::Close, "Close", "cmd+w", ""),
    e(C::Save, "Save", "cmd+s", "save"),
    e(C::SaveAs, "Save As...", "shift+cmd+s", ""),
    e(C::SaveCopy, "Save a Copy...", "", ""),
    e(C::SaveAll, "Save All", "", ""),
    e(C::Export(Format::AsciiStl), "Export as STL (ascii)...", "", "export-stl"),
    e(C::Export(Format::BinaryStl), "Export as STL (binary)...", "", "export-stl"),
    e(C::Export(Format::Obj), "Export as OBJ...", "", "export-obj"),
    e(C::Export(Format::Pov), "Export as POV...", "", "export-pov"),
    e(C::Export(Format::Off), "Export as OFF...", "", "export-off"),
    e(C::Export(Format::Wrl), "Export as WRL...", "", "export-wrl"),
    e(C::Export(Format::ThreeMf), "Export as 3MF...", "", "export-3mf"),
    e(C::Export(Format::Dxf), "Export as DXF...", "", "export-dxf"),
    e(C::Export(Format::Svg), "Export as SVG...", "", "export-svg"),
    e(C::Export(Format::Csg), "Export as CSG...", "", "export-csg"),
    e(C::Export(Format::Pdf), "Export as PDF...", "", "export-pdf"),
    e(C::Export(Format::Png), "Export as Image...", "", "export-png"),
    e(C::PythonRevoke, "Revoke Trusted Python Files", "", ""),
    e(C::PythonSelect, "Select Virtual Environment", "", ""),
    e(C::PythonCreate, "Create Virtual Environment", "", ""),
    e(C::LibraryFolder, "Show Library Folder...", "", ""),
    e(C::Undo, "Undo", "cmd+z", "undo"),
    e(C::Redo, "Redo", "shift+cmd+z", "redo"),
    e(C::Indent, "Indent", "cmd+i", "indent"),
    e(C::Unindent, "Unindent", "shift+cmd+i", "unindent"),
    e(C::ToggleComment, "Toggle Comment", "cmd+/", ""),
    e(C::Comment, "Comment", "cmd+d", ""),
    e(C::Uncomment, "Uncomment", "shift+cmd+d", ""),
    e(C::LineUp, "Move Line Up", "alt+cmd+up", ""),
    e(C::LineDown, "Move Line Down", "alt+cmd+down", ""),
    e(C::TabsToSpaces, "Convert Tabs to Spaces", "", ""),
    e(C::ToggleBookmark, "Toggle Bookmark", "cmd+f2", ""),
    e(C::NextBookmark, "Next Bookmark", "f2", ""),
    e(C::PreviousBookmark, "Previous Bookmark", "shift+f2", ""),
    e(C::NextTab, "Next Tab", "ctrl+tab", ""),
    e(C::PreviousTab, "Previous Tab", "ctrl+shift+tab", ""),
    e(C::CopyImage, "Copy viewport image", "shift+cmd+c", ""),
    e(C::CopyTranslation, "Copy viewport translation", "cmd+t", ""),
    e(C::CopyRotation, "Copy viewport rotation", "", ""),
    e(C::CopyDistance, "Copy viewport distance", "", ""),
    e(C::CopyFov, "Copy viewport fov", "", ""),
    e(C::Find, "Find...", "cmd+f", ""),
    e(C::Replace, "Find and Replace...", "alt+cmd+f", ""),
    e(C::FindNext, "Find Next", "cmd+g", ""),
    e(C::FindPrevious, "Find Previous", "shift+cmd+g", ""),
    e(C::FindSelection, "Use Selection for Find", "cmd+e", ""),
    e(C::NextError, "Jump to next error", "alt+cmd+e", ""),
    e(C::UseSuggestion, "Use Suggestion", "ctrl+cmd+e", ""),
    e(C::FontBigger, "Increase Font Size", "cmd++", "zoom-text-in"),
    e(C::FontSmaller, "Decrease Font Size", "cmd+-", "zoom-text-out"),
    e(C::Templates, "Insert template", "alt+cmd+t", ""),
    e(C::FoldAll, "Fold/Unfold All", "", ""),
    e(C::Preferences, "Preferences", "cmd+,", ""),
    e(C::LiveUpdate, "Update While Typing", "", ""),
    e(C::AutoReload, "Automatic Reload and Preview", "", ""),
    e(C::ReloadPreview, "Reload and Preview", "alt+cmd+r", ""),
    e(C::Preview, "Preview", "cmd+return", "preview"),
    e(C::Render, "Render", "shift+cmd+return", "render"),
    e(C::Print, "3D Print", "cmd+p", "send"),
    e(C::MeasureDistance, "Measure Distance", "", "measure-distance"),
    e(C::MeasureAngle, "Measure Angle", "", "measure-angle"),
    e(C::Section, "Section View", "", "section"),
    e(C::CheckValidity, "Check Validity", "", ""),
    e(C::DisplayAst, "Display AST...", "", ""),
    e(C::DisplayCsg, "Display CSG Tree...", "", ""),
    e(C::DisplayProducts, "Display CSG Products...", "", ""),
    e(C::FlushCaches, "Flush Caches", "", ""),
    e(C::Cancel, "Cancel", "cmd+.", ""),
    e(C::ShowPreview, "Preview", "alt+cmd+1", "preview"),
    e(C::ThrownTogether, "Thrown Together", "alt+cmd+2", "throwntogether"),
    e(C::Edges, "Show Edges", "cmd+1", "show-edges"),
    e(C::Axes, "Show Axes", "cmd+2", "axes"),
    e(C::Grid, "Show Stage", "", "grid"),
    e(C::Scales, "Show Scale Markers", "", "scalemarkers"),
    e(C::Crosshairs, "Show Crosshairs", "cmd+3", "crosshairs"),
    e(C::Top, "Top", "cmd+4", "view-top"),
    e(C::Bottom, "Bottom", "cmd+5", "view-bottom"),
    e(C::Left, "Left", "cmd+6", "view-left"),
    e(C::Right, "Right", "cmd+7", "view-right"),
    e(C::Front, "Front", "cmd+8", "view-front"),
    e(C::Back, "Back", "cmd+9", "view-back"),
    e(C::Diagonal, "Diagonal", "cmd+0", ""),
    e(C::Center, "Center", "shift+cmd+0", ""),
    e(C::ViewAll, "View All", "shift+cmd+v", "zoom-all"),
    e(C::ResetView, "Reset View", "", "reset-view"),
    e(C::ZoomIn, "Zoom In", "cmd+]", "zoom-in"),
    e(C::ZoomOut, "Zoom Out", "cmd+[", "zoom-out"),
    e(C::Perspective, "Perspective", "", "perspective"),
    e(C::Orthogonal, "Orthogonal", "", "orthogonal"),
    e(C::HideEditorToolbar, "Hide Editor toolbar", "", ""),
    e(C::HideViewToolbar, "Hide 3D View toolbar", "", ""),
    e(C::Panel(0), PANELS[0], "", ""),
    e(C::Panel(1), PANELS[1], "", ""),
    e(C::Panel(2), PANELS[2], "", ""),
    e(C::Panel(3), PANELS[3], "", ""),
    e(C::Panel(4), PANELS[4], "", ""),
    e(C::Panel(5), PANELS[5], "", ""),
    e(C::Panel(6), PANELS[6], "", ""),
    e(C::Panel(7), PANELS[7], "", ""),
    e(C::Panel(8), PANELS[8], "", ""),
    e(C::NextWindow, "Next Window", "cmd+k", ""),
    // Command and H hides the program on a Mac.
    e(C::PreviousWindow, "Previous Window", "shift+cmd+k", ""),
    e(C::JumpTo, "Jump To", "cmd+j", ""),
    e(C::Welcome, "Welcome to OpenSCAD", "", ""),
    e(C::Search, "Search Commands...", "shift+cmd+p", "search"),
    e(C::About, "About OpenSCAD", "", ""),
    e(C::Homepage, "OpenSCAD Homepage", "", ""),
    e(C::Documentation, "Documentation", "", ""),
    e(C::OfflineDocumentation, "Offline Documentation", "", ""),
    e(C::CheatSheet, "Cheat Sheet", "", ""),
    e(C::OfflineCheatSheet, "Offline Cheat Sheet", "", ""),
    e(C::LibraryInfo, "Library info", "", ""),
];

/// The keys these have had from the start, which work as well.
const OTHER_KEYS: [(Command, &str); 6] = [
    (C::ReloadPreview, "f4"),
    (C::Preview, "f5"),
    (C::Render, "f6"),
    (C::Print, "f8"),
    (C::ShowPreview, "f9"),
    (C::ThrownTogether, "f12"),
];

/// Entries that are not seen and only listen to those keys.
fn other_keys() -> Vec<Retained<NSMenuItem>> {
    let hidden = |(command, key): &(Command, &str)| {
        let i = item(*command);
        let (key, flags) = shortcut(key);
        i.setKeyEquivalent(&ui::ns(&key));
        i.setKeyEquivalentModifierMask(flags);
        i.setAllowsKeyEquivalentWhenHidden(true);
        i.setHidden(true);
        i
    };
    OTHER_KEYS.iter().map(hidden).collect()
}

/// A command as it is listed in the search.
pub struct Listed {
    pub command: Command,
    pub title: String,
    /// The menus it is in.
    pub place: String,
    pub key: String,
    /// What the original calls it.
    pub original: String,
}

/// The keys of a command as they are written in menus.
fn key_text(key: &str) -> String {
    let (key, flags) = shortcut(key);
    let mut out = String::new();
    for (flag, sign) in [
        (NSEventModifierFlags::Control, '⌃'),
        (NSEventModifierFlags::Option, '⌥'),
        (NSEventModifierFlags::Shift, '⇧'),
        (NSEventModifierFlags::Command, '⌘'),
    ] {
        if flags.contains(flag) {
            out.push(sign);
        }
    }
    for c in key.chars() {
        match c as u32 {
            0x0d => out.push('↩'),
            0x09 => out.push('⇥'),
            f if f == NSUpArrowFunctionKey => out.push('↑'),
            f if f == NSDownArrowFunctionKey => out.push('↓'),
            f if (NSF1FunctionKey..NSF1FunctionKey + 35).contains(&f) => out += &format!("F{}", f - NSF1FunctionKey + 1),
            _ => out.extend(c.to_uppercase()),
        }
    }
    out
}

/// Everything in the menu bar, in its order.
pub fn listed() -> Vec<Listed> {
    fn add(menu: &NSMenu, place: &str, out: &mut Vec<Listed>) {
        for i in menu.itemArray().iter().filter(|i| !i.isHidden()) {
            if let Some(m) = i.submenu() {
                let name = i.title().to_string();
                add(&m, &if place.is_empty() { name } else { format!("{place}, {name}") }, out);
            } else if i.action() == Some(sel!(performCommand:)) {
                let e = &ENTRIES[i.tag() as usize];
                if e.command != C::Search {
                    let (title, key) = (i.title().to_string(), key_text(e.key));
                    out.push(Listed { command: e.command, title, place: place.into(), key, original: e.title.into() });
                }
            }
        }
    }
    let mut out = Vec::new();
    if let Some(bar) = NSApplication::sharedApplication(ui::mtm()).mainMenu() {
        add(&bar, "", &mut out);
    }
    out
}

/// All commands with their titles.
pub fn commands() -> impl Iterator<Item = (Command, String)> {
    ENTRIES.iter().map(|e| (e.command, title(e)))
}

fn entry(command: Command) -> (usize, &'static Entry) {
    let found = ENTRIES.iter().enumerate().find(|e| e.1.command == command);
    found.expect("every command has an entry")
}

define_class!(
    /// Gets the commands of all menus.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADMenuTarget"]
    struct MenuTarget;

    unsafe impl NSObjectProtocol for MenuTarget {}

    impl MenuTarget {
        #[unsafe(method(performCommand:))]
        fn perform_command(&self, item: &NSMenuItem) {
            if let Some(e) = ENTRIES.get(item.tag() as usize) {
                window::perform(e.command);
            }
        }

        #[unsafe(method(validateMenuItem:))]
        fn validate(&self, item: &NSMenuItem) -> bool {
            let entry = ENTRIES.get(item.tag() as usize);
            let (enabled, checked) = entry.map_or((true, false), |e| window::state(e.command));
            item.setState(if checked { NSControlStateValueOn } else { NSControlStateValueOff });
            if entry.is_some_and(|e| e.command == C::Panel(crate::dock::CHAT)) {
                item.setHidden(!enabled);
            }
            enabled
        }
    }
);

thread_local! {
    static TARGET: Retained<MenuTarget> = {
        let t = MenuTarget::alloc(ui::mtm()).set_ivars(());
        unsafe { msg_send![super(t), init] }
    };
    static PYTHON: RefCell<Option<Retained<NSMenuItem>>> = const { RefCell::new(None) };
    static RECENT: RefCell<Option<Retained<NSMenu>>> = const { RefCell::new(None) };
}

fn shortcut(key: &str) -> (String, NSEventModifierFlags) {
    let mut flags = NSEventModifierFlags::empty();
    let mut rest = key;
    while let Some((first, more)) = rest.split_once('+').filter(|(_, more)| !more.is_empty()) {
        flags |= match first {
            "cmd" => NSEventModifierFlags::Command,
            "shift" => NSEventModifierFlags::Shift,
            "alt" => NSEventModifierFlags::Option,
            _ => NSEventModifierFlags::Control,
        };
        rest = more;
    }
    let code = |c: u32| char::from_u32(c).map(String::from).unwrap_or_default();
    let key = match rest {
        "up" => code(NSUpArrowFunctionKey),
        "down" => code(NSDownArrowFunctionKey),
        "tab" => "\t".into(),
        "return" => "\r".into(),
        f if f.len() > 1 && f.starts_with('f') => code(NSF1FunctionKey + f[1..].parse::<u32>().unwrap_or(1) - 1),
        k => k.into(),
    };
    (key, flags)
}

fn title(e: &Entry) -> String {
    // These two are about this program, not about the original.
    if matches!(e.command, C::About | C::Welcome | C::Homepage) { about::own(e.title) } else { tr(e.title) }
}

pub fn item(command: Command) -> Retained<NSMenuItem> {
    let (tag, e) = entry(command);
    let (key, flags) = shortcut(e.key);
    let item = ui::menu_item(&title(e), &key, flags);
    item.setTag(tag as isize);
    // SAFETY: the target takes menu items and is never released.
    unsafe {
        item.setAction(Some(sel!(performCommand:)));
        TARGET.with(|t| item.setTarget(Some(t)));
    }
    item
}

/// An entry for whatever has the keyboard, such as a text field.
fn standard(title: &str, action: objc2::runtime::Sel, key: &str) -> Retained<NSMenuItem> {
    let (key, flags) = shortcut(key);
    let i = ui::menu_item(&tr(title), &key, flags);
    // SAFETY: these are actions that take any sender.
    unsafe { i.setAction(Some(action)) };
    i
}

fn sub(title: &str, items: Vec<Retained<NSMenuItem>>) -> Retained<NSMenuItem> {
    let m = ui::menu(&tr(title));
    items.iter().for_each(|i| m.addItem(i));
    let i = ui::menu_item(&tr(title), "", NSEventModifierFlags::empty());
    i.setSubmenu(Some(&m));
    i
}

fn line() -> Retained<NSMenuItem> {
    NSMenuItem::separatorItem(ui::mtm())
}

fn all(commands: &[Command]) -> Vec<Retained<NSMenuItem>> {
    commands.iter().map(|c| item(*c)).collect()
}

/// A menu of commands for a button, in groups.
pub fn of(groups: &[&[Command]]) -> Retained<NSMenu> {
    let m = ui::menu("");
    for (i, group) in groups.iter().filter(|g| !g.is_empty()).enumerate() {
        if i > 0 {
            m.addItem(&line());
        }
        for c in *group {
            let i = item(*c);
            i.setImage(icon(entry(*c).1.icon).as_deref());
            m.addItem(&i);
        }
    }
    m
}

/// Adds a menu in which one of the names is chosen.
pub fn add_choice(menu: &NSMenu, title: &str, names: &[String], chosen: &str, f: impl Fn(&str) + Clone + 'static) {
    let items = names.iter().map(|n| {
        let i = ui::menu_item(n, "", NSEventModifierFlags::empty());
        i.setState(if n == chosen { NSControlStateValueOn } else { NSControlStateValueOff });
        let (f, name) = (f.clone(), n.clone());
        ui::on_item(&i, move || f(&name));
        i
    });
    menu.addItem(&line());
    menu.addItem(&sub(title, items.collect()));
}

/// Files that were opened, most recent first.
pub fn recent() -> Vec<String> {
    crate::settings::list("recentFileList")
}

pub fn set_recent(files: &[String]) {
    crate::settings::set("recentFileList", &files.join("\n"));
    fill_recent();
}

pub fn add_recent(path: &str) {
    let mut files = recent();
    files.retain(|f| f != path);
    files.insert(0, path.into());
    files.truncate(10);
    set_recent(&files);
}

fn fill_recent() {
    let Some(m) = RECENT.with(|r| r.borrow().clone()) else { return };
    m.removeAllItems();
    for path in recent() {
        let name = path.rsplit('/').next().unwrap_or(&path).to_string();
        let i = ui::menu_item(&name, "", NSEventModifierFlags::empty());
        i.setToolTip(Some(&ui::ns(&path)));
        ui::on_item(&i, move || window::open_file(&path));
        m.addItem(&i);
    }
    m.addItem(&line());
    m.addItem(&item(C::ClearRecent));
}

/// Its menu is there only with the feature.
pub fn show_python() {
    if let Some(i) = PYTHON.with(|p| p.borrow().clone()) {
        i.setHidden(!crate::python::enabled());
    }
}

/// The groups of examples with their files.
pub fn examples() -> Vec<(String, Vec<String>)> {
    let Some(folder) = resources::folder() else { return Vec::new() };
    ["Basics", "Functions", "Advanced", "Parametric", "Old"]
        .iter()
        .map(|group| {
            let entries = std::fs::read_dir(format!("{folder}/examples/{group}")).into_iter().flatten().flatten();
            let mut files: Vec<String> = entries.map(|e| e.path().to_string_lossy().into_owned()).collect();
            files.retain(|f| f.ends_with(".scad"));
            files.sort();
            (group.to_string(), files)
        })
        .filter(|g| !g.1.is_empty())
        .collect()
}

pub fn example_menu() -> Retained<NSMenuItem> {
    let groups = examples().into_iter().map(|(group, files)| {
        let items = files.into_iter().map(|f| {
            let i = ui::menu_item(f.rsplit('/').next().unwrap_or(""), "", NSEventModifierFlags::empty());
            ui::on_item(&i, move || window::open_file(&f));
            i
        });
        sub(&group, items.collect())
    });
    sub("Examples", groups.collect())
}

/// Builds the whole menu bar.
pub fn install(app: &NSApplication) {
    let services = sub("Services", Vec::new());
    app.setServicesMenu(services.submenu().as_deref());
    let mut quit = standard("Quit", sel!(terminate:), "cmd+q");
    quit.setTitle(&ui::ns(&format!("{} {NAME}", tr("Quit"))));
    let own = sub(NAME, vec![
        item(C::About),
        line(),
        item(C::Preferences),
        line(),
        services,
        line(),
        standard(&format!("Hide {NAME}"), sel!(hide:), "cmd+h"),
        standard("Hide Others", sel!(hideOtherApplications:), "alt+cmd+h"),
        standard("Show All", sel!(unhideAllApplications:), ""),
        line(),
        std::mem::replace(&mut quit, line()),
    ]);
    let recent = sub("Recent Files", Vec::new());
    RECENT.with(|r| *r.borrow_mut() = recent.submenu());
    fill_recent();

    let mut exports: Vec<_> = ENTRIES.iter().filter(|e| matches!(e.command, C::Export(_))).map(|e| item(e.command)).collect();
    exports.insert(exports.len() - 1, line());
    let mut file = all(&[C::New, C::Open]);
    file.extend([recent, example_menu(), item(C::Reload), line()]);
    file.extend(all(&[C::NewWindow, C::OpenInWindow, C::Close]));
    file.push(line());
    file.extend(all(&[C::Save, C::SaveAs, C::SaveCopy, C::SaveAll]));
    file.extend([line(), sub("Export", exports)]);
    let python = sub("Python", vec![item(C::PythonRevoke), line(), item(C::PythonSelect), item(C::PythonCreate)]);
    PYTHON.with(|p| *p.borrow_mut() = Some(python.clone()));
    show_python();
    file.extend([python, line(), item(C::LibraryFolder)]);

    let mut edit = vec![
        standard("Undo", sel!(undo:), "cmd+z"),
        standard("Redo", sel!(redo:), "shift+cmd+z"),
        line(),
        standard("Cut", sel!(cut:), "cmd+x"),
        standard("Copy", sel!(copy:), "cmd+c"),
        standard("Paste", sel!(paste:), "cmd+v"),
        standard("Select All", sel!(selectAll:), "cmd+a"),
        line(),
    ];
    for group in [
        &[C::Indent, C::Unindent, C::ToggleComment, C::Comment, C::Uncomment, C::LineUp, C::LineDown, C::TabsToSpaces, C::Templates, C::FoldAll][..],
        &[C::ToggleBookmark, C::NextBookmark, C::PreviousBookmark],
        &[C::NextTab, C::PreviousTab],
        &[C::CopyImage, C::CopyTranslation, C::CopyRotation, C::CopyDistance, C::CopyFov],
        &[C::Find, C::Replace, C::FindNext, C::FindPrevious, C::FindSelection, C::NextError, C::UseSuggestion],
        &[C::FontBigger, C::FontSmaller],
    ] {
        edit.extend(all(group));
        edit.push(line());
    }
    edit.pop();

    let mut design = all(&[C::LiveUpdate, C::AutoReload, C::ReloadPreview, C::Preview, C::Render, C::Print, C::Cancel]);
    design.push(line());
    design.extend(all(&[C::MeasureDistance, C::MeasureAngle, C::CheckValidity]));
    design.push(line());
    design.extend(all(&[C::DisplayAst, C::DisplayCsg, C::DisplayProducts, C::FlushCaches]));

    design.extend(other_keys());

    let mut view = Vec::new();
    for group in [
        &[C::ShowPreview, C::ThrownTogether, C::Edges, C::Grid, C::Axes, C::Scales, C::Crosshairs, C::Section][..],
        &[C::Top, C::Bottom, C::Left, C::Right, C::Front, C::Back, C::Diagonal, C::Center, C::ViewAll, C::ResetView],
        &[C::ZoomIn, C::ZoomOut],
        &[C::Perspective, C::Orthogonal],
        &[C::HideEditorToolbar, C::HideViewToolbar],
    ] {
        view.extend(all(group));
        view.push(line());
    }
    view.push(standard("Full Screen", sel!(toggleFullScreen:), "ctrl+cmd+f"));

    let mut windows = all(&[0, 1, 2, 3, 4, 5, 6, 7, 8].map(C::Panel));
    windows.push(line());
    windows.extend(all(&[C::NextWindow, C::PreviousWindow, C::JumpTo]));
    windows.push(line());
    windows.push(standard("Minimize", sel!(performMiniaturize:), "cmd+m"));
    windows.push(item(C::Welcome));
    let windows = sub("Window", windows);

    let help = sub("Help", all(&[
        C::Search, C::Homepage, C::Documentation, C::OfflineDocumentation, C::CheatSheet, C::OfflineCheatSheet, C::LibraryInfo,
    ]));

    let bar = ui::menu("");
    for m in [&own, &sub("File", file), &sub("Edit", edit), &sub("Design", design), &sub("View", view), &windows, &help] {
        bar.addItem(m);
    }
    app.setMainMenu(Some(&bar));
    app.setWindowsMenu(windows.submenu().as_deref());
    app.setHelpMenu(help.submenu().as_deref());
}

pub fn icon(name: &str) -> Option<Retained<NSImage>> {
    if let Some(image) = look::symbol(name, if name == "close" { 11.0 } else { 14.0 }) {
        return Some(image);
    }
    let path = resources::find(&format!("icons/chokusen/chokusen-{name}.svg"))?;
    let image = NSImage::initWithContentsOfFile(NSImage::alloc(), &ui::ns(&path))?;
    image.setSize(NSSize::new(18.0, 18.0));
    // Drawn in the colour of the text around it.
    image.setTemplate(true);
    Some(image)
}

/// A small button with an icon.
pub fn icon_button(name: &str, tip: &str, f: impl Fn() + 'static) -> Retained<NSButton> {
    let b = ui::button("", f);
    b.setImage(icon(name).as_deref());
    if b.image().is_none() {
        b.setTitle(&ui::ns(&tr(tip)));
    }
    b.setBezelStyle(NSBezelStyle::Toolbar);
    // Symbols are not all equally wide.
    ui::width(&b, 28.0);
    ui::height(&b, 24.0);
    b.setBordered(true);
    b.setShowsBorderOnlyWhileMouseInside(true);
    b.setToolTip(Some(&ui::ns(&tr(tip))));
    b.setAccessibilityLabel(Some(&ui::ns(&tr(tip))));
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts() {
        assert_eq!(shortcut("cmd++"), ("+".into(), NSEventModifierFlags::Command));
        assert_eq!(shortcut("cmd+-"), ("-".into(), NSEventModifierFlags::Command));
        assert_eq!(shortcut("f5"), ("\u{f708}".into(), NSEventModifierFlags::empty()));
        assert_eq!(shortcut(""), ("".into(), NSEventModifierFlags::empty()));
    }

    #[test]
    fn shortcuts_differ() {
        let mut keys: Vec<_> = ENTRIES.iter().map(|e| e.key).filter(|k| !k.is_empty()).collect();
        keys.extend(OTHER_KEYS.iter().map(|k| k.1));
        let all = keys.len();
        keys.sort();
        keys.dedup();
        assert_eq!(keys.len(), all);
    }
}
