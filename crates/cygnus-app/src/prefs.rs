//! The preferences window.

use crate::bound::{self, changed, choice, flag, font, group, number, text, Names};
use crate::i18n::tr;
use crate::print::{self, OctoPrint};
use crate::table::Table;
use crate::{ai, dock, input, look, navigate, resources, settings, theme, ui, update, window};
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use cygnus_core::features;
use cygnus_core::json::Json;
use std::cell::RefCell;
use std::rc::Rc;

/// Of the window. The longest texts have to fit in.
const WIDTH: f64 = 920.0;

thread_local!(static WINDOW: RefCell<Option<Retained<NSWindow>>> = const { RefCell::new(None) });

type Page = (&'static str, &'static str, fn() -> Retained<NSStackView>);

const PAGES: [Page; 6] = [
    ("General", "prefsGeneral", general_page),
    ("Editor", "prefsEditor", editor_page),
    ("View", "prefs3DView", view_page),
    ("Printing", "prefs3DPrint", print_page),
    ("Controllers", "prefsControllers", controllers_page),
    ("Advanced", "prefsAdvanced", advanced_page),
];

/// Several groups of settings with a title.
fn part(title: &str, views: &[&NSView]) -> Retained<NSStackView> {
    let head = ui::heading(title);
    head.setFont(Some(&ui::interface_font(4.0, true)));
    let c = ui::column(&[&head]);
    c.setSpacing(12.0);
    views.iter().for_each(|v| c.addArrangedSubview(v));
    c
}

pub fn show() {
    show_page(PAGES[0].0);
}

/// A setting by its name.
#[derive(Clone, PartialEq)]
pub struct Setting {
    pub page: &'static str,
    /// The heading above it, unless it is one itself.
    pub group: String,
    pub title: String,
}

/// The words that name settings on a page, in order, with their headings. Those
/// are what can be ticked and what stands in front of a control.
fn words(view: &NSView, group: &mut String, out: &mut Vec<(String, String, Retained<NSView>)>) {
    for v in view.subviews().iter() {
        let is = |id: &str| v.identifier().is_some_and(|i| i.to_string() == id);
        let text = match v.downcast_ref::<NSButton>() {
            // Other buttons do something, or open a menu.
            Some(b) => is(ui::CHECK).then(|| b.title().to_string()),
            None => v.downcast_ref::<NSTextField>().filter(|f| !f.isEditable()).map(|f| f.stringValue().to_string()),
        };
        // Longer ones are remarks.
        if let Some(t) = text.filter(|t| (3..90).contains(&t.chars().count()) && !t.starts_with("0.")) {
            let t = t.trim_end_matches(':').to_string();
            if is(ui::HEADING) {
                *group = t.clone();
                out.push((String::new(), t, v.clone()));
            } else {
                out.push((group.clone(), t, v.clone()));
            }
        }
        words(&v, group, out);
    }
}

/// The pages with the names of what can be set there.
pub fn names() -> Vec<Setting> {
    thread_local!(static NAMES: RefCell<Vec<Setting>> = const { RefCell::new(Vec::new()) });
    if NAMES.with(|n| n.borrow().is_empty()) {
        let mut all: Vec<Setting> = Vec::new();
        for (page, _, make) in &PAGES {
            all.push(Setting { page, group: String::new(), title: tr(page) });
            let mut found = Vec::new();
            words(&make(), &mut String::new(), &mut found);
            for (group, title, _) in found {
                let new = Setting { page, group, title };
                if !all.contains(&new) {
                    all.push(new);
                }
            }
        }
        NAMES.set(all);
    }
    NAMES.with(|n| n.borrow().clone())
}

/// Opens the page of a setting and scrolls to it.
pub fn show_setting(s: &Setting) {
    if let Some(w) = WINDOW.take() {
        w.orderOut(None);
    }
    show_page(s.page);
    let Some(content) = WINDOW.with(|w| w.borrow().as_ref().and_then(|w| w.contentView())) else { return };
    let mut found = Vec::new();
    words(&content, &mut String::new(), &mut found);
    if let Some((.., v)) = found.into_iter().find(|f| f.0 == s.group && f.1 == s.title) {
        v.scrollRectToVisible(NSRect::new(NSPoint::new(0.0, -60.0), NSSize::new(10.0, 160.0)));
        // Marked for a moment.
        v.setWantsLayer(true);
        if let Some(l) = v.layer() {
            l.setCornerRadius(look::CONTROL_RADIUS);
            l.setBackgroundColor(Some(&NSColor::selectedContentBackgroundColor().colorWithAlphaComponent(0.5).CGColor()));
            ui::after(1.5, move || l.setBackgroundColor(None));
        }
    }
}

fn show_page(first: &str) {
    let old = WINDOW.with(|w| w.borrow().clone()).filter(|w| w.isVisible());
    if let Some(w) = old {
        return w.makeKeyAndOrderFront(None);
    }
    let holder = ui::column(&[]);
    ui::height(&holder, 480.0);
    let bar = ui::row(&[]);
    bar.setSpacing(4.0);
    let shown = Rc::new(std::cell::Cell::new(0));
    let open = {
        let shown = shown.clone();
        let (holder, bar) = (holder.clone(), objc2::rc::Weak::new(&*bar));
        Rc::new(move |i: usize| {
            shown.set(i);
            for v in holder.arrangedSubviews().iter() {
                v.removeFromSuperview();
            }
            let page = PAGES[i].2();
            page.setSpacing(16.0);
            ui::inset(&page, 16.0);
            let scroll = ui::scrolling(&page);
            holder.addArrangedSubview(&scroll);
            ui::stretch(&holder, &[&scroll]);
            for (n, v) in bar.load().iter().flat_map(|b| b.arrangedSubviews()).enumerate() {
                if let Ok(b) = v.downcast::<NSButton>() {
                    ui::set_checked(&b, n == i);
                    look::mark(&b, n == i);
                }
            }
        })
    };
    for (i, (name, icon, _)) in PAGES.iter().enumerate() {
        let open = open.clone();
        let b = ui::button(name, move || open(i));
        b.setImage(look::symbol(icon, 20.0).as_deref());
        b.setImagePosition(NSCellImagePosition::ImageAbove);
        b.setButtonType(NSButtonType::PushOnPushOff);
        b.setBezelStyle(NSBezelStyle::SmallSquare);
        b.setBordered(false);
        ui::width(&b, 76.0);
        ui::height(&b, 58.0);
        bar.addArrangedSubview(&b);
    }
    ui::inset(&bar, 8.0);
    bar.addArrangedSubview(&ui::spacer());
    bar.addArrangedSubview(&search_field(&holder, &shown, {
        let open = open.clone();
        move |i| open(i)
    }));
    let all = ui::column(&[&bar, &ui::separator(), &holder]);
    all.setSpacing(0.0);
    ui::width(&all, WIDTH);
    ui::stretch(&all, &[&bar, &holder]);
    open(PAGES.iter().position(|p| p.0 == first).unwrap_or(0));
    let style = NSWindowStyleMask::Titled | NSWindowStyleMask::Closable;
    let w = ui::window("Settings", &all, style);
    w.makeKeyAndOrderFront(None);
    WINDOW.set(Some(w));
}

/// Finds settings on all pages. What it shows takes the place of the page.
fn search_field(holder: &NSStackView, shown: &Rc<std::cell::Cell<usize>>, back: impl Fn(usize) + 'static) -> Retained<NSSearchField> {
    let field = NSSearchField::new(ui::mtm());
    field.setPlaceholderString(Some(&ui::ns(&tr("Search settings"))));
    field.setAccessibilityLabel(Some(&ui::ns(&tr("Search settings"))));
    ui::width(&field, 240.0);
    let (holder, shown) = (objc2::rc::Weak::new(holder), shown.clone());
    // The return key goes to the first one.
    let first: Rc<RefCell<Option<Setting>>> = Rc::default();
    let f = first.clone();
    field.setSendsWholeSearchString(true);
    if let Some(c) = field.cell() {
        c.setSendsActionOnEndEditing(false);
    }
    ui::on(&field, move || {
        if let Some(s) = f.borrow().clone() {
            ui::later(move || show_setting(&s));
        }
    });
    ui::on_text(&field, move |query| {
        first.take();
        let words: Vec<String> = query.to_lowercase().split_whitespace().map(String::from).collect();
        let Some(holder) = holder.load() else { return };
        if words.is_empty() {
            return back(shown.get());
        }
        let fits = |s: &Setting| {
            let original = crate::i18n::original(&s.title).unwrap_or_default();
            let all = format!("{} {} {} {original}", s.title, s.group, tr(s.page)).to_lowercase();
            words.iter().all(|w| all.contains(w))
        };
        let found: Vec<_> = names().into_iter().filter(fits).collect();
        *first.borrow_mut() = found.first().cloned();
        for v in holder.arrangedSubviews().iter() {
            v.removeFromSuperview();
        }
        if found.is_empty() {
            let none = ui::row(&[&ui::note("No setting has these words.")]);
            ui::inset(&none, 16.0);
            holder.addArrangedSubview(&none);
            return;
        }
        let list = Table::new(&[("Setting", 480.0), ("Group", 220.0), ("Page", 160.0)]);
        list.view.setAccessibilityLabel(Some(&ui::ns(&tr("Settings"))));
        list.set(found.iter().map(|s| vec![s.title.clone(), s.group.clone(), tr(s.page)]).collect(), Vec::new());
        holder.addArrangedSubview(&list.scroll);
        ui::stretch(&holder, &[&list.scroll]);
        let go = move |i: usize| {
            if let Some(s) = found.get(i).cloned() {
                // The list goes away with this.
                ui::later(move || show_setting(&s));
            }
        };
        list.on_click(go.clone());
        list.on_open(go);
    });
    field
}

/// Schemes to choose from by what the design looks like in them.
fn scheme_cards() -> Retained<NSStackView> {
    const SIZE: [f64; 2] = [152.0, 95.0];
    let names = window::scheme_names();
    let now = settings::text("3dview/colorscheme");
    let cards: Rc<RefCell<Vec<(String, objc2::rc::Weak<NSButton>)>>> = Rc::default();
    let mark = |b: &NSButton, on: bool| {
        if let Some(l) = b.layer() {
            l.setBorderWidth(if on { 3.0 } else { 0.0 });
            l.setBorderColor(Some(&NSColor::controlAccentColor().CGColor()));
        }
        b.setAccessibilitySelected(on);
    };
    let all = ui::column(&[]);
    all.setSpacing(10.0);
    for line in names.chunks(5) {
        let row = ui::row(&[]);
        row.setSpacing(10.0);
        for name in line {
            let (key, others) = (name.clone(), cards.clone());
            let b = ui::button(name, move || {
                settings::set("3dview/colorscheme", &key);
                changed();
                for (n, b) in others.borrow().iter() {
                    if let Some(b) = b.load() {
                        mark(&b, *n == key);
                    }
                }
            });
            b.setButtonType(NSButtonType::MomentaryChange);
            b.setBordered(false);
            b.setImagePosition(NSCellImagePosition::ImageAbove);
            b.setWantsLayer(true);
            if let Some(l) = b.layer() {
                l.setCornerRadius(look::FLOAT_RADIUS);
                l.setMasksToBounds(true);
                l.setBackgroundColor(Some(&NSColor::grayColor().colorWithAlphaComponent(0.16).CGColor()));
            }
            ui::width(&b, SIZE[0]);
            ui::height(&b, SIZE[1] + 28.0);
            mark(&b, *name == now || now.is_empty() && *name == look::AUTOMATIC);
            row.addArrangedSubview(&b);
            cards.borrow_mut().push((name.clone(), objc2::rc::Weak::new(&*b)));
        }
        all.addArrangedSubview(&row);
    }
    // Only when somebody looks at them.
    ui::later(move || {
        for (name, b) in cards.borrow().iter() {
            let Some(b) = b.load().filter(|b| b.window().is_some()) else { continue };
            let picture = window::scheme_picture(name);
            picture.setSize(NSSize::new(SIZE[0], SIZE[1]));
            b.setImage(Some(&picture));
        }
    });
    all
}

fn view_page() -> Retained<NSStackView> {
    ui::column(&[
        &ui::heading("Color scheme:"),
        &scheme_cards(),
        &flag("3dview/showWarningsIn3dView", "Show Warnings and Errors in 3D View"),
        &flag("3dview/mouseCentricZoom", "mouse centric zoom"),
    ])
}

fn controllers_page() -> Retained<NSStackView> {
    ui::column(&[
        &part("Mouse", &[&mouse_page()]),
        &part("Axes", &[&axes_page()]),
        &part("Buttons", &[&buttons_page()]),
    ])
}

/// A number with words in front of it.
fn line(title: &str, number: &NSView) -> Retained<NSStackView> {
    ui::name_controls(number, &tr(title));
    ui::row(&[&ui::label(title), number])
}

fn with_unit(key: &'static str, limits: [f64; 3], unit: &str) -> Retained<NSStackView> {
    ui::row(&[&number(key, limits), &ui::label(unit)])
}

fn general_page() -> Retained<NSStackView> {
    const FLAT: Names = &[("dxf", "DXF"), ("svg", "SVG"), ("pdf", "PDF")];
    ui::column(&[
        &group("User Interface", &[
            &ui::form(&[("Font", &font("advanced/applicationFontFamily", "advanced/applicationFontSize"))]),
            &flag("advanced/reorderWindows", "Enable docking helper widgets in different places"),
            &flag("advanced/undockableWindows", "Enable undocking of helper widgets to separate windows"),
            &flag("advanced/localization", &crate::about::own("Enable user interface localization (requires restart of OpenSCAD)")),
            &flag("advanced/autoReloadRaise", "Bring window to front after automatic reload"),
            &flag("advanced/enableSoundNotification", "Play sound notification on render complete"),
            &line(
                "Play sound when render completion time is at least",
                &with_unit("advanced/timeThresholdOnRenderCompleteSound", [0.0, 100000.0, 1.0], "sec"),
            ),
        ]),
        &group("Console", &[
            &flag("advanced/consoleAutoClear", "Clear console before Preview/Render"),
            &ui::form(&[
                ("Maximum lines for Console to keep:", &with_unit("advanced/consoleMaxLines", [0.0, 1e7, 1000.0], "(0 for unlimited)")),
                ("Font", &font("advanced/consoleFontFamily", "advanced/consoleFontSize")),
            ]),
        ]),
        &group("Customizer", &[&ui::form(&[("Font", &font("advanced/customizerFontFamily", "advanced/customizerFontSize"))])]),
        &group("Export Features", &[&ui::form(&[
            ("Toolbar Export 3D", &choice("advanced/toolbarExport3D", print::FORMATS)),
            ("Toolbar Export 2D", &choice("advanced/toolbarExport2D", FLAT)),
        ]), &ui::note("The Export button starts with these, and remembers the last one that was used.")]),
        &dialogs_page(),
        &update_page(),
    ])
}

fn editor_page() -> Retained<NSStackView> {
    let mut themes = vec![look::theme(look::dark())];
    themes.extend(theme::Theme::all(&resources::folders()));
    themes.push(theme::Theme::off());
    let themes: Vec<String> = themes.into_iter().map(|t| t.name).collect();
    ui::column(&[
        &ui::form(&[
            ("Font", &font("editor/fontfamily", "editor/fontsize")),
            ("Color syntax highlighting", &bound::choice_of("editor/syntaxhighlight", themes.clone(), &themes)),
        ]),
        &flag("editor/ctrlmousewheelzoom", "Ctrl/Cmd-Mouse-wheel zooms text"),
        &group("Indentation", &[
            &flag("editor/autoIndent", "Auto Indent"),
            &flag("editor/backspaceUnindents", "Backspace unindents"),
            &ui::form(&[
                ("Indent using", &choice("editor/indentStyle", &[("Spaces", "Spaces"), ("Tabs", "Tabs")])),
                ("Indentation width", &number("editor/indentationWidth", [1.0, 16.0, 1.0])),
                ("Tab width", &number("editor/tabWidth", [1.0, 16.0, 1.0])),
                ("Tab key function", &choice("editor/tabKeyFunction", &[("Indent", "Indent"), ("InsertTab", "Insert Tab")])),
                ("Show whitespace", &choice("editor/showWhitespaces", &[
                    ("Never", "Never"), ("Always", "Always"), ("AfterIndentation", "Only after indentation"),
                ])),
            ]),
        ]),
        &group("Line wrap", &[&ui::form(&[
            ("Line wrap", &choice("editor/lineWrap", &[
                ("None", "None"), ("Char", "Wrap at character boundaries"), ("Word", "Wrap at word boundaries"),
            ])),
            ("Line wrap indentation", &choice("editor/lineWrapIndentationStyle", &[
                ("Fixed", "Fixed"), ("Same", "Same"), ("Indented", "Indented"),
            ])),
            ("Indent", &number("editor/lineWrapIndentation", [0.0, 32.0, 1.0])),
        ])]),
        &group("Display", &[
            &flag("editor/highlightCurrentLine", "Highlight current line"),
            &flag("editor/enableLineNumbers", "Display Line Numbers"),
            &flag("editor/enableBraceMatching", "Enable brace matching"),
        ]),
        &group("Number Scroll", &[
            &flag("editor/enableNumberScrollWheel", "Number Scroll Via Mouse Wheel"),
            &ui::form(&[
                ("Modifier For Wheel Scroll", &choice("editor/modifierNumberScrollWheel", &[
                    ("Alt", "Alt"), ("Left Mouse Button", "Left Mouse Button"), ("Either", "Either"),
                ])),
                ("Step Size", &number("editor/stepSize", [0.001, 1000.0, 1.0])),
            ]),
        ]),
        &group("Autocomplete", &[
            &flag("editor/enableAutocomplete", "Enable Autocompletion"),
            &flag("editor/autoCompleteIncludeVariables", "Include defined variables"),
            &flag("editor/autoCompleteIncludeModules", "Include defined modules"),
            &flag("editor/autoCompleteIncludeFunctions", "Include defined functions"),
            &ui::form(&[("Character Threshold", &number("editor/characterThreshold", [1.0, 20.0, 1.0]))]),
        ]),
    ])
}

/// Features that do something in this version.
const WORKING: [&str; 6] = ["roof", "lazy-union", "vector-swizzle", "discretization-by-error", "ai-features", "python-engine"];

fn features_page() -> Retained<NSStackView> {
    let about = ui::note("These features are experimental.  They may change or be removed entirely without notice. You may enable them at your own risk.");
    let page = ui::column(&[&ui::heading("Experimental Features"), &about]);
    ui::width(&about, 600.0);
    let on = settings::list("features");
    for (_, name) in features::ALL {
        let b = ui::check(name, on.iter().any(|f| f == name), move |on| {
            let mut all = settings::list("features");
            all.retain(|f| f != name);
            if on {
                all.push(name.into());
            }
            settings::set("features", &all.join("\n"));
            changed();
            if name == "ai-features" {
                // There are more settings now.
                ui::later(|| {
                    show_setting(&Setting { page: "Advanced", group: String::new(), title: tr("Experimental Features") });
                });
            }
        });
        if !WORKING.contains(&name) {
            b.setEnabled(false);
            b.setTitle(&ui::ns(&format!("{name}  ({})", tr("not available in this version"))));
        }
        page.addArrangedSubview(&b);
    }
    page
}

/// A field for a file or folder, with a button to look for it.
fn path_field(key: &'static str, hint: &str, folders: bool) -> Retained<NSStackView> {
    let f = text(key, hint);
    let weak = objc2::rc::Weak::new(&*f);
    let look = ui::button("...", move || {
        if let (Some(p), Some(f)) = (ui::open_panel(folders, false).into_iter().next(), weak.load()) {
            f.setStringValue(&ui::ns(&p));
            settings::set(key, &p);
        }
    });
    ui::row(&[&f, &look])
}

fn print_page() -> Retained<NSStackView> {
    const KINDS: Names = &[
        ("NONE", "NONE"), ("OCTOPRINT", "OctoPrint"), ("LOCALSLICER", "Local Application"), ("PRINT_SERVICE", "Print Service"),
    ];
    let general = group("General", &[
        &flag("printing/enableRemotePrintServices", "Enable remote print services"),
        &ui::form(&[("Default Print Service", &choice("printing/printService", KINDS))]),
    ]);

    let state = ui::label("");
    let say = {
        let l = state.clone();
        move |t: &str| l.setStringValue(&ui::ns(t))
    };
    let shown = say.clone();
    let check = ui::button("Check", move || {
        let done = shown.clone();
        match OctoPrint::new() {
            Ok(server) => {
                shown("…");
                ui::background(move || server.version(), move |r| done(&r.map_or_else(|e| e, |v| format!("{}: {v}", tr("Success")))));
            }
            Err(e) => shown(&e),
        }
    });
    let key = text("printing/octoPrintApiKey", "");
    let (field, shown) = (key.clone(), say.clone());
    let request = ui::button("Request", move || {
        let (field, done) = (field.clone(), shown.clone());
        match OctoPrint::new() {
            Ok(server) => {
                shown(&tr("Please confirm the request on the OctoPrint page."));
                ui::background(move || server.request_key(), move |r| match r {
                    Ok(k) => {
                        settings::set("printing/octoPrintApiKey", &k);
                        field.setStringValue(&ui::ns(&k));
                        done(&tr("Success"));
                    }
                    Err(e) => done(&e),
                });
            }
            Err(e) => shown(&e),
        }
    });
    let slicing = ui::label("");
    let show_slicing = {
        let l = slicing.clone();
        move || {
            let name = |k: &str| settings::text(&format!("printing/{k}"));
            l.setStringValue(&ui::ns(&format!("{}  {}", name("octoPrintSlicerEngineDesc"), name("octoPrintSlicerProfileDesc"))));
        }
    };
    show_slicing();
    let load = ui::button("Load", move || {
        let (show, done) = (show_slicing.clone(), say.clone());
        match OctoPrint::new() {
            Err(e) => say(&e),
            Ok(server) => ui::background(move || server.slicers(), move |r| {
                let all = match r {
                    Ok(all) => all,
                    Err(e) => return done(&e),
                };
                let mut list = Vec::new();
                for (engine, profiles) in all {
                    list.extend(profiles.into_iter().map(|p| (engine.clone(), p)));
                }
                if list.is_empty() {
                    return done(&tr("No slicing profiles found."));
                }
                let names: Vec<String> = list.iter().map(|(e, p)| format!("{} – {}", e[1], p[1])).collect();
                let pick = ui::choice(&names, 0, |_| {});
                if ui::dialog("Slicing Profile", &pick, &["OK", "Cancel"]) == 0 {
                    let (e, p) = &list[pick.indexOfSelectedItem().max(0) as usize];
                    for (k, v) in [
                        ("octoPrintSlicerEngine", &e[0]), ("octoPrintSlicerEngineDesc", &e[1]),
                        ("octoPrintSlicerProfile", &p[0]), ("octoPrintSlicerProfileDesc", &p[1]),
                    ] {
                        settings::set(&format!("printing/{k}"), v);
                    }
                    show();
                }
            }),
        }
    });
    let octoprint = group("OctoPrint", &[
        &ui::form(&[
            ("URL", &text("printing/octoPrintUrl", "http://octopi.local/api")),
            ("API Key", &ui::row(&[&key, &request])),
            ("", &ui::row(&[&check, &state])),
            ("File Format", &choice("printing/octoPrintFileFormat", print::FORMATS)),
            ("Action", &choice("printing/octoPrintAction", print::ACTIONS)),
            ("Slicing Profile", &ui::row(&[&load, &slicing])),
        ]),
        &ui::note("Note: The API key is stored unencrypted in the application settings."),
    ]);

    // One argument on each line.
    let words = ui::choice(&print::WORDS.map(String::from), 0, |_| {});
    ui::name_controls(&words, &tr("Parameter"));
    let scroll = NSTextView::scrollableTextView(ui::mtm());
    ui::width(&scroll, 320.0);
    ui::height(&scroll, 80.0);
    let area = scroll.documentView().and_then(|d| d.downcast::<NSTextView>().ok()).expect("made with a text view");
    area.setRichText(false);
    area.setAutomaticDashSubstitutionEnabled(false);
    area.setAutomaticQuoteSubstitutionEnabled(false);
    area.setFont(Some(&ui::font(ui::MONO, 11.0)));
    area.setString(&ui::ns(&settings::text("printing/localAppParameterList")));
    let weak = objc2::rc::Weak::new(&*area);
    // SAFETY: the name is a constant.
    ui::observe(&area, unsafe { NSTextDidChangeNotification }, objc2::sel!(textDidChange:), move || {
        if let Some(a) = weak.load() {
            settings::set("printing/localAppParameterList", &a.string().to_string());
        }
    });
    let (weak, pick) = (objc2::rc::Weak::new(&*area), words.clone());
    let add = ui::button("Add", move || {
        if let Some(a) = weak.load() {
            let old = a.string().to_string();
            let gap = if old.is_empty() || old.ends_with('\n') { "" } else { "\n" };
            let all = format!("{old}{gap}{}", print::WORDS[pick.indexOfSelectedItem().max(0) as usize]);
            a.setString(&ui::ns(&all));
            settings::set("printing/localAppParameterList", &all);
        }
    });
    let local = group("Local Application", &[&ui::form(&[
        ("Executable", &path_field("printing/localAppExecutable", "Local application path", false)),
        ("File Format", &choice("printing/localAppFileFormat", print::FORMATS)),
        ("Parameter", &scroll),
        ("", &ui::row(&[&words, &add])),
        ("Temp Dir", &path_field("printing/localAppTempDir", "", true)),
    ])]);
    ui::column(&[&general, &octoprint, &local])
}

fn advanced_page() -> Retained<NSStackView> {
    let page = ui::column(&[
        &group("3D Preview", &[&ui::form(&[(
            "Normalized CSG tree preview limit:", &with_unit("advanced/openCSGLimit", [1.0, 1e9, 1000.0], "elements"),
        )])]),
        &group("3D Rendering", &[&ui::form(&[
            ("Backend", &choice("advanced/renderBackend3D", &[("Manifold", "Manifold (new/fast)"), ("CGAL", "CGAL (results have no colors)")])),
            ("Cache size", &with_unit("advanced/polysetCacheSizeMB", [1.0, 65536.0, 64.0], "MB")),
        ])]),
        &group("OpenSCAD Language Features", &[
            &flag("advanced/enableHardwarnings", "Stop on the first warning"),
            &flag("advanced/enableParameterRangeCheck", "Check the parameter range for builtin modules"),
            &flag("advanced/enableParameterCheck", "Warn when there is a parameter mismatch in user module calls"),
            &line("Trace depth:", &with_unit("advanced/traceDepth", [0.0, 100000.0, 1.0], "(max. number or trace messages)")),
            &flag("advanced/enableTraceUsermoduleParameters", "Show parameters of usermodule calls in trace"),
        ]),
        &group("Render Summary", &[
            &flag("summary/camera", "Camera"),
            &flag("summary/boundingBox", "Bounding Box"),
            &flag("summary/measurementArea", "Measurements: Area"),
        ]),
        &features_page(),
        &network_page(),
    ]);
    page.addArrangedSubview(&assistants_page());
    if dock::chat_allowed() {
        page.addArrangedSubview(&part("AI", &[&ai_page()]));
    }
    page
}

/// Repeats `f` for as long as the view is in a window.
fn while_shown(view: &NSView, f: impl Fn() + 'static) {
    let weak = objc2::rc::Weak::new(view);
    let timer: Rc<RefCell<Option<Retained<objc2_foundation::NSTimer>>>> = Rc::default();
    let own = timer.clone();
    *timer.borrow_mut() = Some(ui::timer(0.05, true, move || {
        if weak.load().is_some_and(|v| v.window().is_some_and(|w| w.isVisible())) {
            f();
        } else if let Some(t) = own.take() {
            t.invalidate();
        }
    }));
}

fn axes_page() -> Retained<NSStackView> {
    let stored = |key: String| -> &'static str {
        // The names are few and the same each time.
        thread_local!(static KEYS: RefCell<Vec<&'static str>> = const { RefCell::new(Vec::new()) });
        KEYS.with(|k| {
            let mut k = k.borrow_mut();
            k.iter().find(|k| **k == key).copied().unwrap_or_else(|| {
                let new: &'static str = key.leak();
                k.push(new);
                new
            })
        })
    };
    let state = ui::note("");
    ui::width(&state, 600.0);
    let show = {
        let s = state.clone();
        move || s.setStringValue(&ui::ns(&format!("{} {}", tr("Status:"), input::drivers())))
    };
    show();
    let update = ui::button("Update", show.clone());

    let mut values: Vec<String> = vec!["None".into()];
    let mut names = vec![tr("None")];
    for i in 0..input::AXES {
        values.extend([format!("+{}", i + 1), format!("-{}", i + 1)]);
        let name = tr("Axis %d").replace("%d", &i.to_string());
        names.extend([name, tr("Axis %d (inverted)").replace("%d", &i.to_string())]);
    }
    let grid = NSGridView::gridViewWithNumberOfColumns_rows(5, 0, ui::mtm());
    let add = |views: Vec<Retained<NSView>>| {
        grid.addRowWithViews(&objc2_foundation::NSArray::from_retained_slice(&views));
    };
    let label = |t: &str| -> Retained<NSView> { Retained::into_super(Retained::into_super(ui::label(t))) };
    add(["", "X", "Y", "Z", "Gain"].map(label).into());
    for (row, title) in ["Translation", "ViewPort rel. Translation", "Rotation", "ViewPort rel. Rotation", "Zoom"].iter().enumerate() {
        let mut views = vec![label(title)];
        for column in 0..3 {
            views.push(match input::MOVES.get(3 * row + column) {
                Some(m) => {
                    let p = bound::choice_of(stored(format!("input/{m}")), values.clone(), &names);
                    ui::width(&p, 120.0);
                    ui::name_controls(&p, &format!("{} {}", tr(title), ["X", "Y", "Z"][column]));
                    Retained::into_super(Retained::into_super(Retained::into_super(p)))
                }
                None => label(""),
            });
        }
        let limits = if row == 4 { [0.1, 99.9, 0.1] } else { [0.01, 9.99, 0.01] };
        let gain = number(stored(format!("input/{}", input::GAINS[row])), limits);
        ui::name_controls(&gain, &format!("{} {}", tr(title), tr("Gain")));
        views.push(Retained::into_super(gain));
        add(views);
    }

    let setup = NSGridView::gridViewWithNumberOfColumns_rows(5, 0, ui::mtm());
    let mut bars = Vec::new();
    let mut fields = Vec::new();
    for i in 0..input::AXES {
        let bar = NSProgressIndicator::new(ui::mtm());
        bar.setIndeterminate(false);
        bar.setMinValue(-1.0);
        bar.setMaxValue(1.0);
        ui::width(&bar, 140.0);
        let value = ui::label("0.00");
        ui::width(&value, 44.0);
        let trim = ui::Spinner::new(settings::number(&format!("input/axisTrim{i}")), [-1.0, 1.0, 0.01], move |v| {
            settings::set(&format!("input/axisTrim{i}"), &ui::shown(v));
            changed();
        });
        let views: [Retained<NSView>; 5] = [
            label(&tr("Axis %d").replace("%d", &i.to_string())),
            Retained::into_super(bar.clone()),
            Retained::into_super(Retained::into_super(value.clone())),
            Retained::into_super(ui::row(&[&ui::label("Trim"), &trim.view])),
            Retained::into_super(ui::row(&[
                &ui::label("DeadZone"), &number(stored(format!("input/axisDeadzone{i}")), [0.0, 1.0, 0.01]),
            ])),
        ];
        views.iter().for_each(|v| ui::name_controls(v, &tr("Axis %d").replace("%d", &i.to_string())));
        setup.addRowWithViews(&objc2_foundation::NSArray::from_retained_slice(&views));
        bars.push((bar, value));
        fields.push(trim);
    }
    grid.setYPlacement(NSGridCellPlacement::Center);
    setup.setYPlacement(NSGridCellPlacement::Center);
    let fields = Rc::new(fields);
    let trim = |set: bool| {
        let fields = fields.clone();
        move || {
            input::trim(set);
            for (i, f) in fields.iter().enumerate() {
                f.set(settings::number(&format!("input/axisTrim{i}")));
            }
        }
    };
    let trims = ui::row(&[&ui::button("Auto Trim Axes", trim(true)), &ui::button("Reset Trim", trim(false))]);
    let page = ui::column(&[
        &group("Driver selection:", &[
            &flag("input/enableDriverHIDAPI", "HIDAPI"),
            &ui::note("The HIDAPI driver communicates directly with the 3D mice, Windows and macOS."),
            &flag("input/enableDriverQGAMEPAD", "Gamepad"),
            &state,
            &update,
        ]),
        &group("Axes Mapping:", &[&grid]),
        &group("Axis Setup:", &[&setup, &trims]),
    ]);
    let count = std::cell::Cell::new(0);
    while_shown(&page, move || {
        count.set((count.get() + 1) % 20);
        if count.get() == 0 {
            show();
        }
        for ((bar, value), v) in bars.iter().zip(input::now().0) {
            bar.setDoubleValue(v);
            value.setStringValue(&ui::ns(&format!("{v:.2}")));
        }
    });
    page
}

fn buttons_page() -> Retained<NSStackView> {
    let (values, names): (Vec<String>, Vec<String>) = input::actions().into_iter().unzip();
    let grid = NSGridView::gridViewWithNumberOfColumns_rows(2, 0, ui::mtm());
    let mut labels = Vec::new();
    for i in 0..input::BUTTONS {
        let l = ui::label(&format!("{} {i}", tr("Button")));
        let key = format!("input/button{i}");
        let now = settings::text(&key);
        let at = values.iter().position(|v| *v == now).unwrap_or(0);
        let values = values.clone();
        let p = ui::choice(&names, at, move |n| settings::set(&key, &values[n]));
        ui::width(&p, 340.0);
        ui::name_controls(&p, &format!("{} {i}", tr("Button")));
        let views: [Retained<NSView>; 2] = [
            Retained::into_super(Retained::into_super(l.clone())),
            Retained::into_super(Retained::into_super(Retained::into_super(p))),
        ];
        grid.addRowWithViews(&objc2_foundation::NSArray::from_retained_slice(&views));
        labels.push(l);
    }
    grid.setYPlacement(NSGridCellPlacement::Center);
    let page = ui::column(&[&grid]);
    while_shown(&page, move || {
        let down = input::now().1;
        for (i, l) in labels.iter().enumerate() {
            let color = if down >> i & 1 != 0 { NSColor::controlAccentColor() } else { NSColor::labelColor() };
            l.setTextColor(Some(&color));
        }
    });
    page
}

fn mouse_page() -> Retained<NSStackView> {
    const ROWS: [&str; 4] = ["", "Shift", "Ctrl", "Ctrl + Shift"];
    const COLUMNS: [&str; 3] = ["Left Click", "Middle Click", "Right Click"];
    let names: Vec<String> = navigate::DRAGS.iter().map(|d| tr(d.1)).collect();
    let grid = NSGridView::gridViewWithNumberOfColumns_rows(2, 0, ui::mtm());
    let mut pickers = Vec::new();
    for (i, key) in navigate::BUTTONS.iter().enumerate() {
        let title = [tr(ROWS[i / 3]), tr(COLUMNS[i % 3])].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" + ");
        let p = ui::choice(&names, 0, move |v| settings::set(&format!("inputMouse/{key}"), &v.to_string()));
        ui::name_controls(&p, &title);
        let views: [Retained<NSView>; 2] = [Retained::into_super(Retained::into_super(ui::label(&title))), Retained::into_super(Retained::into_super(Retained::into_super(p.clone())))];
        grid.addRowWithViews(&objc2_foundation::NSArray::from_retained_slice(&views));
        pickers.push(p);
    }
    let show = Rc::new(move |preset: usize| {
        let custom = preset + 1 == navigate::PRESETS.len();
        let drags = navigate::preset(preset);
        for (i, p) in pickers.iter().enumerate() {
            let stored = settings::number(&format!("inputMouse/{}", navigate::BUTTONS[i])) as isize;
            let drag = drags.as_ref().map(|d| d[i]);
            p.selectItemAtIndex(drag.map_or(stored, |d| d as isize));
            p.setEnabled(custom);
            if let Some(d) = drag {
                // What was set last is the start of an own choice.
                settings::set(&format!("inputMouse/{}", navigate::BUTTONS[i]), &d.to_string());
            }
        }
    });
    let now = (settings::number("inputMouse/preset").max(0.0) as usize).min(navigate::PRESETS.len() - 1);
    show(now);
    let preset = ui::choice(&navigate::PRESETS.map(tr), now, move |i| {
        settings::set("inputMouse/preset", &i.to_string());
        show(i);
    });
    ui::column(&[&ui::form(&[("Preset", &preset)]), &grid])
}

fn dialogs_page() -> Retained<NSStackView> {
    group("Dialog visibility", &[
        &flag("launcher/showOnStartup", "Always show Welcome screen"),
        &flag("export-pdf/always-show-dialog", "Always show PDF export dialog"),
        &flag("export-3mf/always-show-dialog", "Always show 3MF export dialog"),
        &flag("printing/always-show-dialog", "Always show Print Service dialog"),
    ])
}

fn update_page() -> Retained<NSStackView> {
    let shown = || format!("{} {}", tr("Last checked:"), update::last());
    let date = ui::label(&shown());
    let answer = ui::note("");
    ui::width(&answer, 420.0);
    let (d, a) = (date.clone(), answer.clone());
    let check = ui::button("Check Now", move || {
        a.setStringValue(&ui::ns("…"));
        let (d, a) = (d.clone(), a.clone());
        update::check(move |message| {
            a.setStringValue(&ui::ns(&message));
            d.setStringValue(&ui::ns(&shown()));
        });
    });
    group("Update", &[
        &flag("update/automatic", "Automatically check for updates"),
        &flag("update/snapshots", "Include development snapshots"),
        &ui::row(&[&check, &date]),
        &answer,
        &ui::note("The check asks files.openscad.org for releases of the original OpenSCAD. Nothing is installed."),
    ])
}

fn assistants_page() -> Retained<NSStackView> {
    let explain = ui::note("Assistants such as Claude can then read the design in front, its messages and pictures of it. They cannot change anything. What they read may be sent to the company that runs them. You are asked before each one gets in, and the title bar shows who is there. Only programs on this Mac can connect. To let one in that you have sent away, switch this off and on again.");
    ui::width(&explain, 600.0);
    let copy = ui::button("Copy Command for Claude Code", || ui::copy(&crate::assistant::command()));
    copy.setToolTip(Some(&ui::ns(&tr("Paste it into Terminal once. Claude Code can then find this program"))));
    group("Assistants", &[&flag("assistant/enabled", "Let assistants on this Mac see the open design"), &explain, &copy])
}

fn network_page() -> Retained<NSStackView> {
    group("Network", &[
        &ui::form(&[("Custom CA certificates (PEM)", &path_field("network/caCertPath", "", false))]),
        &flag("network/tlsSkipVerify", "Skip TLS certificate verification (insecure)"),
    ])
}

/// The profiles as they are now, with one of them being shown.
struct Profiles {
    all: RefCell<Json>,
    name: RefCell<String>,
}

impl Profiles {
    fn profile(&self) -> Json {
        let all = self.all.borrow();
        all.get("profiles").and_then(|p| p.get(&self.name.borrow())).cloned().unwrap_or(Json::Null)
    }

    fn params(&self) -> Json {
        self.profile().get("params").cloned().unwrap_or(Json::Null)
    }

    /// Stores the profile, or removes it.
    fn put(&self, profile: Option<Json>) {
        let mut all = self.all.borrow_mut();
        let mut profiles = all.get("profiles").cloned().unwrap_or(Json::Null);
        match profile {
            Some(p) => ai::put(&mut profiles, &self.name.borrow(), p),
            None => ai::remove(&mut profiles, &self.name.borrow()),
        }
        ai::put(&mut all, "profiles", profiles);
        drop(all);
        self.save();
    }

    fn save(&self) {
        if let Err(e) = ai::save(&self.all.borrow()) {
            ui::ask("AI", &e.to_string(), &["OK"], true);
        }
    }

    fn set(&self, key: &str, value: Json) {
        let mut p = self.profile();
        ai::put(&mut p, key, value);
        self.put(Some(p));
    }

    /// Without a value the parameter is removed.
    fn set_param(&self, key: &str, value: Option<Json>) {
        let mut p = self.params();
        match value {
            Some(v) => ai::put(&mut p, key, v),
            None => ai::remove(&mut p, key),
        }
        self.set("params", p);
    }
}

fn shown_value(j: &Json) -> String {
    ai::string(Some(j)).unwrap_or_else(|| {
        let mut out = Vec::new();
        j.write(&mut out, 0);
        String::from_utf8_lossy(&out).into_owned()
    })
}

fn ai_page() -> Retained<NSStackView> {
    let page = ui::column(&[]);
    fill_ai_page(&page);
    page
}

fn fill_ai_page(page: &Retained<NSStackView>) {
    for v in page.arrangedSubviews().iter() {
        v.removeFromSuperview();
    }
    let all = ai::load();
    let profiles = Rc::new(Profiles { name: RefCell::new(ai::active(&all)), all: RefCell::new(all) });
    let again = {
        let page = objc2::rc::Weak::new(&**page);
        // The control that asks for this goes away with it.
        move || {
            let page = page.clone();
            ui::later(move || {
                if let Some(p) = page.load() {
                    fill_ai_page(&p);
                }
            })
        }
    };

    let names = ai::names(&profiles.all.borrow());
    let at = names.iter().position(|n| *n == *profiles.name.borrow()).unwrap_or(0);
    let (p, a, all_names) = (profiles.clone(), again.clone(), names.clone());
    let choice = ui::choice(&names, at, move |i| {
        ai::put(&mut p.all.borrow_mut(), "activeProfile", ai::text(&all_names[i]));
        p.save();
        a();
    });
    let (p, a, all_names) = (profiles.clone(), again.clone(), names.clone());
    let new = ui::button("New Profile", move || {
        let Some(name) = ui::ask_text(&tr("New AI Profile"), &tr("Profile name:"), "") else { return };
        let name = name.trim().to_string();
        if name.is_empty() || all_names.contains(&name) {
            return;
        }
        ai::put(&mut p.all.borrow_mut(), "activeProfile", ai::text(&name));
        *p.name.borrow_mut() = name;
        p.put(Some(ai::new_profile("http://localhost:8080/v1", "custom")));
        a();
    });
    let (p, a) = (profiles.clone(), again.clone());
    let delete = ui::button("Delete", move || {
        let text = format!("{} \"{}\"?", tr("Delete AI Profile"), p.name.borrow());
        if ui::ask("Delete AI Profile", &text, &["Delete", "Cancel"], true) == 0 {
            p.put(None);
            a();
        }
    });
    delete.setEnabled(names.len() > 1);

    let profile = profiles.profile();
    let get = |j: &Json, key: &str| ai::string(j.get(key)).unwrap_or_default();
    let p = profiles.clone();
    let endpoint = ui::field(&get(&profile, "endpoint"), move |t| p.set("endpoint", ai::text(t.trim())));
    ui::width(&endpoint, 420.0);
    let key = NSSecureTextField::new(ui::mtm());
    key.setStringValue(&ui::ns(&get(&profile, "apiKey")));
    let p = profiles.clone();
    ui::on_text(&key, move |t| p.set("apiKey", ai::text(t.trim())));
    ui::width(&key, 420.0);

    let params = profiles.params();
    let long = |name: &'static str, otherwise: &str, height: f64| {
        let scroll = NSTextView::scrollableTextView(ui::mtm());
        scroll.setBorderType(NSBorderType::BezelBorder);
        if let Some(t) = scroll.documentView().and_then(|v| v.downcast::<NSTextView>().ok()) {
            t.setRichText(false);
            t.setAutomaticQuoteSubstitutionEnabled(false);
            t.setAutomaticDashSubstitutionEnabled(false);
            t.setFont(Some(&ui::interface_font(0.0, false)));
            let now = Some(get(&params, name)).filter(|t| !t.is_empty()).unwrap_or(otherwise.into());
            t.setString(&ui::ns(&now));
            let (p, weak) = (profiles.clone(), objc2::rc::Weak::new(&*t));
            // SAFETY: the name is a constant.
            ui::observe(&t, unsafe { NSTextDidChangeNotification }, objc2::sel!(textDidChange:), move || {
                if let Some(t) = weak.load() {
                    p.set_param(name, Some(ai::text(&t.string().to_string())));
                }
            });
        }
        ui::width(&scroll, 860.0);
        ui::height(&scroll, height);
        scroll
    };
    let system = long("system_prompt", ai::DEFAULT, 150.0);
    let first = long("default_prompt", ai::FIRST_PROMPT, 50.0);

    let grid = NSGridView::gridViewWithNumberOfColumns_rows(3, 0, ui::mtm());
    if let Json::Object(o) = &params {
        for (k, v) in o {
            let k = String::from_utf8_lossy(k).into_owned();
            if k == "system_prompt" || k == "default_prompt" {
                continue;
            }
            let (p, name) = (profiles.clone(), k.clone());
            let value = ui::field(&shown_value(v), move |t| {
                // Numbers and the like are such, everything else is text.
                let new = cygnus_core::json::parse(t.trim().as_bytes()).unwrap_or_else(|_| ai::text(&t));
                p.set_param(&name, Some(new));
            });
            ui::width(&value, 300.0);
            let (p, a, name) = (profiles.clone(), again.clone(), k.clone());
            let remove = ui::button("Remove Parameter", move || {
                p.set_param(&name, None);
                a();
            });
            let views: [Retained<NSView>; 3] = [
                Retained::into_super(Retained::into_super(ui::label(&k))),
                Retained::into_super(Retained::into_super(value)),
                Retained::into_super(Retained::into_super(remove)),
            ];
            grid.addRowWithViews(&objc2_foundation::NSArray::from_retained_slice(&views));
        }
    }
    grid.setYPlacement(NSGridCellPlacement::Center);
    let (p, a) = (profiles.clone(), again);
    let add = ui::button("Add Parameter", move || {
        let Some(name) = ui::ask_text(&tr("Add Parameter"), &tr("Parameter Key"), "") else { return };
        let name = name.trim();
        if !name.is_empty() && p.params().get(name).is_none() {
            p.set_param(name, Some(ai::text("")));
            a();
        }
    });
    let about = ui::note("Prompts, the design and pictures of the view are sent to the server of the active profile. In agentic mode the assistant changes the design without asking. The API key is stored in a file that only you can read.");
    ui::width(&about, 860.0);
    let parts: [&NSView; 6] = [
        &about,
        &group("Profiles", &[&ui::row(&[&ui::label("Active Profile"), &choice, &new, &delete])]),
        &group("API Configuration", &[&ui::form(&[("API Endpoint", &endpoint), ("API Key", &key)])]),
        &group("System Prompt / Instructions", &[&system]),
        &group("Default User Prompt", &[&first]),
        &group("API Parameters", &[&grid, &add]),
    ];
    parts.iter().for_each(|v| page.addArrangedSubview(v));
}
