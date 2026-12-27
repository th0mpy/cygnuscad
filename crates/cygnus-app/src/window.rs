//! The main window, and what the commands do in it.

use crate::badge::{self, Badge};
use crate::bar::Bar;
use crate::console::{Console, ErrorLog};
use crate::cube::{self, Cube};
use crate::customizer::{self, Customizer};
use crate::chat::Chat;
use crate::dimension::Dimensions;
use crate::dock::{self, Dock, CHAT};
use crate::document::Document;
use crate::editor;
use crate::float::{self, Tools};
use crate::export::{Outcome, Sheet};
use crate::engine::{Action, Dump, Engine, Extent, Job, Line, Mode, Options, Parsed, Reply, Request, Step, View};
use crate::i18n::tr;
use crate::measure::{self, Part};
use crate::menus::{self, Command, PANELS};
use crate::runs;
use crate::panels::{Animate, ColorList, FontList, Viewport};
use crate::section::{self, Section};
use crate::shown::Source;
use crate::view3d::{self, View3d};
use crate::{assistant, dialogs, look, navigate, notes, pictures, prefs, print, resources, settings, ui, update, welcome};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use cygnus_core::camera::{Camera, Projection};
use cygnus_core::diag::Group;
use cygnus_core::fileutils;
use cygnus_core::format::Format;
use cygnus_geometry::python;
use cygnus_render::scheme::{self, Scheme};
use cygnus_render::{Extras, Mark, Stage};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};

const EDITOR: usize = 0;
const CONSOLE: usize = 1;
const CUSTOMIZER: usize = 2;
const ERRORS: usize = 5;
const FONTS: usize = 6;
const COLORS: usize = 7;
/// The number of the right side of the window.
const RIGHT: usize = 1;
/// Below this height the view has no room for the cube and the tools.
const LOW: f64 = 190.0;
const MOST_ECHOED: usize = 100;

thread_local! {
    static WINDOWS: RefCell<Vec<Rc<Window>>> = const { RefCell::new(Vec::new()) };
    static NEXT: Cell<u64> = const { Cell::new(1) };
    /// Shared by all windows, as in other programs.
    static SEARCH: RefCell<String> = const { RefCell::new(String::new()) };
}

fn all() -> Vec<Rc<Window>> {
    WINDOWS.with(|w| w.borrow().clone())
}

/// The window that commands are for.
pub fn current() -> Option<Rc<Window>> {
    let windows = all();
    let main = NSApplication::sharedApplication(ui::mtm()).mainWindow();
    let found = windows.iter().find(|w| main.as_ref().is_some_and(|m| *m == w.ns));
    found.or(windows.last()).cloned()
}

pub fn count() -> usize {
    WINDOWS.with(|w| w.borrow().len())
}

/// Opens a file in the current window, or in a new one.
pub fn open_file(path: &str) {
    match current() {
        Some(w) => w.open(path),
        None => Window::new().open(path),
    }
}

pub fn perform(command: Command) {
    use Command as C;
    match command {
        C::NewWindow => {
            Window::new();
        }
        C::OpenInWindow => {
            for f in ui::open_panel(false, true) {
                Window::new().open(&f);
            }
        }
        C::ClearRecent => menus::set_recent(&[]),
        C::Preferences => prefs::show(),
        C::LibraryFolder => {
            let folder = fileutils::user_library_path();
            match std::fs::create_dir_all(&folder) {
                Ok(()) => {
                    NSWorkspace::sharedWorkspace().openURL(&ui::to_url(&folder));
                }
                Err(e) => {
                    ui::ask("Error", &format!("{folder}: {e}"), &["OK"], true);
                }
            }
        }
        C::Search => crate::search::toggle(),
        C::Welcome => welcome::show(),
        C::About => crate::about::show(),
        C::LibraryInfo => dialogs::library_info(&current().map_or(String::new(), |w| w.view.gpu_name())),
        C::Homepage => ui::open_url("https://cygnuscad.app/"),
        C::Documentation => ui::open_url("https://www.openscad.org/documentation.html"),
        C::CheatSheet => ui::open_url("https://www.openscad.org/cheatsheet/index.html"),
        C::OfflineDocumentation => update::open_manual("OpenSCAD_User_Manual.html"),
        C::OfflineCheatSheet => update::open_manual("CheatSheet.html"),
        // Without a window there is still a way to start.
        C::New | C::Open if count() == 0 => {
            let w = Window::new();
            if command == C::Open {
                w.perform(command);
            }
        }
        _ => {
            if let Some(w) = current() {
                w.perform(command);
            }
        }
    }
}

/// Whether a command can be used, and whether it is switched on.
pub fn state(command: Command) -> (bool, bool) {
    use Command as C;
    match command {
        C::New | C::Open | C::NewWindow | C::OpenInWindow | C::Preferences | C::LibraryFolder | C::About | C::Search | C::Welcome
        | C::LibraryInfo | C::Homepage | C::Documentation | C::CheatSheet | C::OfflineDocumentation
        | C::OfflineCheatSheet => (true, false),
        C::ClearRecent => (!menus::recent().is_empty(), false),
        _ => current().map_or((false, false), |w| w.state(command)),
    }
}

/// Reads the preferences again, in all windows.
pub fn settings_changed() {
    ui::apply_interface_font();
    crate::input::configure();
    menus::show_python();
    assistant::configure();
    for w in all() {
        w.apply_settings();
    }
}

/// Shows who is connected, in all windows.
pub fn assistants_changed() {
    for w in all() {
        w.show_bars();
    }
}

/// From where the view looks at a side, if a command is about one.
pub fn side(command: Command) -> Option<[f64; 3]> {
    use Command as C;
    Some(match command {
        C::Top => [90.0, 0.0, 0.0],
        C::Bottom => [270.0, 0.0, 0.0],
        C::Left => [0.0, 0.0, 90.0],
        C::Right => [0.0, 0.0, 270.0],
        C::Front => [0.0; 3],
        C::Back => [0.0, 0.0, 180.0],
        C::Diagonal => [35.0, 0.0, -25.0],
        _ => return None,
    })
}

/// Asks about unsaved documents. False if the program should go on.
pub fn close_all() -> bool {
    for w in all() {
        if !w.may_close() {
            return false;
        }
        w.closed();
    }
    true
}

pub fn deliver(id: u64) {
    if let Some(w) = all().into_iter().find(|w| w.id == id) {
        let replies = std::mem::take(&mut *w.replies.lock().unwrap_or_else(|e| e.into_inner()));
        for r in replies {
            w.reply(r);
        }
    }
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADWindowDelegate"]
    #[ivars = Weak<Window>]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSWindowDelegate for Delegate {
        #[unsafe(method(windowShouldClose:))]
        fn should_close(&self, _: &NSWindow) -> bool {
            self.ivars().upgrade().is_none_or(|w| w.may_close())
        }

        #[unsafe(method(windowWillClose:))]
        fn will_close(&self, _: &NSNotification) {
            if let Some(w) = self.ivars().upgrade() {
                w.closed();
                // Not before AppKit is done with it.
                ui::later(move || drop(w));
            }
        }

        /// Undo reaches the editor from everywhere in the window.
        #[unsafe(method_id(windowWillReturnUndoManager:))]
        fn undo_manager(&self, _: &NSWindow) -> Option<Retained<NSUndoManager>> {
            self.ivars().upgrade().and_then(|w| w.doc().code.undoManager())
        }

        #[unsafe(method(windowDidResignKey:))]
        fn resigned(&self, _: &NSNotification) {
            if let Some(w) = self.ivars().upgrade() {
                w.doc().code.hide_tip();
            }
        }
    }
);

define_class!(
    /// Tells which entry of a menu the mouse is on.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADMenuWatcher"]
    #[ivars = Box<dyn Fn(Option<usize>)>]
    struct Watcher;

    unsafe impl NSObjectProtocol for Watcher {}

    unsafe impl NSMenuDelegate for Watcher {
        #[unsafe(method(menu:willHighlightItem:))]
        fn highlight(&self, menu: &NSMenu, item: Option<&NSMenuItem>) {
            (self.ivars())(item.and_then(|i| usize::try_from(menu.indexOfItem(i)).ok()));
        }
    }
);

/// The title bar, what is above the editor and what floats over the view.
struct Bars {
    title: Bar,
    tools: Tools,
    section: Rc<Section>,
    size: Retained<Dimensions>,
    cube: Retained<Cube>,
    tabs: Retained<NSStackView>,
    /// Lets the tabs scroll when there are many.
    strip: Retained<NSScrollView>,
    /// Holds the editor of the document in front.
    holder: Retained<NSView>,
    find: Find,
    badge: Badge,
    /// How to begin, in an empty design.
    hint: Retained<NSStackView>,
}

struct Find {
    view: Retained<NSStackView>,
    kind: Retained<NSPopUpButton>,
    text: Retained<NSTextField>,
    with: Retained<NSTextField>,
    replacing: [Retained<NSButton>; 2],
}

pub struct Window {
    id: u64,
    me: Weak<Window>,
    pub ns: Retained<NSWindow>,
    pub view: Retained<View3d>,
    docs: RefCell<Vec<Rc<Document>>>,
    active: Cell<usize>,
    engine: Engine,
    replies: Arc<Mutex<Vec<Reply>>>,
    bars: Bars,
    dock: Rc<Dock>,
    console: Rc<Console>,
    errors: Rc<ErrorLog>,
    customizer: Rc<Customizer>,
    animate: Rc<Animate>,
    chat: Rc<Chat>,
    after_run: RefCell<Vec<Box<dyn FnOnce(&Window)>>>,
    viewport: Viewport,
    fonts: Rc<FontList>,
    colors: Rc<ColorList>,
    timer: RefCell<Option<Retained<NSTimer>>>,
    /// Values for the customizer are shown after a while without changes.
    delayed: RefCell<Option<Retained<NSTimer>>>,
    /// The document being worked on.
    running: RefCell<Option<Rc<Document>>>,
    /// What to do next, and whether it only follows a change.
    waiting: Cell<Option<(Action, bool)>>,
    /// What runs was started by a change of the text, and when.
    live: Cell<bool>,
    started: Cell<std::time::Instant>,
    /// A control is changing the text, not the user.
    dialing: Cell<bool>,
    /// The next preview shows what a control has changed.
    dialed: Cell<bool>,
    /// The place where reading the design failed.
    broken: Cell<Option<usize>>,
    saved_backup: Cell<Option<std::time::Instant>>,
    /// The design being run has said from where to look.
    aimed: Cell<bool>,
    /// What is being done now.
    waits_for: Cell<Action>,
    /// Warnings and errors of the current run.
    problems: Cell<[usize; 2]>,
    /// The way to show previews.
    mode: Cell<Mode>,
    /// The document in the view.
    displayed: RefCell<Weak<Document>>,
    /// What ran last.
    job: RefCell<Option<Source>>,
    /// The runs whose preview and rendering the engine still has.
    held: Cell<[u64; 2]>,
    last_run: Cell<u64>,
    /// What is in the view is not what the design is now.
    old: Cell<bool>,
    cancelled: Cell<bool>,
    /// The messages of the last run, and the names in the design.
    found: RefCell<Vec<Line>>,
    /// What the design itself has written in the last run, up to a limit.
    echoed: RefCell<Vec<Line>>,
    names: RefCell<[Vec<String>; 3]>,
    compiled: Cell<bool>,
    /// For a distance or an angle.
    measuring: Cell<Option<bool>>,
    parts: RefCell<Vec<Part>>,
    export_folders: RefCell<HashMap<&'static str, String>>,
    /// Runs while the design turns to another side.
    turning: RefCell<Option<Retained<NSTimer>>>,
    /// Shown for a moment in place of the state.
    note: RefCell<Option<(String, String)>>,
    /// Open while the user chooses how to export.
    sheet: RefCell<Option<Rc<Sheet>>>,
    /// What to do with a file that is being exported, other than to say so.
    then: RefCell<Option<Box<dyn FnOnce(&str)>>>,
}

fn schemes() -> Vec<Scheme> {
    scheme::all(resources::folders()).unwrap_or_else(|_| vec![Scheme::default()])
}

pub fn scheme_names() -> Vec<String> {
    let mut all = schemes();
    all.sort_by_key(|s| s.index);
    std::iter::once(look::AUTOMATIC.into()).chain(all.into_iter().map(|s| s.name)).collect()
}

/// The own design, or else a surface with an edge, in the colours of a scheme.
pub fn scheme_picture(name: &str) -> Retained<NSImage> {
    let found = schemes().into_iter().find(|s| s.name == name).unwrap_or_else(|| look::scheme(look::dark()));
    let image = current().and_then(|w| w.view.portrait_in(&found)).and_then(|i| i.to_png().ok());
    let image = image.and_then(|d| NSImage::initWithData(<NSImage as objc2::AnyThread>::alloc(), &NSData::with_bytes(&d)));
    image.unwrap_or_else(|| {
        let [back, stop, front] = [found.background, found.background_stop, found.face].map(ui::of_color);
        let draw = block2::RcBlock::new(move |all: NSRect| {
            if let Some(g) = NSGradient::initWithStartingColor_endingColor(<NSGradient as objc2::AnyThread>::alloc(), &stop, &back) {
                g.drawInRect_angle(all, 90.0);
            }
            front.set();
            let [w, h] = [all.size.width, all.size.height];
            NSBezierPath::fillRect(NSRect::new(NSPoint::new(w * 0.3, h * 0.25), NSSize::new(w * 0.4, h * 0.5)));
            objc2::runtime::Bool::YES
        });
        NSImage::imageWithSize_flipped_drawingHandler(NSSize::new(168.0, 105.0), false, &draw)
    })
}

fn scheme() -> Scheme {
    let name = settings::text("3dview/colorscheme");
    schemes().into_iter().find(|s| s.name == name).unwrap_or_else(|| look::scheme(look::dark()))
}

/// Tells apart what gives a design other colours.
fn look_of(s: &Scheme) -> String {
    format!("{} {:?} {:?}", s.name, s.face, s.background)
}

fn extras() -> Extras {
    Extras {
        pale: false,
        axes: settings::flag("view/showAxes"),
        scales: settings::flag("view/showScaleProportional"),
        close_scales: true,
        edges: settings::flag("view/showEdges"),
        crosshairs: settings::flag("view/showCrosshairs"),
        // The view puts it under the design.
        stage: settings::flag("view/showGrid").then(|| Stage::under(None)),
        around: [0; 4],
        cube: !settings::flag("view/hide3DViewToolbar"),
        cut: None,
    }
}

fn options() -> Options {
    let number = |key: &str| settings::number(key).max(0.0) as usize;
    let summary = [
        ("summary/camera", "camera"),
        ("summary/measurementArea", "area"),
        ("summary/boundingBox", "bounding-box"),
    ];
    Options {
        hard_warnings: settings::flag("advanced/enableHardwarnings"),
        trace_depth: settings::number("advanced/traceDepth") as i32,
        trace_parameters: settings::flag("advanced/enableTraceUsermoduleParameters"),
        check_parameters: settings::flag("advanced/enableParameterCheck"),
        check_ranges: settings::flag("advanced/enableParameterRangeCheck"),
        csg_limit: number("advanced/openCSGLimit"),
        cache: number("advanced/polysetCacheSizeMB") << 20,
        cgal: settings::text("advanced/renderBackend3D").eq_ignore_ascii_case("cgal"),
        features: settings::list("features"),
        scheme: scheme(),
        summary: summary.iter().filter(|s| settings::flag(s.0)).map(|s| s.1).collect(),
    }
}

/// The file extension of a format, and the dimensions it is for.
fn about(format: Format) -> (&'static str, &'static str, u32) {
    match format {
        Format::AsciiStl => ("STL (ascii)", "stl", 3),
        Format::BinaryStl => ("STL (binary)", "stl", 3),
        Format::Obj => ("OBJ", "obj", 3),
        Format::Pov => ("POV", "pov", 3),
        Format::Off => ("OFF", "off", 3),
        Format::Wrl => ("WRL", "wrl", 3),
        Format::ThreeMf => ("3MF", "3mf", 3),
        Format::Dxf => ("DXF", "dxf", 2),
        Format::Svg => ("SVG", "svg", 2),
        Format::Pdf => ("PDF", "pdf", 2),
        Format::Csg => ("CSG", "csg", 0),
        _ => ("PNG", "png", 0),
    }
}

/// Shapes to begin with, and what is written for them.
const SHAPES: [(&str, &str); 4] =
    [("Cube", "cube(10);\n"), ("Sphere", "sphere(10);\n"), ("Cylinder", "cylinder(h = 10, r = 5);\n"), ("Text", "linear_extrude(2) text(\"Hello\");\n")];

/// What stands in an empty design until something is written.
fn begin_hint(insert: impl Fn(&str) + Clone + 'static) -> Retained<NSStackView> {
    let words = ui::note("Type cube(10); or insert a shape:");
    let shapes = ui::row(&[]);
    shapes.setSpacing(6.0);
    for (name, code) in SHAPES {
        let insert = insert.clone();
        let b = ui::button(name, move || insert(code));
        b.setControlSize(NSControlSize::Small);
        shapes.addArrangedSubview(&b);
    }
    let all = ui::column(&[&words, &shapes]);
    all.setSpacing(8.0);
    all.setTranslatesAutoresizingMaskIntoConstraints(false);
    all
}

fn two(v: f64) -> String {
    format!("{:.2}", v + 0.0)
}

fn triple(v: [f64; 3]) -> String {
    let [x, y, z] = v.map(two);
    format!("[ {x}, {y}, {z} ]")
}

/// What to write for a file that is dropped on the editor. Designs are opened.
fn import_command(path: &str) -> Option<String> {
    let extension = path.rsplit('.').next()?.to_lowercase();
    let quoted = path.replace('\\', "\\\\").replace('"', "\\\"");
    match extension.as_str() {
        "stl" | "3mf" | "off" | "obj" | "dxf" | "svg" | "amf" => Some(format!("import(\"{quoted}\");\n")),
        "dat" | "png" => Some(format!("surface(\"{quoted}\");\n")),
        _ => None,
    }
}

impl Find {
    fn new(me: &Weak<Window>) -> Find {
        let call = |f: fn(&Window)| {
            let me = me.clone();
            move || {
                if let Some(w) = me.upgrade() {
                    f(&w);
                }
            }
        };
        let weak = me.clone();
        let kind = ui::choice(&[tr("Find"), tr("Replace")], 0, move |i| {
            if let Some(w) = weak.upgrade() {
                w.show_find(i == 1);
            }
        });
        let weak = me.clone();
        let text = ui::field("", move |t| {
            SEARCH.set(t.clone());
            if let Some(w) = weak.upgrade().filter(|_| !t.is_empty()) {
                w.doc().code.find(&t, true, true);
            }
        });
        // Return goes to the next one.
        ui::on(&text, call(|w| {
            // Leaving the field ends its editing too.
            let return_key = NSApplication::sharedApplication(ui::mtm()).currentEvent();
            if return_key.is_some_and(|e| e.r#type() == NSEventType::KeyDown && matches!(e.keyCode(), 36 | 76)) {
                w.perform(Command::FindNext);
            }
        }));
        let with = ui::field("", |_| {});
        text.setPlaceholderString(Some(&ui::ns(&tr("Search string"))));
        with.setPlaceholderString(Some(&ui::ns(&tr("Replacement string"))));
        let one = ui::button("Replace", call(|w| {
            let find = &w.bars.find;
            w.doc().code.replace_found(&find.text.stringValue().to_string(), &find.with.stringValue().to_string());
        }));
        let every = ui::button("All", call(|w| {
            let find = &w.bars.find;
            w.doc().code.replace_all(&find.text.stringValue().to_string(), &find.with.stringValue().to_string());
        }));
        let previous = ui::button("Previous", call(|w| w.perform(Command::FindPrevious)));
        let next = ui::button("Next", call(|w| w.perform(Command::FindNext)));
        let done = ui::button("Done", call(|w| {
            w.bars.find.view.setHidden(true);
            w.focus_editor();
        }));
        for t in [&text, &with] {
            t.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
        }
        let first = ui::row(&[&kind, &text, &previous, &next, &done]);
        let second = ui::row(&[&with, &one, &every]);
        let view = ui::column(&[&first, &second]);
        view.setSpacing(4.0);
        ui::inset(&view, 8.0);
        ui::stretch(&view, &[&first, &second]);
        view.setHidden(true);
        Find { view, kind, text, with, replacing: [one, every] }
    }
}

impl Window {
    pub fn new() -> Rc<Window> {
        let id = NEXT.with(|n| n.replace(n.get() + 1));
        let replies: Arc<Mutex<Vec<Reply>>> = Arc::default();
        let queue = replies.clone();
        let engine = Engine::new(resources::folder(), move |r| {
            queue.lock().unwrap_or_else(|e| e.into_inner()).push(r);
            // From a timer, since a dialog may wait inside of it.
            DispatchQueue::main().exec_async(move || ui::later(move || deliver(id)));
        });
        let window = Rc::new_cyclic(|me: &Weak<Window>| Self::build(id, me, engine, replies));
        WINDOWS.with(|w| w.borrow_mut().push(window.clone()));
        welcome::close();
        window.dock.start(window.ns.frame().size.width);
        window.add_document(Document::new(window.folders()));
        window.connect();
        window.apply_settings();
        window.ns.makeKeyAndOrderFront(None);
        window.ns.layoutIfNeeded();
        window.dock.restore();
        window.focus_editor();
        window
    }

    fn build(id: u64, me: &Weak<Window>, engine: Engine, replies: Arc<Mutex<Vec<Reply>>>) -> Window {
        let call = |f: fn(&Window)| {
            let me = me.clone();
            move || {
                if let Some(w) = me.upgrade() {
                    f(&w);
                }
            }
        };
        let view = View3d::new(scheme());
        let title = Bar::new(
            call(|w| w.perform(Command::Panel(EDITOR))),
            crate::search::toggle,
            call(Self::offer_exports),
            call(Self::toggle_side),
        );

        let tabs = ui::row(&[]);
        tabs.setSpacing(4.0);
        tabs.setEdgeInsets(NSEdgeInsets { top: 4.0, left: 8.0, bottom: 4.0, right: 8.0 });
        let strip = ui::strip(&tabs);
        let holder = NSView::new(ui::mtm());
        for o in [NSLayoutConstraintOrientation::Horizontal, NSLayoutConstraintOrientation::Vertical] {
            holder.setContentHuggingPriority_forOrientation(1.0, o);
        }
        let find = Find::new(me);
        let left = ui::column(&[&strip, &find.view, &holder]);
        left.setSpacing(0.0);
        ui::stretch(&left, &[&strip, &find.view, &holder]);

        for o in [NSLayoutConstraintOrientation::Horizontal, NSLayoutConstraintOrientation::Vertical] {
            view.setContentHuggingPriority_forOrientation(1.0, o);
            view.setContentCompressionResistancePriority_forOrientation(1.0, o);
        }
        // Holds the view, which can be smaller to keep its shape.
        let frame = NSView::new(ui::mtm());
        view.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        frame.addSubview(&view);
        view.setAccessibilityLabel(Some(&ui::ns(&tr("3D view"))));
        view.setAccessibilityHelp(Some(&ui::ns(&tr("Arrow keys turn the design, with shift they move it, + and − zoom"))));
        let weak = me.clone();
        let badge = Badge::new(move |c| {
            let Some(w) = weak.upgrade() else { return };
            match c {
                badge::Click::Update => w.run(Action::Preview),
                badge::Click::Problems => w.next_problem(),
                badge::Click::Cancel => w.perform(Command::Cancel),
                badge::Click::Log => w.perform(Command::Panel(CONSOLE)),
                badge::Click::Modes => w.offer_modes(),
            }
        });
        let tools = Tools::new(
            call(|w| w.perform(Command::ViewAll)),
            call(Self::offer_measuring),
            call(|w| w.perform(Command::Section)),
            call(Self::offer_looks),
        );
        let section = Section::new(call(Self::show_cut), call(|w| w.open_section(false)));
        let cube = Cube::new();
        let dimensions = Dimensions::new();
        dimensions.setFrame(view.frame());
        dimensions.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable | NSAutoresizingMaskOptions::ViewHeightSizable);
        frame.addSubview(&dimensions);
        for v in [&*badge.view as &NSView, &tools.view, &section.view, &cube] {
            frame.addSubview(v);
        }
        let gap = float::MARGIN;
        for c in [
            badge.view.leadingAnchor().constraintEqualToAnchor_constant(&frame.leadingAnchor(), gap),
            badge.view.topAnchor().constraintEqualToAnchor_constant(&frame.topAnchor(), gap),
            tools.view.centerXAnchor().constraintEqualToAnchor(&frame.centerXAnchor()),
            frame.bottomAnchor().constraintEqualToAnchor_constant(&tools.view.bottomAnchor(), gap),
            section.view.centerXAnchor().constraintEqualToAnchor(&frame.centerXAnchor()),
            tools.view.topAnchor().constraintEqualToAnchor_constant(&section.view.bottomAnchor(), 8.0),
            frame.trailingAnchor().constraintEqualToAnchor(&cube.trailingAnchor()),
            cube.topAnchor().constraintEqualToAnchor(&frame.topAnchor()),
        ] {
            c.setActive(true);
        }
        // Neither may make the window or the view wider.
        for c in [
            section.view.leadingAnchor().constraintGreaterThanOrEqualToAnchor_constant(&frame.leadingAnchor(), 4.0),
            badge.view.trailingAnchor().constraintLessThanOrEqualToAnchor_constant(&cube.leadingAnchor(), 0.0),
        ] {
            c.setPriority(239.0);
            c.setActive(true);
        }
        frame.setPostsFrameChangedNotifications(true);
        // SAFETY: the name is a constant.
        ui::observe(&frame, unsafe { NSViewFrameDidChangeNotification }, sel!(frameDidChange:), call(Self::fit_view));
        frame.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Vertical);

        let jump: Rc<dyn Fn(&str, usize)> = {
            let me = me.clone();
            Rc::new(move |file: &str, line| {
                if let Some(w) = me.upgrade() {
                    w.go_to(file, [line, 1]);
                }
            })
        };
        let console = Console::new(jump.clone());
        let errors = Rc::new(ErrorLog::new(jump));
        let weak = me.clone();
        let customizer = Customizer::new(move |e| {
            let Some(w) = weak.upgrade() else { return false };
            match e {
                customizer::Event::Preview(now) => w.follow_dial(now),
                customizer::Event::Modified => w.show_modified(),
                customizer::Event::Write(f, value) => {
                    w.dialing.set(true);
                    let done = w.doc().code.set_value(&f.name, &f.control, &value);
                    w.dialing.set(false);
                    return done;
                }
            }
            true
        });
        let weak = me.clone();
        let animate = Animate::new(move || weak.upgrade().is_some_and(|w| w.animated()));
        let (weak, fits) = (me.clone(), call(Self::fit_view));
        let viewport = Viewport::new(
            move |i, v| {
                if let Some(w) = weak.upgrade() {
                    w.view.change(|c| {
                        let (mut t, mut r) = (c.translation(), c.rotation());
                        match i {
                            0..3 => t[i] = v,
                            3..6 => r[i - 3] = v,
                            6 => c.distance = v,
                            _ => c.fov = v,
                        }
                        c.set_translation(t);
                        c.set_rotation(r);
                    });
                }
            },
            fits,
        );
        let insert = || {
            let me = me.clone();
            move |t: &str| {
                if let Some(w) = me.upgrade() {
                    w.doc().code.insert(t);
                }
            }
        };
        let (fonts, colors) = (FontList::new(insert()), ColorList::new(insert()));
        let hint = begin_hint(insert());

        let chat = Chat::new(me.clone());
        let panels: Vec<Retained<NSView>> = vec![
            left.into_super(),
            console.view.clone().into_super(),
            customizer.view.clone().into_super(),
            animate.view.clone().into_super(),
            viewport.view.clone().into_super(),
            errors.view.clone().into_super(),
            fonts.view.clone().into_super(),
            colors.view.clone().into_super(),
            chat.view.clone().into_super(),
        ];
        let dock = Dock::new(&frame, panels);
        dock.set_button(CUSTOMIZER, &customizer.menu);

        let screen = NSScreen::mainScreen(ui::mtm()).map_or(NSSize::new(1280.0, 800.0), |s| s.visibleFrame().size);
        let size = NSSize::new((screen.width * 0.95).min(1500.0), (screen.height * 0.9).min(1000.0));
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Miniaturizable
            | NSWindowStyleMask::FullSizeContentView
            | NSWindowStyleMask::Resizable;
        // SAFETY: the window is released with the last reference, not when closed.
        let ns = unsafe {
            let w = NSWindow::initWithContentRect_styleMask_backing_defer(
                NSWindow::alloc(ui::mtm()),
                NSRect::new(NSPoint::ZERO, size),
                style,
                NSBackingStoreType::Buffered,
                false,
            );
            w.setReleasedWhenClosed(false);
            w
        };
        // The design is behind the title bar and the panels, which are one surface.
        ns.setTitlebarAppearsTransparent(true);
        ns.setBackgroundColor(Some(&look::panel()));
        // Tabs of documents are inside the window.
        ns.setTabbingMode(NSWindowTabbingMode::Disallowed);
        ns.setCollectionBehavior(NSWindowCollectionBehavior::FullScreenPrimary);
        // Not the split view itself: that would make a pane of everything that is put on top.
        let content = NSView::new(ui::mtm());
        ui::fill(&content, view.back());
        let above = look::glass();
        for v in [&above as &NSView, &dock.view] {
            v.setTranslatesAutoresizingMaskIntoConstraints(false);
            content.addSubview(v);
            v.leadingAnchor().constraintEqualToAnchor(&content.leadingAnchor()).setActive(true);
            v.trailingAnchor().constraintEqualToAnchor(&content.trailingAnchor()).setActive(true);
        }
        ns.setContentView(Some(&content));
        let free = ns.contentLayoutGuide().and_then(|g| g.downcast::<NSLayoutGuide>().ok()).expect("a window has one");
        for c in [
            above.topAnchor().constraintEqualToAnchor(&content.topAnchor()),
            above.bottomAnchor().constraintEqualToAnchor(&free.topAnchor()),
            dock.view.topAnchor().constraintEqualToAnchor(&free.topAnchor()),
            dock.view.bottomAnchor().constraintEqualToAnchor(&content.bottomAnchor()),
        ] {
            c.setActive(true);
        }
        title.put_into(&ns);
        ns.setMinSize(NSSize::new(500.0, 300.0));
        // The tab key follows what is on the screen.
        ns.setAutorecalculatesKeyViewLoop(true);
        ns.center();
        if count() == 0 {
            ns.setFrameAutosaveName(&ui::ns("MainWindow"));
        } else {
            let near = current().map(|w| w.ns.frame());
            if let Some(f) = near {
                ns.setFrame_display(NSRect::new(NSPoint::new(f.origin.x + 24.0, f.origin.y - 24.0), f.size), false);
            }
        }
        let delegate = Delegate::alloc(ui::mtm()).set_ivars(me.clone());
        let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
        ns.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
        ui::attach(&ns, sel!(windowShouldClose:), &delegate);

        Window {
            id,
            me: me.clone(),
            ns,
            view,
            docs: RefCell::default(),
            active: Cell::new(0),
            engine,
            replies,
            bars: Bars {
                title, tools, section, size: dimensions, cube, tabs, strip, holder, find, badge, hint,
            },
            dock,
            console,
            errors,
            customizer,
            animate,
            chat,
            after_run: RefCell::default(),
            viewport,
            fonts,
            colors,
            timer: RefCell::default(),
            delayed: RefCell::default(),
            running: RefCell::default(),
            waiting: Cell::new(None),
            live: Cell::new(false),
            started: Cell::new(std::time::Instant::now()),
            dialing: Cell::new(false),
            dialed: Cell::new(false),
            broken: Cell::new(None),
            saved_backup: Cell::new(None),
            aimed: Cell::new(false),
            waits_for: Cell::new(Action::Preview),
            problems: Cell::default(),
            mode: Cell::new(Mode::Preview),
            displayed: RefCell::default(),
            job: RefCell::default(),
            held: Cell::default(),
            last_run: Cell::new(0),
            old: Cell::new(false),
            cancelled: Cell::new(false),
            found: RefCell::default(),
            echoed: RefCell::default(),
            names: RefCell::default(),
            compiled: Cell::new(false),
            measuring: Cell::new(None),
            turning: RefCell::default(),
            note: RefCell::default(),
            parts: RefCell::default(),
            export_folders: RefCell::default(),
            sheet: RefCell::default(),
            then: RefCell::default(),
        }
    }

    /// Everything that needs the finished window.
    fn connect(&self) {
        let me = self.me.clone();
        self.view.on_event(move |e| {
            if let Some(w) = me.upgrade() {
                w.view_event(e);
            }
        });
        let me = self.me.clone();
        let check = move || {
            if let Some(w) = me.upgrade() {
                w.check_files();
            }
        };
        *self.timer.borrow_mut() = Some(ui::timer(0.2, true, check));
        self.view.setPostsFrameChangedNotifications(true);
        let me = self.me.clone();
        // SAFETY: the name is a constant.
        ui::observe(&self.view, unsafe { NSViewFrameDidChangeNotification }, sel!(frameDidChange:), move || {
            let me = me.clone();
            // Not while the views are being laid out.
            ui::later(move || {
                if let Some(w) = me.upgrade() {
                    w.show_bars();
                }
            });
        });
        let me = self.me.clone();
        self.bars.cube.on_event(move |e| {
            let Some(w) = me.upgrade() else { return };
            match e {
                cube::Event::Side(c) => w.perform(c),
                cube::Event::Turn([x, y]) => w.view.change(|c| navigate::turn(c, [y, 0.0, x])),
            }
        });
        // SAFETY: the menu is kept by the button.
        unsafe { self.bars.title.code.setMenu(Some(&self.dock.options(EDITOR))) };
        self.view.set_orthogonal(settings::flag("view/orthogonalProjection"));
        self.open_lists();
        let me = self.me.clone();
        self.dock.on_arranged(move || {
            if let Some(w) = me.upgrade() {
                w.open_lists();
                w.refresh();
                // The room for it may have moved without another size.
                w.view.fit();
            }
        });
        self.camera_moved();
        self.refresh();
    }

    fn folders(&self) -> Vec<String> {
        let mut out = fileutils::default_library_path(resources::folder().as_deref());
        out.retain(|f| std::path::Path::new(f).is_dir());
        out
    }

    pub fn weak(&self) -> Weak<Window> {
        self.me.clone()
    }

    pub fn doc(&self) -> Rc<Document> {
        self.docs.borrow()[self.active.get()].clone()
    }

    pub fn log(&self, group: Group, text: &str) {
        let prefix = match group {
            Group::None => "",
            Group::Error | Group::UiError | Group::ExportError => "ERROR: ",
            _ => "WARNING: ",
        };
        let line = Line { group, text: format!("{prefix}{text}"), message: text.into(), file: String::new(), line: 0 };
        self.console.add(std::slice::from_ref(&line));
        self.errors.add(&[line]);
        // Errors of a design show in its text, but this is about something else.
        if notes::is_error(group) && !self.dock.is_visible(CONSOLE) {
            let me = self.me.clone();
            ui::later(move || {
                if let Some(w) = me.upgrade() {
                    w.dock.show(CONSOLE, true);
                }
            });
        }
    }

    fn apply_settings(&self) {
        for d in self.docs.borrow().iter() {
            d.code.apply_settings();
        }
        self.console.apply_settings();
        self.dock.apply_settings();
        self.view.set_extras(extras());
        self.view.set_scheme(scheme());
        self.recolor();
        self.show_bars();
        self.refresh();
    }

    pub fn view(&self) -> &View3d {
        &self.view
    }

    pub fn step_animation(&self, step: &str) {
        self.animate.perform(step);
    }

    fn show_bars(&self) {
        // Who is connected has to be seen.
        let guests = assistant::names();
        self.bars.title.hide(settings::flag("view/hideEditorToolbar") && guests.is_empty());
        self.bars.title.show_guests(&guests);
        let hidden = settings::flag("view/hide3DViewToolbar");
        self.bars.tools.view.setHidden(hidden);
        // It would cover the tools in a low view.
        let high = self.view.frame().size.height;
        self.bars.cube.setHidden(hidden || (1.0..LOW).contains(&high));
    }

    /// Shows on all buttons what can be done and what is open.
    fn refresh(&self) {
        self.show_badge();
        let text = self.doc().code.contents();
        let something = !text.trim().is_empty();
        self.bars.hint.setHidden(!text.is_empty());
        self.bars.badge.show_log(self.dock.is_visible(CONSOLE));
        self.bars.tools.show(something, self.measuring.get().is_some(), self.can_cut().then(|| self.bars.section.is_open()));
        self.bars.title.show(self.dock.is_visible(EDITOR), self.dock.is_side_open(RIGHT), something && self.is_free());
    }

    // What the buttons offer

    /// Asks how to export, and renders meanwhile if that is needed.
    pub fn offer_exports(&self) {
        if self.sheet.borrow().is_some() {
            return;
        }
        let name = self.doc().name();
        let sheet = Sheet::open(self, name.rsplit_once('.').map_or(&*name, |n| n.0));
        *self.sheet.borrow_mut() = Some(sheet);
        if self.is_rendered() {
            return self.fill_sheet(None);
        }
        self.run_then(Action::Render, |w| w.fill_sheet(None));
        // A design in Python may not be allowed to run.
        if self.running.borrow().is_none() {
            self.close_sheet();
        }
    }

    fn fill_sheet(&self, closed: Option<bool>) {
        let Some(sheet) = self.sheet.borrow().clone() else { return };
        let current = self.is_rendered();
        let d = self.doc();
        let result = d.shown.result.get().filter(|_| current);
        let extent = d.shown.render.borrow().as_ref().and_then(|s| s.extent);
        sheet.show(&Outcome { result, extent, closed, problems: self.count_problems() });
        if closed.is_none() && result.is_some_and(|r| r.dimension == 3) {
            self.engine.send(Request::Inspect);
        }
    }

    fn close_sheet(&self) {
        let sheet = self.sheet.borrow().clone();
        if let Some(s) = sheet {
            s.close();
        }
    }

    pub fn forget_sheet(&self) {
        self.sheet.take();
    }

    /// The user does not want to export any more.
    pub fn stop_rendering(&self) {
        if self.running.borrow().is_some() && (self.waits_for.get() == Action::Render || self.waiting.get().is_some()) {
            self.perform(Command::Cancel);
        }
    }

    /// Goes on after the sheet, where the options have been chosen.
    pub fn export_ready(&self, format: Format) {
        self.export_as(format, false);
    }

    fn offer_modes(&self) {
        use Command as C;
        let menu = menus::of(&[&[C::Preview, C::Render], &[C::ShowPreview, C::ThrownTogether]]);
        // Both of these are named the same in the menu bar, where they are in different places.
        if let Some(i) = menu.itemAtIndex(3) {
            i.setTitle(&ui::ns(&tr("Show as Preview")));
        }
        if let Some(i) = menu.itemAtIndex(4) {
            i.setTitle(&ui::ns(&tr("Show Thrown Together")));
        }
        float::open_menu(&menu, &self.bars.badge.name, false);
    }

    fn offer_measuring(&self) {
        if self.measuring.get().is_some() {
            return self.stop_measuring();
        }
        let menu = menus::of(&[&[Command::MeasureDistance, Command::MeasureAngle]]);
        float::open_menu(&menu, &self.bars.tools.measure, true);
    }

    /// Only what has an inside can be cut open.
    pub fn can_cut(&self) -> bool {
        self.doc().shown.extent().is_some_and(|e| !e.flat)
    }

    fn open_section(&self, open: bool) {
        self.bars.section.open(open && self.can_cut());
        self.show_cut();
        self.refresh();
    }

    /// Where the user has cut the design open.
    pub fn cut(&self) -> Option<cygnus_render::Cut> {
        self.bars.section.cut().filter(|_| self.can_cut())
    }

    fn show_cut(&self) {
        self.view.set_cut(self.cut());
    }

    /// The size on the design itself, while it matters.
    fn show_size(&self, moved: bool) {
        let extent = self.doc().shown.extent();
        let corners = self.view.corners().filter(|_| extent.is_some()).map(|[mut a, mut b]| {
            // Flat shapes are only drawn as if they had a height.
            if extent.is_some_and(|e| e.flat) {
                (a[2], b[2]) = (0.0, 0.0);
            }
            [a, b]
        });
        let (rough, camera) = (extent.is_some_and(|e| !e.exact), self.view.camera());
        let ratio = self.ns.backingScaleFactor().max(1.0);
        if moved {
            self.bars.size.place(corners, rough, &camera, ratio);
        } else {
            self.bars.size.show(corners, rough, &camera, ratio);
        }
    }

    fn offer_looks(&self) {
        use Command as C;
        let menu = menus::of(&[&[C::Grid, C::Axes, C::Scales, C::Edges, C::Crosshairs], &[C::Perspective, C::Orthogonal]]);
        menus::add_choice(&menu, "Color Scheme", &scheme_names(), &settings::text("3dview/colorscheme"), |name| {
            settings::set("3dview/colorscheme", name);
            settings_changed();
        });
        // Each scheme with a picture of what it would look like.
        let last = menu.numberOfItems() - 1;
        for i in menu.itemAtIndex(last).and_then(|i| i.submenu()).iter().flat_map(|m| m.itemArray()) {
            let picture = scheme_picture(&i.title().to_string());
            picture.setSize(NSSize::new(64.0, 40.0));
            i.setImage(Some(&picture));
        }
        float::open_menu(&menu, &self.bars.tools.looks, true);
    }

    /// Opens or closes the right side, which holds the parameters if nothing else.
    fn toggle_side(&self) {
        if !self.dock.toggle_side(RIGHT) {
            self.dock.show(CUSTOMIZER, !self.dock.is_visible(CUSTOMIZER));
        }
        self.open_lists();
        self.refresh();
    }

    /// Says something for a moment where the state is.
    fn say(&self, what: &str, more: &str) {
        let note = Some((what.to_string(), more.to_string()));
        *self.note.borrow_mut() = note.clone();
        self.show_badge();
        let me = self.me.clone();
        ui::after(4.0, move || {
            if let Some(w) = me.upgrade().filter(|w| *w.note.borrow() == note) {
                w.note.take();
                w.show_badge();
            }
        });
    }

    /// The parameters are there if the design has any.
    fn offer_parameters(&self) {
        let any = !self.doc().parameters.borrow().fields.is_empty();
        self.dock.offer(CUSTOMIZER, any);
    }

    fn focus_editor(&self) {
        self.ns.makeFirstResponder(Some(&self.doc().code));
    }

    // Documents

    fn add_document(&self, d: Rc<Document>) {
        let (me, doc) = (self.me.clone(), Rc::downgrade(&d));
        d.code.on_event(move |e| {
            if let Some((w, d)) = me.upgrade().zip(doc.upgrade()) {
                w.editor_event(&d, e);
            }
        });
        self.docs.borrow_mut().push(d);
        self.activate(self.docs.borrow().len() - 1);
    }

    fn activate(&self, i: usize) {
        self.active.set(i);
        let d = self.doc();
        self.display(&d);
        for v in self.bars.holder.subviews().iter() {
            v.removeFromSuperview();
        }
        ui::fill(&self.bars.holder, &d.scroll);
        let hint = &self.bars.hint;
        self.bars.holder.addSubview(hint);
        hint.leadingAnchor().constraintEqualToAnchor_constant(&self.bars.holder.leadingAnchor(), 52.0).setActive(true);
        hint.topAnchor().constraintEqualToAnchor_constant(&self.bars.holder.topAnchor(), 36.0).setActive(true);
        hint.trailingAnchor().constraintLessThanOrEqualToAnchor(&self.bars.holder.trailingAnchor()).setActive(true);
        self.customizer.show(d.parameters.clone());
        self.offer_parameters();
        self.ns.makeFirstResponder(Some(&d.code));
        self.show_tabs();
        self.refresh();
        let current = d.shown.now().is_some_and(|s| self.is_current(&s));
        if !current && self.last_run.get() > 0 && self.is_live(&d) {
            self.preview_soon(0.0, true);
        } else {
            self.recolor();
        }
    }

    /// Puts what is known of a design into the view, seen as it was before.
    fn display(&self, d: &Rc<Document>) {
        let last = self.displayed.replace(Rc::downgrade(d)).upgrade();
        if last.as_ref().is_some_and(|l| Rc::ptr_eq(l, d)) {
            return;
        }
        self.stop_measuring();
        self.dialed.set(false);
        self.bars.size.fade(0.0);
        let other = last.is_some();
        if let Some(l) = last {
            *l.camera.borrow_mut() = Some(self.view.camera());
            l.shown.cut.set(self.bars.section.cut());
        }
        let scene = d.shown.scene.borrow().clone();
        let something = scene.corners().is_some();
        self.view.set_scene(scene, false);
        if let Some(c) = d.camera.take() {
            let projection = self.view.camera().projection;
            self.view.set_camera(&Camera { projection, ..c });
        } else if other && !something {
            // Not from where the other design was looked at.
            let projection = self.view.camera().projection;
            self.view.set_camera(&Camera { projection, ..Camera::default() });
        }
        self.bars.section.set_corners(self.view.corners());
        self.bars.section.resume(d.shown.cut.get());
        self.show_cut();
        self.view.set_pale(false);
        if something && !d.framed.replace(true) {
            self.view.view_all();
        }
    }

    /// Whether the engine still has what a design shows, to do more with it.
    fn is_held(&self, d: &Document, mode: Mode) -> bool {
        let run = d.shown.source(mode).borrow().as_ref().map(|s| s.run);
        run == Some(self.held.get()[(mode == Mode::Rendered) as usize])
    }

    /// Shows the design in other colours, if those have changed.
    fn recolor(&self) {
        let (d, scheme) = (self.doc(), scheme());
        let Some(mode) = d.shown.mode.get().filter(|_| *d.shown.look.borrow() != look_of(&scheme)) else { return };
        if self.is_held(&d, mode) {
            self.engine.send(Request::Show(mode, scheme));
        } else if self.is_live(&d) {
            self.preview_soon(0.0, true);
        }
    }

    fn show_modified(&self) {
        if self.doc().check_modified() {
            self.show_tabs();
        }
        self.refresh();
    }

    /// The tabs, and the title of the window.
    fn show_tabs(&self) {
        let doc = self.doc();
        self.ns.setTitle(&ui::ns(&doc.name()));
        self.ns.setDocumentEdited(doc.is_modified());
        let state = match (doc.is_lesson(), doc.is_modified()) {
            (true, false) => tr("Example"),
            (true, true) => tr("Copy of an example, not saved"),
            (false, true) => tr("Edited"),
            _ => String::new(),
        };
        self.ns.setSubtitle(&ui::ns(&state));
        let path = doc.path();
        self.ns.setRepresentedURL((!path.is_empty() && !doc.is_lesson()).then(|| ui::to_url(&path)).as_deref());
        for v in self.bars.tabs.arrangedSubviews().iter() {
            v.removeFromSuperview();
        }
        let docs = self.docs.borrow().clone();
        self.bars.strip.setHidden(docs.len() < 2);
        for (i, d) in docs.iter().enumerate() {
            let me = self.me.clone();
            let call = move |f: fn(&Window, usize)| {
                let me = me.clone();
                move || {
                    if let Some(w) = me.upgrade().filter(|w| i < w.docs.borrow().len()) {
                        f(&w, i);
                    }
                }
            };
            let title = format!("{}{}", if d.is_modified() { "• " } else { "" }, d.name());
            let tab = ui::button(&title, call(Self::activate));
            let font = if i == self.active.get() { NSFont::boldSystemFontOfSize(11.0) } else { NSFont::systemFontOfSize(11.0) };
            tab.setFont(Some(&font));
            tab.setContentTintColor(Some(&look::name(i == self.active.get())));
            // The others give way first, down to a few letters.
            tab.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
            let firm = if i == self.active.get() { 900.0 } else { 200.0 };
            tab.setContentCompressionResistancePriority_forOrientation(firm, NSLayoutConstraintOrientation::Horizontal);
            tab.widthAnchor().constraintGreaterThanOrEqualToConstant(tab.fittingSize().width.min(64.0)).setActive(true);
            tab.setBezelStyle(NSBezelStyle::Toolbar);
            tab.setToolTip(Some(&ui::ns(&if d.is_lesson() { tr("Example") } else { d.path() })));
            let menu = ui::menu("");
            let saved = !d.path().is_empty() && !d.is_lesson();
            ui::add_item(&menu, &tr("Copy file name"), saved, call(|w, i| ui::copy(&w.docs.borrow()[i].name())));
            ui::add_item(&menu, &tr("Copy full path"), saved, call(|w, i| ui::copy(&w.docs.borrow()[i].path())));
            ui::add_item(&menu, &tr("Open Folder"), saved, call(|w, i| {
                let urls = NSArray::from_retained_slice(&[ui::to_url(&w.docs.borrow()[i].path())]);
                NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
            }));
            ui::add_item(&menu, &tr("Close Tab"), true, call(|w, i| w.close_tab(i)));
            // SAFETY: the menu is kept by the button.
            unsafe { tab.setMenu(Some(&menu)) };
            let close = menus::icon_button("close", "Close Tab", call(|w, i| w.close_tab(i)));
            self.bars.tabs.addArrangedSubview(&tab);
            self.bars.tabs.addArrangedSubview(&close);
        }
        self.bars.tabs.addArrangedSubview(&ui::spacer());
        self.reveal_tab();
    }

    /// Scrolls to the tab in front, once all of them have their places.
    fn reveal_tab(&self) {
        let me = self.me.clone();
        ui::later(move || {
            let Some(w) = me.upgrade() else { return };
            w.bars.strip.layoutSubtreeIfNeeded();
            // Each tab is followed by its button.
            let views = w.bars.tabs.arrangedSubviews();
            let at = w.active.get() * 2;
            if at + 1 < views.len() {
                for v in [views.objectAtIndex(at + 1), views.objectAtIndex(at)] {
                    v.scrollRectToVisible(v.bounds());
                }
            }
        });
    }

    /// For the start window and its recent files.
    fn keep_picture(&self) {
        let Some(d) = Some(self.doc()).filter(|d| !d.path().is_empty() && !d.is_modified()) else { return };
        if let Some(i) = Some(()).filter(|_| !d.is_lesson()).and_then(|_| self.view.portrait()) {
            pictures::keep(&d.path(), look::dark(), &i);
        }
    }

    pub fn open(&self, path: &str) {
        let path = &fileutils::absolute(path);
        let known = self.docs.borrow().iter().position(|d| d.path() == *path);
        if let Some(i) = known {
            return self.activate(i);
        }
        let reuse = self.docs.borrow().iter().position(|d| d.is_untouched());
        let d = match reuse {
            Some(i) => self.docs.borrow()[i].clone(),
            None => Document::new(self.folders()),
        };
        if let Err(e) = d.read(path) {
            self.log(Group::Error, &format!("Failed to open file {path}: {e}"));
            ui::ask("Error", &format!("{} {path}\n{e}", tr("Failed to open file")), &["OK"], true);
            return;
        }
        match reuse {
            Some(i) => self.activate(i),
            None => self.add_document(d),
        }
        if !resources::is_ours(path) {
            menus::add_recent(path);
        }
        self.run(Action::Preview);
    }

    /// Goes to a place in a file, which may be the current one.
    fn go_to(&self, file: &str, place: [usize; 2]) {
        self.dock.show(EDITOR, true);
        if !file.is_empty() && file != self.doc().path() {
            if !std::path::Path::new(file).is_file() {
                return;
            }
            self.open(file);
        }
        self.doc().code.go_to(place);
    }

    fn save(&self, d: &Document, ask: bool, copy: bool) -> bool {
        let old = d.path();
        let lesson = d.is_lesson();
        let path = if old.is_empty() || ask || lesson {
            let name = format!("{}/{}", self.document_folder(&old), d.name());
            let Some(mut path) = ui::save_panel(&tr("Save File"), &name) else { return false };
            if !path.rsplit('/').next().unwrap_or("").contains('.') {
                path += ".scad";
                if std::path::Path::new(&path).exists() {
                    let question = format!("{path} {}", tr("already exists.\nDo you want to replace it?"));
                    if ui::ask("Application", &question, &["Cancel", "Replace"], true) == 0 {
                        return false;
                    }
                }
            }
            path
        } else {
            old.clone()
        };
        let result = if copy { std::fs::write(&path, d.code.contents()) } else { d.write(&path) };
        if let Err(e) = result {
            self.log(Group::Error, &format!("Failed to open file for writing: {path}: {e}"));
            ui::ask("Error", &format!("{} {path}\n{e}", tr("Failed to open file for writing")), &["OK"], true);
            return false;
        }
        self.log(Group::None, &format!("Saved design '{path}'."));
        if lesson {
            match d.bring_files(&old, &fileutils::parent(&path)) {
                Ok(names) if names.is_empty() => {}
                Ok(names) => self.log(Group::None, &format!("Copied what the design reads: {}", names.join(", "))),
                Err(e) => self.log(Group::Error, &format!("Failed to copy what the design reads: {e}")),
            }
        }
        if !copy {
            menus::add_recent(&path);
            // Its folder decides where other files are found.
            if old != path {
                d.watch(vec![path]);
                if settings::flag("design/autoReload") {
                    self.run(Action::Preview);
                }
            }
        }
        self.show_tabs();
        self.refresh();
        self.keep_picture();
        true
    }

    fn document_folder(&self, path: &str) -> String {
        if path.is_empty() || resources::is_ours(path) {
            format!("{}/Documents", std::env::var("HOME").unwrap_or_default())
        } else {
            fileutils::parent(path)
        }
    }

    fn close_tab(&self, i: usize) {
        let d = self.docs.borrow()[i].clone();
        if self.docs.borrow().len() == 1 {
            return self.ns.performClose(None);
        }
        if d.is_modified() {
            self.activate(i);
            let buttons = ["Save", "Cancel", "Don't Save"];
            match ui::ask("The document has been modified.", "Do you want to save your changes?", &buttons, true) {
                0 if self.save(&d, false, false) => {}
                2 => {}
                _ => return,
            }
        }
        d.code.hide_tip();
        d.remove_backup();
        self.docs.borrow_mut().remove(i);
        let active = self.active.get();
        let last = self.docs.borrow().len() - 1;
        self.activate(if active > i { active - 1 } else { active.min(last) });
    }

    fn may_close(&self) -> bool {
        let docs = self.docs.borrow().clone();
        let modified: Vec<_> = docs.iter().filter(|d| d.is_modified()).collect();
        let buttons = ["Save", "Cancel", "Don't Save"];
        let answer = match modified.len() {
            0 => return true,
            1 => ui::ask("The document has been modified.", "Do you want to save your changes?", &buttons, true),
            _ => ui::ask("Some tabs have unsaved changes.", "Do you want to save all your changes?", &buttons, true),
        };
        match answer {
            0 => modified.iter().all(|d| self.save(d, false, false)),
            2 => true,
            _ => false,
        }
    }

    fn closed(&self) {
        self.keep_picture();
        self.engine.cancel();
        for t in [self.timer.take(), self.delayed.take()].into_iter().flatten() {
            t.invalidate();
        }
        self.animate.pause();
        self.dock.remember();
        self.dock.close_windows();
        for d in self.docs.borrow().iter() {
            d.code.hide_tip();
            d.remove_backup();
        }
        WINDOWS.with(|w| w.borrow_mut().retain(|w| w.id != self.id));
    }

    fn reload(&self) {
        let d = self.doc();
        if d.path().is_empty() {
            return;
        }
        if d.is_modified() {
            let text = "The document has been modified.\nDo you really want to reload the file?";
            if ui::ask("Application", text, &["Yes", "No"], true) != 0 {
                return;
            }
        }
        self.read_again(&d);
        self.run(Action::Preview);
    }

    fn read_again(&self, d: &Document) {
        if let Err(e) = d.read(&d.path()) {
            self.log(Group::Error, &format!("Failed to open file {}: {e}", d.path()));
        }
        self.customizer.show(self.doc().parameters.clone());
        self.show_tabs();
        self.refresh();
    }

    /// Previews again when a file has changed.
    fn check_files(&self) {
        if !settings::flag("design/autoReload") || self.running.borrow().is_some() {
            return;
        }
        let d = self.doc();
        let changed = d.changed_files();
        if changed.is_empty() {
            return;
        }
        if changed.contains(&d.path()) && d.differs_on_disk() {
            if d.is_modified() {
                let text = "The document has been modified.\nDo you really want to reload the file?";
                if ui::ask("Application", text, &["Yes", "No"], true) != 0 {
                    return;
                }
            }
            self.read_again(&d);
        }
        if settings::flag("advanced/autoReloadRaise") {
            self.ns.makeKeyAndOrderFront(None);
        }
        self.run(Action::Preview);
    }

    fn editor_event(&self, d: &Rc<Document>, e: editor::Event) {
        match e {
            editor::Event::Changed => {
                if d.check_modified() {
                    self.show_tabs();
                }
                self.follow_text(d);
                self.refresh();
            }
            editor::Event::Moved => {}
            editor::Event::Tuned => self.run(Action::Preview),
            editor::Event::Files(files) => self.dropped(files),
            editor::Event::Open(path) => self.open(&path),
        }
    }

    fn dropped(&self, files: Vec<String>) {
        for f in files {
            match import_command(&f) {
                Some(command) => self.doc().code.insert(&command),
                None => self.open(&f),
            }
        }
    }

    // Running designs

    /// Nothing is being done that something else would have to wait for.
    fn is_free(&self) -> bool {
        self.running.borrow().is_none() || self.waits_for.get() == Action::Preview
    }

    /// Whether previews of this design follow what is typed.
    fn is_live(&self, d: &Document) -> bool {
        // A program in Python could do anything, half written as it is.
        settings::flag("design/live") && !d.slow.get() && !python::is_python(&d.path())
    }

    /// Shows a change after a moment without another one.
    fn follow_text(&self, d: &Rc<Document>) {
        if !self.dialing.get() && Rc::ptr_eq(d, &self.doc()) && self.is_live(d) {
            self.preview_soon(0.4, true);
        }
    }

    /// Shows the design while a control moves, as often as there is time for.
    fn follow_dial(&self, now: bool) {
        self.dialed.set(true);
        self.show_size(false);
        self.bars.size.fade(2.0);
        let cost = self.doc().cost.get();
        if cost < 0.25 {
            self.run_as(Action::Preview, true);
        } else {
            self.preview_soon(if now { 0.0 } else if cost < 1.0 { 0.3 } else { 1.0 }, true);
        }
    }

    /// Starts now, or as soon as what is running ends.
    pub fn run(&self, action: Action) {
        self.run_as(action, false);
    }

    fn run_as(&self, action: Action, live: bool) {
        if let Some(t) = self.delayed.take() {
            t.invalidate();
        }
        if self.running.borrow().is_some() {
            // Rendering takes in all that a preview does.
            if self.waiting.get().is_none_or(|w| w.0 != Action::Render) {
                self.waiting.set(Some((action, live)));
            }
            // Nobody waits for a design that has changed.
            if self.live.get() && self.started.get().elapsed().as_secs_f64() > 1.0 {
                self.engine.cancel();
            }
            return;
        }
        let d = self.doc();
        // The question can stay open while other things go on.
        let python = python::is_python(&d.path()).then(|| crate::python::may_run(&d)).unwrap_or(false);
        if self.running.borrow().is_some() || !Rc::ptr_eq(&d, &self.doc()) {
            return;
        }
        if settings::flag("advanced/consoleAutoClear") {
            self.console.clear();
        }
        self.errors.clear();
        self.stop_measuring();
        self.live.set(live);
        self.started.set(std::time::Instant::now());
        self.broken.set(None);
        self.problems.set([0; 2]);
        self.found.borrow_mut().clear();
        self.echoed.borrow_mut().clear();
        d.code.show_error(None);
        self.console.begin(action == Action::Render, live, &d.name());
        self.log(Group::None, " ");
        let backups = format!("{}/OpenSCAD/backups", self.document_folder(""));
        // Not many times in a second while a control moves.
        let recent = live && self.saved_backup.get().is_some_and(|t| t.elapsed().as_secs_f64() < 5.0);
        let saved = if recent { Ok(None) } else { d.save_backup(&backups) };
        if !recent {
            self.saved_backup.set(Some(std::time::Instant::now()));
        }
        match saved {
            Ok(Some(path)) => self.log(Group::None, &format!("Saved backup file: {path}")),
            Ok(None) => {}
            Err(e) => self.log(Group::UiWarning, &format!("Failed to create backup file: {e}")),
        }
        *self.running.borrow_mut() = Some(d.clone());
        self.cancelled.set(false);
        self.bars.badge.progress.setDoubleValue(0.0);
        self.show_progress(false);
        let me = self.me.clone();
        ui::after(0.5, move || {
            if let Some(w) = me.upgrade().filter(|w| w.running.borrow().is_some()) {
                w.show_progress(true);
            }
        });
        let values = d.parameters.borrow().values();
        self.last_run.set(self.last_run.get() + 1);
        self.waits_for.set(action);
        self.aimed.set(false);
        if action == Action::Render {
            // The engine forgets the last one.
            self.held.set([self.held.get()[0], 0]);
        }
        *self.job.borrow_mut() = Some(Source {
            run: self.last_run.get(),
            doc: Rc::downgrade(&d),
            text: d.code.contents(),
            values: values.clone(),
            extent: None,
            seconds: None,
        });
        self.engine.send(Request::Run(Box::new(Job {
            action,
            mode: self.mode.get(),
            source: d.code.contents(),
            path: d.path(),
            time: self.animate.time(),
            camera: self.view.camera(),
            values,
            python: python.then(|| settings::text("python/virtual-env")),
            options: options(),
        })));
        self.refresh();
    }

    fn show_progress(&self, on: bool) {
        self.bars.badge.progress.setHidden(!on);
        self.show_badge();
    }

    /// Whether the active design is still what it was then.
    fn is_current(&self, s: &Source) -> bool {
        let d = self.doc();
        let same = s.doc.upgrade().is_some_and(|x| Rc::ptr_eq(&x, &d));
        same && s.text == d.code.contents() && s.values == d.parameters.borrow().values()
    }

    fn count_problems(&self) -> usize {
        notes::count(&self.found.borrow())
    }

    /// Says in the view what it shows.
    fn show_badge(&self) {
        let current = self.doc();
        let source = current.shown.now();
        let working = !self.bars.badge.progress.isHidden();
        let counts = !working && settings::flag("3dview/showWarningsIn3dView");
        // It is on its way already.
        let follows = self.is_live(&current) && (self.delayed.borrow().is_some() || self.running.borrow().is_some());
        let live = settings::flag("design/live");
        let old = source.as_ref().is_some_and(|s| !self.is_current(s));
        self.show_age(old && (!follows || working));
        let state = badge::State {
            mode: current.shown.mode.get().filter(|_| source.is_some()),
            extent: source.as_ref().and_then(|s| s.extent),
            seconds: source.as_ref().and_then(|s| s.seconds),
            stale: !follows && old,
            paused: (live && current.slow.get()).then(|| current.cost.get()),
            working: working.then(|| self.waits_for.get() == Action::Render),
            problems: if counts && !current.code.contents().trim().is_empty() { current.shown.told.get() } else { 0 },
            fresh: !follows && source.is_none() && !current.code.contents().trim().is_empty(),
            empty: current.code.contents().trim().is_empty(),
            note: self.note.borrow().clone().or(self.measuring.get().map(|angle| {
                let what = if angle { "Measure Angle" } else { "Measure Distance" };
                (tr(what), tr("click two corners or edges, Esc to stop"))
            })),
        };
        self.bars.badge.show(&state);
        let (name, detail) = state.text();
        let value = if detail.is_empty() { name } else { format!("{name}, {detail}") };
        // SAFETY: text is a valid value.
        unsafe { self.view.setAccessibilityValue(Some(&ui::ns(&value))) };
    }

    /// Draws what is out of date paler. While somebody types only after a moment, as half a word
    /// is no design.
    fn show_age(&self, old: bool) {
        self.old.set(old);
        if !old {
            self.view.set_pale(false);
        } else if !self.view.is_pale() {
            let me = self.me.clone();
            ui::after(if self.live.get() { 1.0 } else { 0.1 }, move || {
                if let Some(w) = me.upgrade().filter(|w| w.old.get()) {
                    w.view.set_pale(true);
                }
            });
        }
    }

    /// Goes to a problem in the text, or else to the list of all of them.
    fn next_problem(&self) {
        if self.doc().code.next_note() {
            self.dock.show(EDITOR, true);
        } else {
            self.dock.show(ERRORS, true);
            self.errors.go_to_next();
        }
    }

    /// Runs the design and then goes on with `f`.
    fn run_then(&self, action: Action, f: impl FnOnce(&Window) + 'static) {
        self.after_run.borrow_mut().push(Box::new(f));
        self.run(action);
        // The user may not have let it run.
        if self.running.borrow().is_none() {
            self.after_run.borrow_mut().clear();
        }
    }

    /// Shows a preview and then goes on with `f`.
    pub fn preview_then(&self, f: impl FnOnce(&Window) + 'static) {
        self.run_then(Action::Preview, f);
    }

    /// The warnings and errors of the last run.
    pub fn problems(&self) -> [usize; 2] {
        self.problems.get()
    }

    /// The warnings, errors and echoes of the design in front, unless another one ran last.
    pub fn messages(&self) -> Option<Vec<Line>> {
        let job = self.job.borrow().as_ref().and_then(|j| j.doc.upgrade())?;
        let ours = Rc::ptr_eq(&job, &self.doc());
        ours.then(|| self.found.borrow().iter().chain(self.echoed.borrow().iter()).cloned().collect())
    }

    pub fn is_running(&self) -> bool {
        self.running.borrow().is_some()
    }

    /// Whether the view shows the design in front as it is now.
    pub fn is_up_to_date(&self) -> bool {
        self.doc().shown.now().is_some_and(|s| self.is_current(&s))
    }

    pub fn recent_lines(&self, count: usize) -> String {
        self.console.recent(count)
    }

    fn preview_soon(&self, seconds: f64, live: bool) {
        if let Some(t) = self.delayed.take() {
            t.invalidate();
        }
        let me = self.me.clone();
        *self.delayed.borrow_mut() = Some(ui::timer(seconds, false, move || {
            if let Some(w) = me.upgrade() {
                w.run_as(Action::Preview, live);
            }
        }));
    }

    /// Writes what is wrong below its line, and counts it.
    fn show_problems(&self) {
        let job = self.job.borrow().clone();
        if let Some((j, d)) = job.and_then(|j| j.doc.upgrade().map(|d| (j, d))) {
            d.shown.told.set(self.count_problems());
            // What was typed meanwhile may be on other lines.
            if j.text == d.code.contents() {
                if let Some(at) = self.broken.get() {
                    d.code.show_error(Some(crate::edit::from_byte(&j.text, at)));
                }
                d.code.set_notes(notes::notes(&self.found.borrow(), &d.path(), &j.text, &self.names.borrow()));
            } else {
                d.code.set_notes(Vec::new());
            }
        }
        self.show_badge();
    }

    /// The time of the animation has changed. False if this one is skipped.
    fn animated(&self) -> bool {
        let typing = self.dock.is_visible(CUSTOMIZER) && self.customizer.has_focus();
        let busy = self.running.borrow().is_some();
        if self.animate.is_running() && (busy || typing) {
            return false;
        }
        self.run(Action::Preview);
        true
    }

    fn reply(&self, r: Reply) {
        match r {
            Reply::Lines => {
                let lines = self.engine.take_lines();
                let [mut warnings, mut errors] = self.problems.get();
                warnings += lines.iter().filter(|l| notes::is_warning(l.group)).count();
                errors += lines.iter().filter(|l| notes::is_error(l.group)).count();
                self.problems.set([warnings, errors]);
                self.found.borrow_mut().extend(lines.iter().filter(|l| notes::is_error(l.group) || notes::is_warning(l.group)).cloned());
                {
                    let mut echoed = self.echoed.borrow_mut();
                    let room = MOST_ECHOED.saturating_sub(echoed.len());
                    echoed.extend(lines.iter().filter(|l| l.group == Group::Echo).take(room).cloned());
                }
                self.console.add(&lines);
                self.errors.add(&lines);
            }
            Reply::Progress(p) => {
                self.bars.badge.progress.setDoubleValue(p);
                if let Some(s) = &*self.sheet.borrow() {
                    s.show_progress(p);
                }
            }
            Reply::Inspected(closed) => self.fill_sheet(Some(closed)),
            Reply::Parsed(p) => self.parsed(p),
            Reply::Camera(c) => {
                // The design says itself from where to look.
                let Some(d) = self.running.borrow().clone() else { return };
                d.framed.set(true);
                self.aimed.set(true);
                if Rc::ptr_eq(&d, &self.doc()) {
                    // The user's choice of projection stays.
                    let projection = self.view.camera().projection;
                    self.view.set_camera(&Camera { projection, ..c });
                    self.camera_moved();
                } else {
                    *d.camera.borrow_mut() = Some(c);
                }
            }
            Reply::View(v) => self.receive(v),
            Reply::Rendered(r) => {
                let (info, shape) = r.unzip();
                self.held.set([self.held.get()[0], self.last_run.get()]);
                if let Some(d) = &*self.running.borrow() {
                    d.shown.result.set(info);
                    *d.shown.shape.borrow_mut() = shape;
                }
            }
            Reply::Text(title, text) => dialogs::text_window(&title, &text),
            Reply::Exported(format, path, done) => {
                let then = self.then.take();
                if done {
                    match then {
                        Some(f) => f(&path),
                        None => {
                            self.log(Group::None, &format!("{} export finished: {path}", about(format).0));
                            self.say(&tr("Exported"), path.rsplit('/').next().unwrap_or(""));
                        }
                    }
                } else {
                    // The reason is in the log.
                    self.dock.show(CONSOLE, true);
                }
            }
            Reply::Done { action, files, time } => {
                if let Some(a) = action {
                    self.finished(a, files, time.as_secs_f64());
                }
            }
        }
    }

    /// Keeps what is to be seen of a design, and shows it if that one is in front.
    fn receive(&self, v: View) {
        let rendered = v.mode == Mode::Rendered;
        let owner = if v.fresh {
            self.running.borrow().clone()
        } else {
            self.docs.borrow().iter().find(|d| self.is_held(d, v.mode)).cloned()
        };
        let Some(d) = owner else { return };
        let something = v.scene.corners().is_some();
        let scene = Rc::new(v.scene);
        *d.shown.scene.borrow_mut() = scene.clone();
        *d.shown.look.borrow_mut() = look_of(&scheme());
        *d.shown.traces.borrow_mut() = v.traces;
        d.shown.mode.set(Some(v.mode));
        if let Some(job) = self.job.borrow().clone().filter(|_| v.fresh) {
            let mut held = self.held.get();
            held[rendered as usize] = job.run;
            self.held.set(held);
            *d.shown.source(v.mode).borrow_mut() = Some(Source { extent: v.extent, ..job });
        }
        if !Rc::ptr_eq(&d, &self.doc()) {
            return;
        }
        self.view.set_scene(scene, d.framed.get());
        self.bars.section.set_corners(self.view.corners());
        self.show_cut();
        if v.fresh && something && !self.aimed.get() && !d.framed.replace(true) {
            self.view.view_all();
            let me = self.me.clone();
            ui::later(move || me.upgrade().iter().for_each(|w| w.keep_picture()));
        }
        if self.dialed.replace(false) {
            self.show_size(false);
            self.bars.size.fade(2.0);
        } else if self.bars.size.is_shown() {
            self.show_size(true);
        }
    }

    fn parsed(&self, p: Parsed) {
        let Some(d) = self.running.borrow().clone() else { return };
        self.compiled.set(p.error.is_none());
        if let Some(at) = p.error {
            return self.broken.set(Some(at));
        }
        *self.names.borrow_mut() = p.names.clone();
        // While a control moves, what comes back is older than what it shows.
        let same = self.job.borrow().as_ref().is_some_and(|j| j.text == d.code.contents());
        let first = d.parameters.borrow().fields.is_empty();
        if same || first {
            d.parameters.borrow_mut().fields = p.fields;
            let saved = !d.is_modified();
            d.parameters.borrow_mut().remember(saved);
        }
        if (same || first) && Rc::ptr_eq(&d, &self.doc()) && !self.customizer.has_focus() {
            self.customizer.show(d.parameters.clone());
            self.offer_parameters();
        }
        let kinds = ["Variables", "Modules", "Functions"];
        let wanted = |i: &usize| settings::flag(&format!("editor/autoCompleteInclude{}", kinds[*i]));
        d.code.set_names((0..3).filter(wanted).flat_map(|i| p.names[i].clone()).collect());
        d.code.set_links(p.links.into_iter().map(|l| (l.line, l.columns, l.path)).collect());
    }

    fn finished(&self, action: Action, files: Vec<String>, seconds: f64) {
        let doc = self.running.take();
        if let Some(d) = &doc {
            d.watch(files);
        }
        self.show_progress(false);
        let ran = self.last_run.get();
        let kept = doc.iter().flat_map(|d| [&d.shown.preview, &d.shown.render]);
        let extent = kept.clone().find_map(|k| k.borrow().as_ref().filter(|s| s.run == ran).and_then(|s| s.extent));
        let size = extent.map_or(String::new(), |e| badge::size(&e));
        self.console.end(runs::Done { seconds, size, cancelled: self.cancelled.get() });
        for k in kept {
            if let Some(s) = k.borrow_mut().as_mut().filter(|s| s.run == ran) {
                s.seconds = Some(seconds);
            }
        }
        self.show_badge();
        if self.live.get() && self.count_problems() > 0 {
            // The user may only be half way through a line.
            let me = self.me.clone();
            ui::after(1.0, move || {
                if let Some(w) = me.upgrade().filter(|w| w.last_run.get() == ran && w.delayed.borrow().is_none()) {
                    w.show_problems();
                }
            });
        } else {
            self.show_problems();
        }
        if let Some(d) = doc.as_ref().filter(|_| action == Action::Preview && self.broken.get().is_none()) {
            self.weigh(d, seconds);
        }
        if action == Action::Preview {
            if let Some(n) = self.animate.frame_to_write() {
                self.write_frame(n);
            }
        } else {
            let least = settings::number("advanced/timeThresholdOnRenderCompleteSound");
            if settings::flag("advanced/enableSoundNotification") && seconds >= least {
                play_sound();
            }
        }
        if !self.live.get() {
            self.tell_result(action, extent);
        }
        if let Some(next) = self.waiting.take() {
            self.run_as(next.0, next.1);
        } else {
            for f in self.after_run.take() {
                f(self);
            }
        }
        self.refresh();
    }

    /// For those who cannot see the state change.
    fn tell_result(&self, action: Action, extent: Option<Extent>) {
        let what = tr(if action == Action::Render { "Rendered" } else { "Preview" });
        let size = extent.map(|e| badge::size(&e));
        let problems = match self.count_problems() {
            0 => None,
            1 => Some(tr("1 problem")),
            n => Some(tr("%1 problems").replace("%1", &n.to_string())),
        };
        ui::announce(&[Some(what), size, problems].into_iter().flatten().collect::<Vec<_>>().join(", "));
    }

    /// Decides whether previews of a design are quick enough to follow by themselves.
    fn weigh(&self, d: &Document, seconds: f64) {
        let gave_up = self.live.get() && self.cancelled.get();
        d.cost.set(seconds);
        if seconds > 2.0 || gave_up {
            d.slow.set(true);
        } else if seconds < 1.0 {
            d.slow.set(false);
        }
    }

    fn write_frame(&self, number: i64) {
        let path = format!("{}/frame{number:05}.png", self.document_folder(&self.doc().path()));
        if let Err(e) = self.write_image(&path, None) {
            self.log(Group::Error, &format!("Can't open file \"{path}\" for export image: {e}"));
            self.animate.pause();
        }
    }

    pub fn write_image(&self, path: &str, size: Option<[u32; 2]>) -> Result<(), String> {
        let png = self.view.image(size)?.to_png().map_err(|e| e.to_string())?;
        std::fs::write(path, png).map_err(|e| e.to_string())
    }

    // Exporting

    /// Whether the last rendering is of the design as it is now.
    fn is_rendered(&self) -> bool {
        let d = self.doc();
        let current = d.shown.render.borrow().as_ref().is_some_and(|s| self.is_current(s));
        // What is written to a file is what the engine has.
        current && d.shown.result.get().is_some() && self.is_held(&d, Mode::Rendered)
    }

    /// Goes on with `f` when there is a rendering of the design as it is now.
    fn with_rendering(&self, f: impl FnOnce(&Window) + 'static) {
        if self.is_rendered() { f(self) } else { self.render_then(f) }
    }

    fn render_then(&self, f: impl FnOnce(&Window) + 'static) {
        let doc = Rc::downgrade(&self.doc());
        self.cancelled.set(false);
        let before = self.last_run.get();
        self.run_then(Action::Render, move |w| {
            let Some(at) = doc.upgrade().and_then(|d| w.docs.borrow().iter().position(|x| Rc::ptr_eq(x, &d))) else { return };
            if w.cancelled.get() {
                return;
            }
            if at != w.active.get() {
                w.activate(at);
            }
            // A preview may have followed.
            let d = w.doc();
            let done = d.shown.render.borrow().as_ref().is_some_and(|s| s.run > before);
            if done && d.shown.result.get().is_some() {
                f(w);
            } else {
                let text = if w.count_problems() > 0 {
                    w.doc().code.next_note();
                    "The design has a problem that has to be solved first."
                } else {
                    "The design is empty."
                };
                ui::ask("There is nothing to render", text, &["OK"], true);
            }
        });
    }

    /// Says what is wrong if the last rendering does not fit.
    fn can_export(&self, dimension: u32) -> bool {
        let Some(r) = self.doc().shown.result.get() else { return false };
        let text = match dimension {
            _ if r.empty => "The design is empty.",
            3 if r.dimension != 3 => "This design is flat, and the format is for solids. Use DXF, SVG or PDF, or give it a height with linear_extrude().",
            2 if r.dimension != 2 => "This design is a solid, and the format is for flat designs. Use 3MF or STL, or cut it flat with projection().",
            _ => return true,
        };
        ui::ask("The design cannot be exported like this", text, &["OK"], true);
        false
    }

    fn export(&self, format: Format) {
        if !self.is_free() {
            return;
        }
        match format {
            Format::Png => self.export_now(format),
            // What it is made of is known without rendering.
            Format::Csg if self.compiled.get() && self.job.borrow().as_ref().is_some_and(|j| self.is_current(j)) => {
                self.export_now(format)
            }
            _ => self.with_rendering(move |w| w.export_now(format)),
        }
    }

    fn export_now(&self, format: Format) {
        self.export_as(format, true);
    }

    /// Asks for the options of the format if they have not been chosen, and for the file.
    fn export_as(&self, format: Format, asks: bool) {
        let (name, extension, dimension) = about(format);
        let image = format == Format::Png;
        if !image && format != Format::Csg && (!self.can_export(dimension) || asks && !dialogs::export_options(format)) {
            return;
        }
        let path = self.doc().path();
        let folder = self.export_folders.borrow().get(extension).cloned();
        let folder = folder.unwrap_or_else(|| self.document_folder(&path));
        let file = path.rsplit('/').next().unwrap_or("");
        let stem = if file.is_empty() { "Untitled" } else { file.rsplit_once('.').map_or(file, |f| f.0) };
        let title = if image { tr("Export Image") } else { tr("Export %1 File").replace("%1", name) };
        let Some(target) = ui::save_panel(&title, &format!("{folder}/{stem}.{extension}")) else { return };
        self.export_folders.borrow_mut().insert(extension, fileutils::parent(&target));
        if image {
            return match self.write_image(&target, None) {
                Ok(()) => {
                    self.log(Group::None, &format!("PNG export finished: {target}"));
                    self.say(&tr("Exported"), target.rsplit('/').next().unwrap_or(""));
                }
                Err(e) => self.log(Group::Error, &format!("Can't open file \"{target}\" for export image: {e}")),
            };
        }
        self.export_to(format, target);
    }

    fn export_to(&self, format: Format, path: String) {
        let settings = dialogs::export_settings(format);
        self.engine.send(Request::Export { format, path, title: self.doc().path(), camera: self.view.camera(), settings });
    }

    /// Exports into a file for another program, and calls `then` with it.
    pub fn export_for(&self, format: Format, path: String, then: impl FnOnce(&str) + 'static) {
        *self.then.borrow_mut() = Some(Box::new(then));
        self.export_to(format, path);
    }

    fn print(&self) {
        if self.is_free() {
            self.with_rendering(|w| {
                if w.can_export(3) {
                    print::start(w);
                }
            });
        }
    }

    // The view

    fn camera_moved(&self) {
        let c = self.view.camera();
        self.viewport.show(&c);
        let ratio = self.ns.backingScaleFactor().max(1.0);
        self.viewport.show_size([c.width as f64 / ratio, c.height as f64 / ratio]);
        self.bars.cube.show(&c);
        if self.bars.size.is_shown() {
            self.show_size(true);
        }
    }

    /// Keeps the shape that was asked for, in the middle of the room there is.
    fn fit_view(&self) {
        // SAFETY: only used here.
        let Some(room) = (unsafe { self.view.superview() }).map(|s| s.bounds()) else { return };
        let mut size = room.size;
        if let Some([w, h]) = self.viewport.ratio() {
            size.height = room.size.height.min(room.size.width * h / w);
            size.width = size.height * w / h;
        }
        self.view.set_shaped(size != room.size);
        let at = NSPoint::new((room.size.width - size.width) / 2.0, (room.size.height - size.height) / 2.0);
        self.view.setFrame(NSRect::new(at, size));
        self.bars.size.setFrame(NSRect::new(at, size));
        self.camera_moved();
    }

    fn view_event(&self, e: view3d::Event) {
        match e {
            view3d::Event::Moved => self.camera_moved(),
            view3d::Event::Click(p) => self.measure(p),
            view3d::Event::Menu(p, e) => self.show_objects(p, &e),
            view3d::Event::Hover(p) => {
                if self.measuring.get().is_some() {
                    self.show_marks(self.part_at(p));
                }
            }
            view3d::Event::Files(files) => self.dropped(files),
            view3d::Event::Key('d') => self.perform(Command::MeasureDistance),
            view3d::Event::Key('a') => self.perform(Command::MeasureAngle),
            view3d::Event::Key('\u{1b}') if self.measuring.get().is_some() => self.stop_measuring(),
            view3d::Event::Key('\u{1b}') => self.open_section(false),
            view3d::Event::Key(_) => {}
            // The colours of the design were chosen when it was built.
            view3d::Event::Appearance => {
                let me = self.me.clone();
                ui::later(move || {
                    if let Some(w) = me.upgrade() {
                        w.apply_settings();
                    }
                });
            }
            view3d::Event::Trouble(e) => self.log(Group::Error, &format!("The view cannot be drawn: {e}")),
        }
    }

    fn part_at(&self, pixel: [u32; 2]) -> Option<Part> {
        let sight = self.view.sight(pixel)?;
        let cut = self.bars.section.cut();
        self.doc().shown.shape.borrow().as_ref()?.find(sight, self.view.camera().distance / 300.0, |p| section::is_kept(cut, p))
    }

    fn show_marks(&self, hovered: Option<Part>) {
        let mark = |p: &Part, color| {
            let ends = match *p {
                Part::Point(p) => [p, p],
                Part::Line(a, b) => [a, b],
            };
            Mark { ends, color }
        };
        let mut marks: Vec<Mark> = hovered.iter().map(|p| mark(p, [1.0, 0.6, 0.0, 1.0])).collect();
        marks.extend(self.parts.borrow().iter().map(|p| mark(p, [0.9, 0.0, 0.0, 1.0])));
        self.view.set_marks(marks);
    }

    fn stop_measuring(&self) {
        if self.measuring.take().is_some() {
            self.bars.size.fade(0.5);
        }
        self.parts.borrow_mut().clear();
        self.view.set_marks(Vec::new());
        self.refresh();
    }

    fn start_measuring(&self, angle: bool) {
        let again = self.measuring.get() == Some(angle);
        self.stop_measuring();
        let start = move |w: &Window| {
            if w.can_measure() {
                w.measuring.set(Some(angle));
                w.show_size(false);
                w.refresh();
            }
        };
        if again {
        } else if self.can_measure() {
            start(self);
        } else {
            // Only what is rendered has exact corners.
            self.render_then(start);
        }
    }

    fn can_measure(&self) -> bool {
        let d = self.doc();
        d.shown.mode.get() == Some(Mode::Rendered) && d.shown.shape.borrow().is_some()
    }

    fn measure(&self, pixel: [u32; 2]) {
        let (Some(angle), Some(part)) = (self.measuring.get(), self.part_at(pixel)) else { return };
        self.parts.borrow_mut().push(part);
        self.show_marks(None);
        let parts = self.parts.borrow().clone();
        let lines = match (angle, &parts[..]) {
            (false, [a, b]) => Some(Ok(measure::distance(*a, *b))),
            (true, p) => measure::angle(p).map(|r| r.map(|l| vec![l])),
            _ => None,
        };
        let Some(result) = lines else { return };
        let m = ui::menu("");
        match result {
            Ok(lines) => {
                for (i, (text, copied)) in lines.into_iter().enumerate() {
                    self.log(Group::None, &format!("{}{text}", if i == 0 { "" } else { "  " }));
                    ui::add_item(&m, &text, true, move || ui::copy(&copied));
                }
                ui::add_item(&m, &tr("Click any above to copy its data to the clipboard"), false, || {});
            }
            Err(e) => ui::add_item(&m, e, false, || {}),
        }
        m.popUpMenuPositioningItem_atLocation_inView(None, NSEvent::mouseLocation(), None);
        self.stop_measuring();
    }

    /// The menu of what is under the mouse, with everything it is part of.
    fn show_objects(&self, pixel: [u32; 2], event: &NSEvent) {
        let doc = self.doc();
        let owner = self.view.object_at(pixel);
        let Some(steps) = owner.and_then(|o| doc.shown.traces.borrow().get(o).cloned()) else { return };
        let own = doc.path();
        let libraries = self.folders();
        let title = |s: &Step| {
            let Some(p) = &s.place else { return format!("{} (no source reference)", s.name) };
            let library = libraries.iter().find_map(|l| p.file.strip_prefix(&format!("{}/", l.trim_end_matches('/'))));
            match library {
                Some(l) => format!("{} (library {l}:{})", s.name, p.first[0]),
                None if p.file == own || p.file.is_empty() => format!("{} ({}:{})", s.name, doc.name(), p.first[0]),
                None => {
                    let near = p.file.strip_prefix(&format!("{}/", fileutils::parent(&own))).unwrap_or(&p.file);
                    format!("{} ({near}:{})", s.name, p.first[0])
                }
            }
        };
        let m = ui::menu("");
        for s in &steps {
            let (me, place) = (self.me.clone(), s.place.clone());
            ui::add_item(&m, &title(s), place.is_some(), move || {
                if let Some((w, p)) = me.upgrade().zip(place.clone()) {
                    w.go_to(&p.file, p.first);
                }
            });
        }
        let code = doc.code.clone();
        let show = move |i: Option<usize>| {
            let step = i.and_then(|i| steps.get(i));
            let places = step.into_iter().flat_map(|s| [&s.place, &s.whole]).flatten();
            let places: Vec<_> = places.filter(|p| p.file == own || p.file.is_empty()).map(|p| [p.first, p.last]).collect();
            code.show_places(&places);
        };
        let watcher = Watcher::alloc(ui::mtm()).set_ivars(Box::new(show));
        let watcher: Retained<Watcher> = unsafe { msg_send![super(watcher), init] };
        m.setDelegate(Some(ProtocolObject::from_ref(&*watcher)));
        NSMenu::popUpContextMenu_withEvent_forView(&m, event, &self.view);
        doc.code.show_no_places();
    }

    /// Shows what the design was turned into. The engine may have another one.
    fn dump(&self, what: Dump) {
        let here = self.job.borrow().as_ref().and_then(|j| j.doc.upgrade()).is_some_and(|d| Rc::ptr_eq(&d, &self.doc()));
        if here {
            self.engine.send(Request::Dump(what));
        } else {
            self.run_then(Action::Preview, move |w| w.engine.send(Request::Dump(what)));
        }
    }

    fn set_mode(&self, mode: Mode) {
        self.mode.set(mode);
        if self.is_held(&self.doc(), Mode::Preview) {
            self.engine.send(Request::Show(mode, scheme()));
        } else if self.last_run.get() > 0 {
            self.run(Action::Preview);
        }
        self.stop_measuring();
    }

    // Commands

    fn show_find(&self, replace: bool) {
        self.dock.show(EDITOR, true);
        let find = &self.bars.find;
        find.view.setHidden(false);
        find.kind.selectItemAtIndex(replace as isize);
        find.with.setHidden(!replace);
        find.replacing.iter().for_each(|b| b.setHidden(!replace));
        let selected = self.doc().code.selected_text();
        let text = if selected.is_empty() || selected.contains('\n') { SEARCH.with(|s| s.borrow().clone()) } else { selected };
        find.text.setStringValue(&ui::ns(&text));
        SEARCH.set(text);
        self.ns.makeFirstResponder(Some(&find.text));
    }

    /// Opens lists that are visible, which takes a moment.
    fn open_lists(&self) {
        if self.dock.is_visible(FONTS) {
            self.fonts.open();
        }
        if self.dock.is_visible(COLORS) {
            self.colors.open();
        }
        if self.dock.is_visible(CHAT) {
            self.chat.open();
        }
    }

    /// Moves the keyboard to another panel.
    fn focus_panel(&self, forward: bool) {
        let shown: Vec<usize> = (0..PANELS.len()).filter(|i| self.dock.is_visible(*i)).collect();
        if shown.is_empty() {
            return;
        }
        let at = shown.iter().position(|i| self.dock.has_focus(*i));
        let n = shown.len();
        let next = at.map_or(0, |a| if forward { (a + 1) % n } else { (a + n - 1) % n });
        self.focus(shown[next]);
    }

    fn focus(&self, panel: usize) {
        self.dock.show(panel, true);
        self.open_lists();
        if panel == EDITOR { self.focus_editor() } else { self.dock.focus(panel) }
    }

    fn toggle(&self, key: &str) {
        settings::set_flag(key, !settings::flag(key));
        for w in all() {
            w.view.set_extras(extras());
            w.show_bars();
            w.refresh();
        }
    }

    /// Turns the design in a moment, so that one can see how.
    fn turn(&self, to: [f64; 3]) {
        const SECONDS: f64 = 0.18;
        if let Some(t) = self.turning.take() {
            t.invalidate();
        }
        let to = to.map(|a| a.rem_euclid(360.0));
        if NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() {
            return self.view.change(|c| c.object_rot = to);
        }
        let from = self.view.camera().object_rot;
        // The short way round.
        let way: [f64; 3] = std::array::from_fn(|i| (to[i] - from[i] + 180.0).rem_euclid(360.0) - 180.0);
        let (me, start, last) = (self.me.clone(), std::time::Instant::now(), Cell::new(from));
        *self.turning.borrow_mut() = Some(ui::timer(1.0 / 60.0, true, move || {
            let Some(w) = me.upgrade() else { return };
            let t = (start.elapsed().as_secs_f64() / SECONDS).min(1.0);
            let moved = w.view.camera().object_rot != last.get();
            if !moved {
                let part = 1.0 - (1.0 - t).powi(3);
                let now = if t < 1.0 { std::array::from_fn(|i| (from[i] + way[i] * part).rem_euclid(360.0)) } else { to };
                last.set(now);
                w.view.change(|c| c.object_rot = now);
            }
            // Whoever else moves the camera has the last word.
            if moved || t >= 1.0 {
                if let Some(t) = w.turning.take() {
                    t.invalidate();
                }
            }
        }));
    }

    pub fn perform(&self, command: Command) {
        use Command as C;
        let d = self.doc();
        let code = &d.code;
        let camera = || self.view.camera();
        match command {
            C::New => {
                self.dock.show(EDITOR, true);
                self.add_document(Document::new(self.folders()));
            }
            C::Open => ui::open_panel(false, true).iter().for_each(|f| self.open(f)),
            C::Reload => self.reload(),
            C::Close => {
                // Other windows, such as the preferences, close as usual.
                let key = NSApplication::sharedApplication(ui::mtm()).keyWindow();
                match key.filter(|k| *k != self.ns) {
                    Some(k) => k.performClose(None),
                    None => self.close_tab(self.active.get()),
                }
            }
            C::Save => {
                self.save(&d, false, false);
            }
            C::SaveAs => {
                self.save(&d, true, false);
            }
            C::SaveCopy => {
                self.save(&d, true, true);
            }
            C::SaveAll => {
                let docs = self.docs.borrow().clone();
                docs.iter().filter(|d| d.is_modified()).all(|d| self.save(d, false, false));
            }
            C::PythonRevoke => {
                crate::python::revoke();
                WINDOWS.with(|w| w.borrow().clone()).iter().for_each(|w| w.docs.borrow().iter().for_each(|d| d.trusted.set(None)));
                ui::ask("Trusted Files", "All trusted python files revoked", &["OK"], false);
            }
            C::PythonSelect => crate::python::select_environment(self),
            C::PythonCreate => crate::python::create_environment(self),
            C::Export(f) => self.export(f),
            C::Undo => code.undo(false),
            C::Redo => code.undo(true),
            C::Indent => code.indent(true),
            C::Unindent => code.indent(false),
            C::Comment => code.comment(true),
            C::ToggleComment => code.toggle_comment(),
            C::UseSuggestion => code.use_suggestion(),
            C::Uncomment => code.comment(false),
            C::LineUp => code.move_lines(true),
            C::LineDown => code.move_lines(false),
            C::TabsToSpaces => code.tabs_to_spaces(),
            C::ToggleBookmark => code.toggle_bookmark_here(),
            C::NextBookmark => code.next_bookmark(true),
            C::PreviousBookmark => code.next_bookmark(false),
            C::NextTab | C::PreviousTab => {
                let n = self.docs.borrow().len();
                let step = if command == C::NextTab { 1 } else { n - 1 };
                self.activate((self.active.get() + step) % n);
            }
            C::CopyImage => {
                if let Ok(png) = self.view.image(None).and_then(|i| i.to_png().map_err(|e| e.to_string())) {
                    let board = NSPasteboard::generalPasteboard();
                    board.clearContents();
                    // SAFETY: the type is a constant.
                    board.setData_forType(Some(&NSData::with_bytes(&png)), unsafe { NSPasteboardTypePNG });
                }
            }
            C::CopyTranslation => ui::copy(&triple(camera().translation())),
            C::CopyRotation => ui::copy(&triple(camera().rotation())),
            C::CopyDistance => ui::copy(&two(camera().distance)),
            C::CopyFov => ui::copy(&two(camera().fov)),
            C::Find => self.show_find(false),
            C::Replace => self.show_find(true),
            C::FindNext | C::FindPrevious => {
                let text = SEARCH.with(|s| s.borrow().clone());
                if !text.is_empty() {
                    code.find(&text, command == C::FindNext, false);
                }
            }
            C::FindSelection => {
                let text = code.selected_text();
                if !text.is_empty() {
                    self.bars.find.text.setStringValue(&ui::ns(&text));
                    SEARCH.set(text);
                }
            }
            C::NextError => self.next_problem(),
            C::FontBigger | C::FontSmaller => {
                code.zoom(if command == C::FontBigger { 1.0 } else { -1.0 });
                settings_changed();
            }
            C::Templates => code.offer_templates(),
            C::FoldAll => code.toggle_all_folds(),
            C::LiveUpdate => {
                let on = !settings::flag("design/live");
                settings::set_flag("design/live", on);
                for w in all() {
                    // Another try for those that were slow.
                    w.docs.borrow().iter().for_each(|d| d.slow.set(false));
                    if on {
                        w.follow_text(&w.doc());
                    }
                    w.refresh();
                }
            }
            C::AutoReload => settings::set_flag("design/autoReload", !settings::flag("design/autoReload")),
            C::ReloadPreview => {
                if !d.path().is_empty() && !d.is_modified() {
                    self.read_again(&d);
                }
                self.run(Action::Preview);
            }
            C::Preview => self.run(Action::Preview),
            C::Render => self.run(Action::Render),
            C::Print => self.print(),
            C::MeasureDistance => self.start_measuring(false),
            C::MeasureAngle => self.start_measuring(true),
            C::Section => self.open_section(!self.bars.section.is_open()),
            C::CheckValidity => self.with_rendering(|w| {
                // The answer is there.
                w.dock.show(CONSOLE, true);
                w.engine.send(Request::CheckValidity);
            }),
            C::DisplayAst => self.dump(Dump::Ast),
            C::DisplayCsg => self.dump(Dump::Csg),
            C::DisplayProducts => self.dump(Dump::Products),
            C::FlushCaches => self.engine.send(Request::FlushCaches),
            C::Cancel => {
                self.waiting.set(None);
                self.cancelled.set(true);
                self.engine.cancel();
            }
            C::ShowPreview => self.set_mode(Mode::Preview),
            C::ThrownTogether => self.set_mode(Mode::ThrownTogether),
            C::Edges => self.toggle("view/showEdges"),
            C::Axes => self.toggle("view/showAxes"),
            C::Grid => self.toggle("view/showGrid"),
            C::Scales => self.toggle("view/showScaleProportional"),
            C::Crosshairs => self.toggle("view/showCrosshairs"),
            C::Top | C::Bottom | C::Left | C::Right | C::Front | C::Back | C::Diagonal => {
                if let Some(to) = side(command) {
                    self.turn(to);
                }
            }
            C::Center => self.view.change(|c| c.object_trans = [0.0; 3]),
            C::ViewAll => self.view.view_all(),
            C::ResetView => {
                let projection = camera().projection;
                self.view.set_camera(&Camera { projection, ..Camera::default() });
            }
            C::ZoomIn => self.view.change(|c| navigate::zoom(c, 120.0)),
            C::ZoomOut => self.view.change(|c| navigate::zoom(c, -120.0)),
            C::Perspective | C::Orthogonal => {
                let on = command == C::Orthogonal;
                settings::set_flag("view/orthogonalProjection", on);
                self.view.set_orthogonal(on);
            }
            C::HideEditorToolbar => self.toggle("view/hideEditorToolbar"),
            C::HideViewToolbar => self.toggle("view/hide3DViewToolbar"),
            C::Panel(i) => {
                // One that is behind another comes to the front.
                self.dock.show(i, !self.dock.is_visible(i));
                self.open_lists();
                if i == EDITOR && self.dock.is_visible(EDITOR) {
                    self.focus_editor();
                }
            }
            C::NextWindow => self.focus_panel(true),
            C::PreviousWindow => self.focus_panel(false),
            C::JumpTo => {
                let m = ui::menu("");
                for (i, name) in PANELS.iter().enumerate().filter(|p| self.dock.is_shown(p.0)) {
                    let me = self.me.clone();
                    ui::add_item(&m, &tr(name), true, move || {
                        if let Some(w) = me.upgrade() {
                            w.focus(i);
                        }
                    });
                }
                let f = self.ns.frame();
                let middle = NSPoint::new(f.origin.x + f.size.width / 2.0, f.origin.y + f.size.height / 2.0);
                m.popUpMenuPositioningItem_atLocation_inView(None, middle, None);
            }
            // The others do not need a window.
            _ => {}
        }
        self.refresh();
    }

    fn state(&self, command: Command) -> (bool, bool) {
        use Command as C;
        let d = self.doc();
        let idle = self.running.borrow().is_none();
        let on = |key: &str| (true, settings::flag(key));
        let mode = |m: Mode| (true, d.shown.mode.get().unwrap_or(self.mode.get()) == m);
        match command {
            C::Reload => (!d.path().is_empty(), false),
            C::Save => (d.is_modified() || d.path().is_empty() || d.is_lesson(), false),
            C::Export(_) | C::Print | C::CheckValidity | C::FlushCaches | C::DisplayAst | C::DisplayCsg | C::DisplayProducts => {
                (self.is_free(), false)
            }
            C::Undo => (d.code.can_undo(), false),
            C::Redo => (d.code.can_redo(), false),
            C::NextTab | C::PreviousTab => (self.docs.borrow().len() > 1, false),
            C::AutoReload => on("design/autoReload"),
            C::LiveUpdate => on("design/live"),
            C::MeasureDistance => (self.can_measure() || self.is_free(), self.measuring.get() == Some(false)),
            C::Section => (self.can_cut(), self.bars.section.is_open()),
            C::MeasureAngle => (self.can_measure() || self.is_free(), self.measuring.get() == Some(true)),
            C::Cancel => (!idle, false),
            C::ShowPreview => mode(Mode::Preview),
            C::ThrownTogether => mode(Mode::ThrownTogether),
            C::Edges => on("view/showEdges"),
            C::Axes => on("view/showAxes"),
            C::Grid => on("view/showGrid"),
            C::Scales => on("view/showScaleProportional"),
            C::Crosshairs => on("view/showCrosshairs"),
            C::Perspective => (true, self.view.camera().projection == Projection::Perspective),
            C::Orthogonal => (true, self.view.camera().projection == Projection::Orthogonal),
            C::HideEditorToolbar => on("view/hideEditorToolbar"),
            C::HideViewToolbar => on("view/hide3DViewToolbar"),
            C::Panel(CHAT) => (dock::chat_allowed(), self.dock.is_visible(CHAT)),
            C::Panel(i) => (true, self.dock.is_visible(i)),
            C::UseSuggestion => (d.code.has_suggestion(), false),
            _ => (true, false),
        }
    }
}

pub fn play_sound() {
    let sound = resources::find("sounds/complete.wav").and_then(|p| {
        NSSound::initWithContentsOfFile_byReference(<NSSound as objc2::AnyThread>::alloc(), &ui::ns(&p), true)
    });
    if let Some(s) = sound {
        s.play();
        // It has to live until it has been heard.
        ui::after(5.0, move || drop(s));
    }
}
