//! The name of the program, and the window that says what it is.

use crate::i18n::tr;
use crate::{dialogs, look, resources, ui};
use objc2_app_kit::*;
use objc2_foundation::*;

/// What the program is called wherever it speaks of itself. `bundle.sh` has it
/// once more, for the system.
pub const NAME: &str = "Cygnus CAD";
/// Who makes it, written as they like it.
const MAKER: &str = "Chris \"Th0mpy\" Thompson";

/// Words of the program about itself. Translations know them with the original's name.
pub fn own(text: &str) -> String {
    tr(text).replace("OpenSCAD", NAME)
}

/// Opens a text that comes with the program.
fn open_text(title: &str, file: &str) {
    match resources::find(file).and_then(|p| std::fs::read_to_string(p).ok()) {
        Some(text) => dialogs::text_window(title, &text),
        None => {
            ui::ask("Error", &format!("{} {file}", tr("Failed to open file")), &["OK"], true);
        }
    }
}

pub fn show() {
    let icon = NSImageView::new(ui::mtm());
    icon.setImage(NSApplication::sharedApplication(ui::mtm()).applicationIconImage().as_deref());
    icon.setImageScaling(NSImageScaling::ScaleProportionallyUpOrDown);
    icon.setAccessibilityElement(false);
    ui::width(&icon, 96.0);
    ui::height(&icon, 96.0);
    let name = ui::label(NAME);
    name.setFont(Some(&ui::interface_font(9.0, true)));
    let version = ui::label(&tr("Version %1").replace("%1", &cygnus_core::version()));
    version.setTextColor(Some(&look::soft()));
    version.setSelectable(true);
    let maker = ui::label(&tr("By %1").replace("%1", MAKER));
    let from = ui::note("Solid models from code. Based on OpenSCAD by Marius Kintel, Claire Xenia Wolf and many others, and written anew in Rust for the Mac. This is not the official OpenSCAD.");
    let free = ui::note("The source code is under the GNU General Public License, version 3 or later. It comes without any warranty.");
    free.setTextColor(Some(&look::soft()));
    free.setFont(Some(&ui::interface_font(-2.0, false)));
    for t in [&from, &free] {
        t.setAlignment(NSTextAlignment::Center);
        ui::width(t, 320.0);
    }
    let buttons = ui::row(&[
        &ui::button("License", || open_text("License", "License.txt")),
        &ui::button("Credits", || open_text("Credits", "Credits.txt")),
    ]);
    let all = ui::column(&[&icon, &name, &version, &maker, &from, &free, &buttons]);
    all.setAlignment(NSLayoutAttribute::CenterX);
    all.setSpacing(8.0);
    all.setCustomSpacing_afterView(2.0, &name);
    all.setCustomSpacing_afterView(16.0, &maker);
    all.setCustomSpacing_afterView(16.0, &free);
    all.setEdgeInsets(NSEdgeInsets { top: 20.0, left: 32.0, bottom: 24.0, right: 32.0 });
    ui::width(&all, 384.0);
    let w = ui::window(&own("About OpenSCAD"), &all, NSWindowStyleMask::Titled | NSWindowStyleMask::Closable);
    w.setTitleVisibility(NSWindowTitleVisibility::Hidden);
    dialogs::show_one(w);
}
