//! The Cygnus CAD application for macOS.

mod about;
mod ai;
mod assistant;
mod badge;
mod bar;
mod bound;
mod chat;
mod console;
mod cube;
mod customizer;
mod dialogs;
mod dimension;
mod dock;
mod document;
mod edit;
mod editor;
mod engine;
mod export;
mod float;
mod highlight;
mod i18n;
mod input;
mod look;
mod measure;
mod menus;
mod navigate;
mod notes;
mod panels;
mod pictures;
mod prefs;
mod print;
mod python;
mod resources;
mod runs;
mod search;
mod section;
mod settings;
mod shown;
mod swatch;
mod table;
mod theme;
mod ui;
mod update;
mod view3d;
mod welcome;
mod window;

use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::Cell;
use std::path::Path;

define_class!(
    /// Hears about starting, opening files and quitting. Remembers whether
    /// the start is over.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADDelegate"]
    #[ivars = Cell<bool>]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl NSApplicationDelegate for Delegate {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn started(&self, _: &NSNotification) {
            self.ivars().set(true);
            for f in std::env::args().skip(1).filter(|a| Path::new(a).is_file()) {
                window::open_file(&f);
            }
            if window::count() == 0 {
                ui::later(begin);
            }
            ui::apply_interface_font();
            input::configure();
            assistant::configure();
            ui::after(5.0, update::check_when_due);
        }

        #[unsafe(method(application:openURLs:))]
        fn open(&self, _: &NSApplication, urls: &NSArray<NSURL>) {
            for f in urls.iter().filter_map(|u| ui::from_url(&u)) {
                window::open_file(&f);
            }
        }

        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        fn reopen(&self, _: &NSApplication, visible: bool) -> bool {
            if !visible && self.ivars().get() && window::count() == 0 {
                begin();
            }
            true
        }

        #[unsafe(method(applicationShouldTerminate:))]
        fn quit(&self, _: &NSApplication) -> NSApplicationTerminateReply {
            if window::close_all() { NSApplicationTerminateReply::TerminateNow } else { NSApplicationTerminateReply::TerminateCancel }
        }

        #[unsafe(method(applicationSupportsSecureRestorableState:))]
        fn secure(&self, _: &NSApplication) -> bool {
            true
        }
    }
);

/// Nothing was opened, so the user is asked.
fn begin() {
    if window::count() > 0 {
        return;
    }
    if settings::flag("launcher/showOnStartup") {
        welcome::show();
    } else {
        window::Window::new();
    }
}

fn main() {
    settings::take_over();
    if settings::flag("advanced/localization") {
        let languages: Vec<String> = NSLocale::preferredLanguages().iter().map(|l| l.to_string()).collect();
        if let Some(folder) = resources::find("locale") {
            i18n::load(Path::new(&folder), &languages);
        }
    }
    let app = NSApplication::sharedApplication(ui::mtm());
    app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
    let icon = resources::find("icons/cygnus.icns").and_then(|p| NSImage::initWithContentsOfFile(NSImage::alloc(), &ui::ns(&p)));
    if let Some(i) = icon {
        // SAFETY: the image is valid.
        unsafe { app.setApplicationIconImage(Some(&i)) };
    }
    let delegate = Delegate::alloc(ui::mtm()).set_ivars(Cell::new(false));
    let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
    app.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
    menus::install(&app);
    app.run();
}
