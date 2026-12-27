//! The window that offers ways to begin while no design is open.

use crate::i18n::tr;
use crate::menus::Command;
use crate::{float, look, menus, pictures, resources, settings, ui, view3d, window};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{define_class, msg_send, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::RefCell;
use std::path::Path;

/// Examples with something to learn from each.
const LESSONS: [(&str, &str); 8] = [
    ("Basics/CSG", "Combine shapes"),
    ("Basics/linear_extrude", "Extrude an outline"),
    ("Basics/rotate_extrude", "Spin an outline"),
    ("Basics/text_on_cube", "Put text on things"),
    ("Basics/hull", "Wrap shapes in a hull"),
    ("Functions/list_comprehensions", "Repeat with lists"),
    ("Parametric/candleStand", "Make it adjustable"),
    ("Advanced/animation", "Set it in motion"),
];

/// In points.
const CARD: [f64; 2] = [168.0, 105.0];

struct State {
    window: Retained<NSWindow>,
    cards: Vec<(String, Retained<NSButton>)>,
    making: Option<pictures::Making>,
}

thread_local!(static OPEN: RefCell<Option<State>> = const { RefCell::new(None) });

define_class!(
    /// Takes files that are dropped on the window.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADWelcome"]
    #[ivars = ()]
    struct Zone;

    unsafe impl NSObjectProtocol for Zone {}

    unsafe impl NSDraggingDestination for Zone {
        #[unsafe(method(draggingEntered:))]
        fn entered(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            let any = !view3d::dropped_files(&info.draggingPasteboard()).is_empty();
            if any { NSDragOperation::Copy } else { NSDragOperation::empty() }
        }

        #[unsafe(method(performDragOperation:))]
        fn dropped(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            let files = view3d::dropped_files(&info.draggingPasteboard());
            let any = !files.is_empty();
            // The drag is over before the window goes away.
            ui::later(move || open_all(files));
            any
        }
    }
);

/// A picture that can be clicked, with words below.
fn card(path: &str, title: &str, what: &str) -> Retained<NSButton> {
    let p = path.to_string();
    let b = ui::button("", move || {
        let p = p.clone();
        // The window with this button closes.
        ui::later(move || {
            close();
            window::open_file(&p);
        });
    });
    b.setButtonType(NSButtonType::MomentaryChange);
    b.setBordered(false);
    b.setWantsLayer(true);
    if let Some(l) = b.layer() {
        l.setCornerRadius(look::FLOAT_RADIUS);
        l.setMasksToBounds(true);
        l.setBackgroundColor(Some(&NSColor::grayColor().colorWithAlphaComponent(0.16).CGColor()));
    }
    let words = ui::styled(title, &ui::interface_font(0.0, true), Some(&NSColor::labelColor()), None);
    let small = ui::styled(&format!("\n{what}"), &ui::interface_font(-2.0, false), Some(&look::soft()), None);
    words.appendAttributedString(&small);
    b.setAttributedTitle(&words);
    if let Some(cell) = b.cell() {
        cell.setWraps(true);
    }
    b.setImagePosition(NSCellImagePosition::ImageAbove);
    b.setAccessibilityLabel(Some(&ui::ns(&format!("{title}, {what}"))));
    b.setToolTip(Some(&ui::ns(path)));
    ui::width(&b, CARD[0]);
    ui::height(&b, CARD[1] + 46.0);
    set_picture(&b, path);
    b
}

fn set_picture(b: &NSButton, path: &str) {
    let size = NSSize::new(CARD[0], CARD[1]);
    let image = pictures::of(path, look::dark()).unwrap_or_else(|| {
        // A symbol in the middle, as large as a picture.
        let symbol = look::symbol("prefs3DView", 30.0);
        let draw = block2::RcBlock::new(move |all: NSRect| {
            if let Some(s) = &symbol {
                let n = s.size();
                let at = NSPoint::new((all.size.width - n.width) / 2.0, (all.size.height - n.height) / 2.0);
                s.drawInRect_fromRect_operation_fraction(NSRect::new(at, n), NSRect::ZERO, NSCompositingOperation::SourceOver, 0.35);
            }
            objc2::runtime::Bool::YES
        });
        NSImage::imageWithSize_flipped_drawingHandler(size, false, &draw)
    });
    image.setSize(size);
    b.setImage(Some(&image));
}

fn has_shown(design: String) {
    OPEN.with(|o| {
        for (path, b) in o.borrow().iter().flat_map(|s| &s.cards).filter(|c| c.0 == design) {
            set_picture(b, path);
        }
    });
}

/// Something was opened, so it is not needed any more.
pub fn close() {
    if let Some(s) = OPEN.take() {
        s.window.orderOut(None);
        // One of its buttons may be busy yet.
        ui::later(move || drop(s));
    }
}

pub fn show() {
    if let Some(w) = OPEN.with(|o| o.borrow().as_ref().map(|s| s.window.clone())).filter(|w| w.isVisible()) {
        return w.makeKeyAndOrderFront(None);
    }
    let mut cards = Vec::new();
    let mut line = |all: Vec<(String, String, String)>| {
        let row = ui::row(&[]);
        row.setSpacing(12.0);
        for (path, title, what) in all {
            let b = card(&path, &title, &what);
            row.addArrangedSubview(&b);
            cards.push((path, b));
        }
        row
    };
    let name = |p: &str| p.rsplit('/').next().unwrap_or(p).to_string();
    let folder = |p: &str| p.rsplit('/').nth(1).unwrap_or("").to_string();
    let recent = menus::recent().into_iter().filter(|p| Path::new(p).is_file()).take(4);
    let recent: Vec<_> = recent.map(|p| (p.clone(), name(&p), folder(&p))).collect();
    let examples = resources::folder().map_or(String::new(), |f| format!("{f}/examples"));
    let lessons = LESSONS.iter().map(|(file, title)| (format!("{examples}/{file}.scad"), tr(title), format!("{}.scad", name(file))));
    let lessons: Vec<_> = lessons.filter(|l| Path::new(&l.0).is_file()).collect();

    let title = ui::label(&tr("Start a design"));
    title.setFont(Some(&ui::interface_font(11.0, true)));
    let hint = ui::note("Or drop a file here.");
    hint.setTextColor(Some(&look::soft()));
    let new = float::main_button("New Design", 28.0, || ui::later(|| {
        close();
        window::perform(Command::New);
    }));
    new.setKeyEquivalent(&ui::ns("\r"));
    let open = ui::button("Open...", || ui::later(open));
    let first = ui::row(&[&new, &open, &hint, &ui::spacer()]);
    first.setSpacing(10.0);
    let all = ui::column(&[&title, &first]);
    all.setSpacing(10.0);
    ui::inset(&all, 24.0);
    ui::width(&all, 4.0 * CARD[0] + 3.0 * 12.0 + 2.0 * 24.0);
    ui::stretch(&all, &[&first]);
    if !recent.is_empty() {
        all.addArrangedSubview(&ui::heading("Recent Files"));
        all.addArrangedSubview(&line(recent));
    }
    all.addArrangedSubview(&ui::heading("Learn by changing something"));
    for l in lessons.chunks(4) {
        all.addArrangedSubview(&line(l.to_vec()));
    }
    let hide = ui::check("Don't show again", !settings::flag("launcher/showOnStartup"), |on| {
        settings::set_flag("launcher/showOnStartup", !on);
    });
    let more = ui::button("All Examples…", || {});
    let menu = menus::example_menu();
    let at = more.clone();
    ui::on(&more, move || {
        if let Some(m) = menu.submenu() {
            float::open_menu(&m, &at, true);
        }
    });
    let last = ui::row(&[&hide, &ui::spacer(), &more]);
    all.addArrangedSubview(&last);
    ui::stretch(&all, &[&last]);

    let view = Zone::alloc(ui::mtm()).set_ivars(());
    // SAFETY: this is how a view is initialised.
    let view: Retained<Zone> = unsafe { msg_send![super(view), initWithFrame: NSRect::ZERO] };
    // SAFETY: the type is a constant.
    view.registerForDraggedTypes(&NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]));
    view.addSubview(&all);
    ui::fill(&view, &all);
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable | NSWindowStyleMask::Miniaturizable;
    let w = ui::window(&crate::about::own("Welcome to OpenSCAD"), &view, style);
    w.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    w.makeKeyAndOrderFront(None);
    let designs = lessons.into_iter().map(|l| l.0).collect();
    OPEN.set(Some(State { window: w, cards, making: None }));
    let making = pictures::make(designs, look::dark(), look::scheme(look::dark()), has_shown);
    OPEN.with(|o| {
        if let Some(s) = &mut *o.borrow_mut() {
            s.making = Some(making);
        }
    });
}

/// Nothing changes if no file is chosen.
fn open() {
    open_all(ui::open_panel(false, true));
}

fn open_all(files: Vec<String>) {
    if !files.is_empty() {
        close();
    }
    files.iter().for_each(|f| window::open_file(f));
}
