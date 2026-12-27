//! Looks for newer releases and gets the manuals.
//!
//! The lists of releases are those of the original OpenSCAD. Its programs would
//! replace this one with another, so nothing is installed: the user hears about
//! a release and can open the page with the downloads.

use crate::i18n::tr;
use crate::print::Call;
use crate::{resources, settings, ui};
use objc2_foundation::NSDate;
use std::path::{Path, PathBuf};
use std::process::Command;

const DAY: f64 = 24.0 * 60.0 * 60.0;

fn now() -> f64 {
    NSDate::now().timeIntervalSince1970()
}

/// The date of the newest release in a list, and its name.
fn newest(list: &str) -> Option<([u32; 3], String)> {
    let value = |part: &str, name: &str| {
        let from = part.find(&format!("{name}=\""))? + name.len() + 2;
        Some(part[from..].split('"').next()?.to_string())
    };
    let one = |part: &str| {
        let version = value(part, "sparkle:version")?;
        let mut numbers = version.split('.').map(|n| n.parse().ok());
        let date = [numbers.next()??, numbers.next()??, numbers.next().unwrap_or(Some(0))?];
        Some((date, value(part, "sparkle:shortVersionString").unwrap_or(version)))
    };
    list.split("<enclosure").skip(1).filter_map(one).max()
}

/// When a check was made last, for people.
pub fn last() -> String {
    let at = settings::number("update/lastCheck");
    if at <= 0.0 {
        return String::new();
    }
    let date = NSDate::dateWithTimeIntervalSince1970(at);
    let style = objc2_foundation::NSDateFormatterStyle::MediumStyle;
    objc2_foundation::NSDateFormatter::localizedStringFromDate_dateStyle_timeStyle(&date, style, style).to_string()
}

/// Asks the server. `done` gets a message if there is nothing new.
pub fn check(done: impl FnOnce(String) + 'static) {
    let which = if settings::flag("update/snapshots") { "-snapshots" } else { "" };
    let call = Call::new(&format!("https://files.openscad.org/appcast{which}.xml"));
    ui::background(move || call.fetch(), move |answer| {
        let list = match answer {
            Ok(a) => String::from_utf8_lossy(&a).into_owned(),
            Err(e) => return done(e),
        };
        settings::set("update/lastCheck", &format!("{:.0}", now()));
        let Some((date, name)) = newest(&list) else {
            return done(tr("The list of releases cannot be read."));
        };
        if date <= cygnus_core::VERSION {
            return done(tr("No newer release was found."));
        }
        done(String::new());
        let text = format!(
            "OpenSCAD {name} has been released. This version in Rust corresponds to {}. \
             The release is the original program, which does not replace this one.",
            cygnus_core::version()
        );
        if ui::ask(&tr("A new release is available"), &text, &["Show Downloads", "Later"], false) == 0 {
            ui::open_url("https://openscad.org/downloads.html");
        }
    });
}

/// Once a day at most, and only if the user wants that.
pub fn check_when_due() {
    if settings::flag("update/automatic") && now() - settings::number("update/lastCheck") > DAY {
        check(|_| {});
    }
}

const MANUAL: &str = "https://files.openscad.org/documentation/manual.zip";

fn manual_folder() -> PathBuf {
    Path::new(&resources::user_folder()).join("docs")
}

/// A page of the manuals, if they are there.
fn page(name: &str) -> Option<String> {
    let own = manual_folder().join(name);
    if own.is_file() { Some(own.to_string_lossy().into_owned()) } else { resources::find(&format!("docs/{name}")) }
}

fn install_manual(call: &Call) -> Result<(), String> {
    let data = call.fetch()?;
    let folder = manual_folder();
    let fail = |e: std::io::Error| format!("{}: {e}", folder.display());
    std::fs::create_dir_all(&folder).map_err(fail)?;
    let archive = folder.join("manual.zip");
    std::fs::write(&archive, data).map_err(fail)?;
    // It leaves out names that would lead out of the folder.
    let unpacked = Command::new("/usr/bin/unzip").args(["-q", "-o"]).arg(&archive).arg("-d").arg(&folder).output();
    _ = std::fs::remove_file(&archive);
    let unpacked = unpacked.map_err(fail)?;
    if unpacked.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&unpacked.stderr).trim().into()) }
}

/// Opens a page of the manuals. Offers to get them first if they are missing.
pub fn open_manual(name: &'static str) {
    if let Some(p) = page(name) {
        ui::open_file(&p);
        return;
    }
    let text = "The manuals are not on this Mac yet. They can be downloaded from files.openscad.org (3 MB).";
    if ui::ask(&tr("Offline Documentation"), &tr(text), &["Download", "Cancel"], false) != 0 {
        return;
    }
    let mut call = Call::new(MANUAL);
    call.seconds = 300;
    ui::background(move || install_manual(&call), move |r| match (r, page(name)) {
        (Ok(()), Some(p)) => ui::open_file(&p),
        (Ok(()), None) => _ = ui::ask("Error", &tr("The page is not part of the manuals."), &["OK"], true),
        (Err(e), _) => _ = ui::ask("Error", &e, &["OK"], true),
    });
}

#[cfg(test)]
mod tests {
    use super::newest;

    #[test]
    fn finds_newest() {
        let item = |v: &str, s: &str| format!("<item><enclosure url=\"x\"\n sparkle:version=\"{v}\"\n sparkle:shortVersionString=\"{s}\"/></item>");
        let list = item("2019.05.10", "2019.05") + &item("2021.01", "2021.01") + &item("bad", "9") + &item("2020.12.31", "b");
        assert_eq!(newest(&list), Some(([2021, 1, 0], "2021.01".into())));
        assert_eq!(newest("<html>"), None);
    }
}
