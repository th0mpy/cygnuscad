//! What the console shows: one line for each run, with details that unfold.

use crate::engine::Line;
use crate::i18n::tr;
use crate::{badge, look, notes, settings, ui};
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::*;
use cygnus_core::diag::Group;

/// How many are kept.
const MOST: usize = 100;
/// How many messages stand below a run that is not unfolded.
const FEW: usize = 20;

pub struct Done {
    pub seconds: f64,
    /// Empty if nothing came of it.
    pub size: String,
    pub cancelled: bool,
}

pub struct Run {
    id: usize,
    render: bool,
    /// Started by itself, as opposed to by the user.
    live: bool,
    design: String,
    /// The time of day.
    began: String,
    /// How many runs in a row this line stands for.
    times: usize,
    done: Option<Done>,
    lines: Vec<Line>,
    open: bool,
}

pub enum Entry {
    Run(Run),
    /// Something that belongs to no run.
    Note(Line),
}

enum Tone {
    Name,
    Soft,
    Error,
    Warning,
}

/// What is shown, with how far it is from the edge.
enum Row<'a> {
    Line(&'a Line, f64),
    /// Unfolds a run.
    Link(Vec<(Tone, String)>, usize, f64),
}

#[derive(Default)]
pub struct Runs {
    entries: Vec<Entry>,
    next: usize,
}

/// What the user should see without unfolding anything.
fn matters(l: &Line) -> bool {
    notes::is_error(l.group) || notes::is_warning(l.group) || matches!(l.group, Group::Echo | Group::Trace | Group::Deprecated)
}

fn many(n: usize, one: &str, more: &str) -> Option<String> {
    (n > 0).then(|| if n == 1 { tr(one) } else { tr(more).replace("%1", &n.to_string()) })
}

impl Run {
    fn count(&self, f: fn(Group) -> bool) -> usize {
        self.lines.iter().filter(|l| f(l.group)).count()
    }

    fn name(&self) -> String {
        tr(if self.render { "Render" } else { "Preview" })
    }

    /// Size and time, or how it went.
    fn result(&self) -> String {
        let Some(d) = &self.done else { return "…".into() };
        let mut out = Vec::new();
        if d.cancelled {
            out.push(tr("stopped"));
        } else if d.size.is_empty() {
            out.push(tr(if self.count(notes::is_error) > 0 { "failed" } else { "nothing to show" }));
        } else {
            out.push(d.size.clone());
        }
        out.push(badge::time(d.seconds));
        out.join(" · ")
    }
}

impl Runs {
    pub fn clear(&mut self) {
        self.entries.clear();
    }

    pub fn begin(&mut self, render: bool, live: bool, design: &str) {
        let began = NSDateFormatter::localizedStringFromDate_dateStyle_timeStyle(
            &NSDate::now(), NSDateFormatterStyle::NoStyle, NSDateFormatterStyle::ShortStyle,
        );
        let mut times = 1;
        // A control that moves would fill the log with runs.
        if let Some(Entry::Run(r)) = self.entries.last() {
            if live && r.live && !r.open && r.done.is_some() && r.design == design && r.render == render {
                times += r.times;
                self.entries.pop();
            }
        }
        self.next += 1;
        self.entries.push(Entry::Run(Run {
            id: self.next, render, live, design: design.into(), began: began.to_string(), times, done: None, lines: Vec::new(), open: false,
        }));
        if self.entries.len() > MOST {
            self.entries.remove(0);
        }
    }

    pub fn end(&mut self, done: Done) {
        if let Some(r) = self.running() {
            r.done = Some(done);
        }
    }

    fn running(&mut self) -> Option<&mut Run> {
        self.entries.iter_mut().rev().find_map(|e| match e {
            Entry::Run(r) => Some(r),
            Entry::Note(_) => None,
        }).filter(|r| r.done.is_none())
    }

    pub fn add(&mut self, new: &[Line]) {
        let limit = settings::number("advanced/consoleMaxLines").max(0.0) as usize;
        let new = new.iter().filter(|l| !l.text.trim().is_empty()).cloned();
        if let Some(r) = self.running() {
            r.lines.extend(new);
            if limit > 0 && r.lines.len() > limit {
                r.lines.drain(..r.lines.len() - limit);
            }
        } else {
            self.entries.extend(new.map(Entry::Note));
            let more = self.entries.len().saturating_sub(MOST);
            self.entries.drain(..more);
        }
    }

    /// Unfolds a run, or folds it again.
    pub fn toggle(&mut self, id: usize) {
        for e in &mut self.entries {
            if let Entry::Run(r) = e {
                r.open ^= r.id == id;
            }
        }
    }

    fn rows(&self) -> Vec<Row<'_>> {
        let last = self.entries.iter().rposition(|e| matches!(e, Entry::Run(_)));
        let mut out = Vec::new();
        for (i, e) in self.entries.iter().enumerate() {
            let r = match e {
                Entry::Run(r) => r,
                Entry::Note(l) => {
                    out.push(Row::Line(l, 4.0));
                    continue;
                }
            };
            let times = if r.times > 1 { format!(" ×{}", r.times) } else { String::new() };
            let mut head = vec![
                (Tone::Soft, if r.open { "▾ " } else { "▸ " }.to_string()),
                (Tone::Name, r.name()),
                (Tone::Soft, format!("{times}  {}  {}", r.design, r.result())),
            ];
            let errors = many(r.count(notes::is_error), "1 error", "%1 errors");
            let warnings = many(r.count(notes::is_warning), "1 warning", "%1 warnings");
            head.extend(errors.map(|t| (Tone::Error, format!("  ● {t}"))));
            head.extend(warnings.map(|t| (Tone::Warning, format!("  ● {t}"))));
            head.push((Tone::Soft, format!("  {}", r.began)));
            out.push(Row::Link(head, r.id, 4.0));
            if r.open {
                out.extend(r.lines.iter().map(|l| Row::Line(l, 20.0)));
            } else if Some(i) == last {
                let shown: Vec<&Line> = r.lines.iter().filter(|l| matters(l)).collect();
                out.extend(shown.iter().take(FEW).map(|l| Row::Line(l, 20.0)));
                if shown.len() > FEW {
                    let more = tr("%1 more").replace("%1", &(shown.len() - FEW).to_string());
                    out.push(Row::Link(vec![(Tone::Soft, more)], r.id, 20.0));
                }
            }
        }
        out
    }

    pub fn text(&self, back: impl Fn(Group) -> Option<Retained<NSColor>>) -> Retained<NSMutableAttributedString> {
        let own = settings::number("advanced/consoleFontSize");
        let font = ui::font(&settings::text("advanced/consoleFontFamily"), own);
        let (bold, plain) = (ui::interface_font(0.0, true), ui::interface_font(0.0, false));
        let (ink, soft) = (look::ink(), look::soft());
        let out = NSMutableAttributedString::new();
        let link = |s: &NSMutableAttributedString, to: &str, all: usize| {
            // SAFETY: text is a valid link.
            unsafe { s.addAttribute_value_range(NSLinkAttributeName, &ui::ns(to), NSRange::new(0, all)) };
        };
        let indented = |s: &NSMutableAttributedString, by: f64| {
            let p = NSMutableParagraphStyle::new();
            p.setFirstLineHeadIndent(by);
            p.setHeadIndent(by + 12.0);
            p.setParagraphSpacing(2.0);
            // SAFETY: the value has the type that belongs to the name.
            unsafe { s.addAttribute_value_range(NSParagraphStyleAttributeName, &p, NSRange::new(0, s.length())) };
        };
        let line = |l: &Line, by: f64| {
            let s = ui::styled(&l.text, &font, Some(&ink), back(l.group).as_deref());
            if l.line > 0 {
                link(&s, &format!("{}:{}", l.line, l.file), s.length());
                // SAFETY: the value has the type that belongs to the name.
                unsafe {
                    let one = NSNumber::new_i32(1);
                    s.addAttribute_value_range(NSUnderlineStyleAttributeName, &one, NSRange::new(0, s.length()));
                }
            }
            s.appendAttributedString(&ui::styled("\n", &font, None, None));
            indented(&s, by);
            s
        };
        for row in self.rows() {
            let (parts, id, by) = match row {
                Row::Line(l, by) => {
                    out.appendAttributedString(&line(l, by));
                    continue;
                }
                Row::Link(parts, id, by) => (parts, id, by),
            };
            let head = NSMutableAttributedString::new();
            for (tone, text) in parts {
                let (font, color) = match tone {
                    Tone::Name => (&bold, ink.clone()),
                    Tone::Soft => (&plain, soft.clone()),
                    Tone::Error => (&plain, NSColor::systemRedColor()),
                    Tone::Warning => (&plain, NSColor::systemOrangeColor()),
                };
                head.appendAttributedString(&ui::styled(&text, font, Some(&color), None));
            }
            link(&head, &format!("run:{id}"), head.length());
            head.appendAttributedString(&ui::styled("\n", &plain, None, None));
            indented(&head, by);
            out.appendAttributedString(&head);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(group: Group, text: &str) -> Line {
        Line { group, text: text.into(), message: text.into(), file: String::new(), line: 0 }
    }

    fn done() -> Done {
        Done { seconds: 0.5, size: "1 × 1 × 1 mm".into(), cancelled: false }
    }

    fn shown(r: &Runs) -> String {
        let text = |row| match row {
            Row::Line(l, _) => format!("{}\n", l.text),
            Row::Link(parts, ..) => parts.into_iter().map(|p| p.1).chain(["\n".to_string()]).collect(),
        };
        r.rows().into_iter().map(text).collect()
    }

    #[test]
    fn a_line_for_each_run() {
        let mut r = Runs::default();
        r.add(&[line(Group::None, "Hello"), line(Group::None, " ")]);
        r.begin(false, false, "a.scad");
        r.add(&[line(Group::None, "Compiling"), line(Group::Echo, "ECHO: 1"), line(Group::Warning, "WARNING: x")]);
        r.end(done());
        let text = shown(&r);
        assert_eq!(text.lines().count(), 4);
        assert!(text.starts_with("Hello\n▸ Preview  a.scad  1 × 1 × 1 mm · 0.50 s  ● 1 warning  "));
        assert!(text.contains("ECHO: 1") && !text.contains("Compiling"));
        r.toggle(1);
        assert!(shown(&r).contains("Compiling"));
        r.toggle(1);
        // Only the last run shows what it said.
        r.begin(true, false, "a.scad");
        assert!(!shown(&r).contains("ECHO"));
        assert!(shown(&r).contains("Render  a.scad  …"));
    }

    #[test]
    fn runs_of_a_control_are_one() {
        let mut r = Runs::default();
        for _ in 0..5 {
            r.begin(false, true, "a.scad");
            r.end(done());
        }
        assert_eq!(shown(&r).lines().count(), 1);
        assert!(shown(&r).contains("Preview ×5"));
        r.begin(false, false, "a.scad");
        assert_eq!(shown(&r).lines().count(), 2);
    }
}
