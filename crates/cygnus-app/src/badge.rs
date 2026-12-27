//! The label in the corner of the view that says what is shown there.

use crate::engine::{Extent, Mode};
use crate::i18n::tr;
use crate::{float, look, menus, ui};
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::*;

/// What there is to say.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// What is in the view, if anything.
    pub mode: Option<Mode>,
    pub extent: Option<Extent>,
    pub seconds: Option<f64>,
    /// The design has changed since.
    pub stale: bool,
    /// Previews do not follow by themselves, as they take this many seconds.
    pub paused: Option<f64>,
    /// Whether a rendering or a preview is on its way.
    pub working: Option<bool>,
    pub problems: usize,
    /// There is a design, but nothing has been shown yet.
    pub fresh: bool,
    /// Nothing has been written yet.
    pub empty: bool,
    /// Something else to say for a moment, in bold and plain words.
    pub note: Option<(String, String)>,
}

/// A number without digits that say nothing.
fn short(v: f64) -> String {
    let digits = if v.abs() >= 1000.0 { 0 } else if v.abs() >= 100.0 { 1 } else { 2 };
    let text = format!("{v:.digits$}");
    if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.').into() } else { text }
}

pub fn size(e: &Extent) -> String {
    let sides = &e.size[..if e.flat { 2 } else { 3 }];
    let text = sides.iter().map(|v| short(*v)).collect::<Vec<_>>().join(" × ");
    // Before parts are cut off for real, only the outer limits are known.
    if e.exact { format!("{text} mm") } else { tr("up to %1 mm").replace("%1", &text) }
}

pub fn time(seconds: f64) -> String {
    match seconds {
        s if s < 0.01 => "< 0.01 s".into(),
        s if s < 10.0 => format!("{s:.2} s"),
        s if s < 60.0 => format!("{s:.0} s"),
        s => format!("{}:{:02} min", s as u64 / 60, s as u64 % 60),
    }
}

/// Bold words after an orange sign. Orange words would be hard to read.
fn signed(sign: &str, text: &str) -> Retained<NSMutableAttributedString> {
    let font = ui::interface_font(0.0, true);
    let all = ui::styled(sign, &font, Some(&NSColor::systemOrangeColor()), None);
    all.appendAttributedString(&ui::styled(text, &font, Some(&NSColor::labelColor()), None));
    all
}

impl State {
    /// The words in front, and the ones after them.
    pub fn text(&self) -> (String, String) {
        if let Some(render) = self.working {
            return (tr(if render { "Rendering…" } else { "Previewing…" }), String::new());
        }
        if let Some(note) = &self.note {
            return note.clone();
        }
        let Some(mode) = self.mode else {
            let name = if self.problems > 0 { "Nothing to show" } else if self.fresh { "Not shown yet" } else { "Empty design" };
            return (tr(name), String::new());
        };
        let name = tr(match mode {
            Mode::Preview => "Preview",
            Mode::ThrownTogether => "Thrown Together",
            Mode::Rendered => "Rendered",
        });
        if self.stale {
            let why = match self.paused {
                Some(s) => tr("updates paused, they take %1").replace("%1", &time(s)),
                None => tr("the design has changed"),
            };
            return (tr("Out of date"), why);
        }
        let Some(extent) = &self.extent else {
            return if self.empty { (tr("Empty design"), String::new()) } else { (name, tr("nothing to show")) };
        };
        let parts = [Some(size(extent)), self.seconds.map(time)];
        (name, parts.into_iter().flatten().collect::<Vec<_>>().join(" · "))
    }
}

/// What a click on one of the parts does.
pub enum Click {
    Update,
    Problems,
    Cancel,
    Log,
    /// The ways to show the design.
    Modes,
}

pub struct Badge {
    pub view: Retained<NSVisualEffectView>,
    pub name: Retained<NSButton>,
    detail: Retained<NSTextField>,
    pub progress: Retained<NSProgressIndicator>,
    cancel: Retained<NSButton>,
    update: Retained<NSButton>,
    problems: Retained<NSButton>,
    log: Retained<NSButton>,
}

impl Badge {
    pub fn new(click: impl Fn(Click) + Clone + 'static) -> Badge {
        let on = |c: fn() -> Click| {
            let click = click.clone();
            move || click(c())
        };
        let view = float::surface();
        let name = ui::button("", on(|| Click::Modes));
        name.setBordered(false);
        name.setToolTip(Some(&ui::ns(&tr("Preview, render, or show it in another way"))));
        let detail = ui::label("");
        detail.setTextColor(Some(&look::soft()));
        detail.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        detail.setContentCompressionResistancePriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
        let progress = NSProgressIndicator::new(ui::mtm());
        progress.setIndeterminate(false);
        progress.setMaxValue(1.0);
        progress.setControlSize(NSControlSize::Small);
        progress.setHidden(true);
        let wide = progress.widthAnchor().constraintEqualToConstant(96.0);
        wide.setPriority(200.0);
        wide.setActive(true);
        progress.widthAnchor().constraintGreaterThanOrEqualToConstant(24.0).setActive(true);
        let cancel = ui::button("Cancel", on(|| Click::Cancel));
        let update = float::main_button("Update", 20.0, on(|| Click::Update));
        update.setToolTip(Some(&ui::ns(&tr("Preview the design as it is now"))));
        let problems = ui::button("", on(|| Click::Problems));
        problems.setToolTip(Some(&ui::ns(&tr("Go to the next problem"))));
        for b in [&cancel, &problems] {
            b.setBezelStyle(NSBezelStyle::Toolbar);
            b.setControlSize(NSControlSize::Small);
        }
        let log = menus::icon_button("log", "Show or hide the console", on(|| Click::Log));
        let row = ui::row(&[&name, &detail, &progress, &cancel, &problems, &update, &log]);
        row.setSpacing(8.0);
        row.setEdgeInsets(NSEdgeInsets { top: 4.0, left: 12.0, bottom: 4.0, right: 4.0 });
        ui::fill(&view, &row);
        Badge { view, name, detail, progress, cancel, update, problems, log }
    }

    /// Whether the log is open.
    pub fn show_log(&self, on: bool) {
        look::mark(&self.log, on);
    }

    pub fn show(&self, s: &State) {
        let (name, detail) = s.text();
        let out = s.stale || s.fresh;
        let title = signed(if s.stale { "● " } else { "" }, &name);
        // There is a menu behind it.
        title.appendAttributedString(&ui::styled(" ⌄", &ui::interface_font(0.0, true), Some(&look::soft()), None));
        self.name.setAttributedTitle(&title);
        self.name.setAccessibilityLabel(Some(&ui::ns(&name)));
        self.detail.setStringValue(&ui::ns(&detail));
        self.detail.setHidden(detail.is_empty());
        self.progress.setHidden(s.working.is_none());
        self.cancel.setHidden(s.working.is_none());
        self.update.setHidden(!out || s.working.is_some());
        float::set_main_title(&self.update, if s.fresh { "Preview" } else { "Update" });
        self.problems.setHidden(s.problems == 0);
        let text = if s.problems == 1 { tr("1 problem") } else { tr("%1 problems").replace("%1", &s.problems.to_string()) };
        // A plain title turns grey when the window is behind others.
        self.problems.setAttributedTitle(&signed("⚠︎ ", &text));
        self.problems.setAccessibilityLabel(Some(&ui::ns(&text)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BOX: Extent = Extent { size: [40.0, 20.125, 5.0], flat: false, exact: true };

    #[test]
    fn says_what_is_shown() {
        let s = State { mode: Some(Mode::Preview), extent: Some(BOX), seconds: Some(0.0234), ..State::default() };
        assert_eq!(s.text(), ("Preview".into(), "40 × 20.12 × 5 mm · 0.02 s".into()));
        assert_eq!(State { stale: true, ..s.clone() }.text().0, "Out of date");
        assert!(State { stale: true, paused: Some(4.0), ..s.clone() }.text().1.ends_with("4.00 s"));
        assert_eq!(State { working: Some(true), ..s }.text().0, "Rendering…");
        assert_eq!(State::default().text().0, "Empty design");
        assert_eq!(State { fresh: true, ..State::default() }.text().0, "Not shown yet");
        let note = Some(("Exported".to_string(), "a.stl".to_string()));
        assert_eq!(State { note, stale: true, ..State::default() }.text().1, "a.stl");
        assert_eq!(State { problems: 1, ..State::default() }.text().0, "Nothing to show");
    }

    #[test]
    fn sizes_and_times() {
        assert_eq!(size(&Extent { flat: true, exact: false, ..BOX }), "up to 40 × 20.12 mm");
        assert_eq!([short(0.0), short(1234.5), short(100.0), short(123.46)], ["0", "1234", "100", "123.5"]);
        assert_eq!([time(0.001), time(12.3), time(125.0)], ["< 0.01 s", "12 s", "2:05 min"]);
    }
}
