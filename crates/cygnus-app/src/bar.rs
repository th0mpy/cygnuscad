//! The title bar of the main window: the code, the export, the right side, and who is connected.

use crate::i18n::tr;
use crate::{assistant, float, look, menus, ui};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;

const NAMES: [&str; 5] = ["code", "search", "export", "side", "guests"];
/// Where the sign for assistants goes: between the free space and the search.
const GUESTS_AT: isize = 2;

define_class!(
    /// Hands the parts to the title bar.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADTitleBar"]
    #[ivars = [Retained<NSToolbarItem>; 5]]
    struct Parts;

    unsafe impl NSObjectProtocol for Parts {}

    unsafe impl NSToolbarDelegate for Parts {
        #[unsafe(method_id(toolbar:itemForItemIdentifier:willBeInsertedIntoToolbar:))]
        fn part(&self, _: &NSToolbar, name: &NSToolbarItemIdentifier, _: bool) -> Option<Retained<NSToolbarItem>> {
            let at = NAMES.iter().position(|n| *n == name.to_string());
            at.map(|i| self.ivars()[i].clone())
        }

        #[unsafe(method_id(toolbarDefaultItemIdentifiers:))]
        fn usual(&self, _: &NSToolbar) -> Retained<NSArray<NSToolbarItemIdentifier>> {
            order()
        }

        #[unsafe(method_id(toolbarAllowedItemIdentifiers:))]
        fn allowed(&self, _: &NSToolbar) -> Retained<NSArray<NSToolbarItemIdentifier>> {
            order().arrayByAddingObject(&ui::ns(NAMES[4]))
        }
    }
);

fn order() -> Retained<NSArray<NSToolbarItemIdentifier>> {
    let [code, search, export, side, _] = NAMES.map(ui::ns);
    // SAFETY: the name is a constant.
    let space = unsafe { NSToolbarFlexibleSpaceItemIdentifier };
    NSArray::from_slice(&[&*code, space, &*search, &*export, &*side])
}

pub struct Bar {
    toolbar: Retained<NSToolbar>,
    pub code: Retained<NSButton>,
    pub export: Retained<NSButton>,
    side: Retained<NSButton>,
    /// Who is connected. Only there while somebody is.
    guests: Retained<NSButton>,
}

impl Bar {
    pub fn new(code: impl Fn() + 'static, search: impl Fn() + 'static, export: impl Fn() + 'static, side: impl Fn() + 'static) -> Bar {
        let code = menus::icon_button("panel-left", "Show or hide the code. Right-click to move it", code);
        let side = menus::icon_button("panel-right", "Show or hide the parameters and what else is on the right", side);
        let export = float::main_button("Export", 26.0, export);
        export.setToolTip(Some(&ui::ns(&tr("Save the design in another format. It is rendered first if needed"))));
        let search = menus::icon_button("search", "Search commands, settings and examples (⇧⌘P)", search);
        // The title bar would draw borders of its own.
        for b in [&code, &search, &side] {
            b.setBordered(false);
        }
        let guests = ui::button("", || {});
        let weak = objc2::rc::Weak::new(&*guests);
        ui::on(&guests, move || {
            if let Some(b) = weak.load() {
                float::open_menu(&assistant::menu(), &b, false);
            }
        });
        guests.setBezelStyle(NSBezelStyle::Toolbar);
        guests.setImage(menus::icon("connected").as_deref());
        guests.setImagePosition(NSCellImagePosition::ImageLeading);
        guests.setContentTintColor(Some(&look::ink()));
        let part = |name: &str, title: &str, view: &NSButton| {
            let i = NSToolbarItem::initWithItemIdentifier(NSToolbarItem::alloc(ui::mtm()), &ui::ns(name));
            i.setLabel(&ui::ns(&tr(title)));
            i.setView(Some(view));
            i.setBordered(false);
            i
        };
        let parts = [part(NAMES[0], "Editor", &code), part(NAMES[1], "Search", &search), part(NAMES[2], "Export", &export), part(NAMES[3], "Customizer", &side), part(NAMES[4], "Assistants", &guests)];
        // In front of the name of the file.
        parts[0].setNavigational(true);
        let parts = Parts::alloc(ui::mtm()).set_ivars(parts);
        // SAFETY: this is how an object is initialised.
        let parts: Retained<Parts> = unsafe { msg_send![super(parts), init] };
        let toolbar = NSToolbar::initWithIdentifier(NSToolbar::alloc(ui::mtm()), &ui::ns("Main"));
        toolbar.setDelegate(Some(ProtocolObject::from_ref(&*parts)));
        ui::attach(&toolbar, sel!(setDelegate:), &parts);
        toolbar.setDisplayMode(NSToolbarDisplayMode::IconOnly);
        toolbar.setAllowsUserCustomization(false);
        Bar { toolbar, code, export, side, guests }
    }

    pub fn put_into(&self, w: &NSWindow) {
        w.setToolbarStyle(NSWindowToolbarStyle::Unified);
        w.setToolbar(Some(&self.toolbar));
        w.setTitlebarSeparatorStyle(NSTitlebarSeparatorStyle::Line);
    }

    /// Which sides are open, and whether something can be exported.
    pub fn show(&self, code: bool, side: bool, ready: bool) {
        look::mark(&self.code, code);
        look::mark(&self.side, side);
        self.export.setEnabled(ready);
        self.export.setAlphaValue(if ready { 1.0 } else { 0.5 });
    }

    /// Shows the names of the assistants that are connected.
    pub fn show_guests(&self, names: &[String]) {
        let at = self.toolbar.items().iter().position(|i| i.itemIdentifier().to_string() == NAMES[4]);
        match (at, names) {
            (Some(i), []) => self.toolbar.removeItemAtIndex(i as isize),
            (_, []) => {}
            (at, names) => {
                let who = names.join(", ");
                self.guests.setTitle(&ui::ns(&who));
                let tip = tr("%1 is connected and can see the design. Click to disconnect").replace("%1", &who);
                self.guests.setToolTip(Some(&ui::ns(&tip)));
                self.guests.setAccessibilityLabel(Some(&ui::ns(&tip)));
                if at.is_none() {
                    self.toolbar.insertItemWithItemIdentifier_atIndex(&ui::ns(NAMES[4]), GUESTS_AT);
                }
            }
        }
    }

    pub fn hide(&self, on: bool) {
        self.toolbar.setVisible(!on);
    }
}
