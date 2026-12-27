//! The panel for talking to a language model, which can read and change the
//! design and look at the view.

use crate::ai::{self, Change, Event, Message, Picture, Profile, ToolCall};
use crate::document::Document;
use crate::engine::Action;
use crate::i18n::tr;
use crate::print::Stream;
use crate::table::{Look, Table};
use crate::ui;
use crate::window::Window;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use cygnus_core::camera::{Camera, Projection};
use cygnus_core::json::{self, Json};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::VecDeque;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex};

const HELLO: &str = "Hello! I am your OpenSCAD AI assistant. Ask me to write some code, e.g. \"draw a sphere\" or \"create a box with a hole\".";

define_class!(
    /// The field for a prompt. The return key sends it, with shift it starts a new line.
    #[unsafe(super(NSTextView, NSText, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADPrompt"]
    #[ivars = Weak<Chat>]
    struct Prompt;

    unsafe impl NSObjectProtocol for Prompt {}

    impl Prompt {
        #[unsafe(method(insertNewline:))]
        fn new_line(&self, sender: Option<&AnyObject>) {
            let e = NSApplication::sharedApplication(ui::mtm()).currentEvent();
            if e.is_some_and(|e| e.modifierFlags().contains(NSEventModifierFlags::Shift)) {
                let _: () = unsafe { msg_send![super(self), insertNewline: sender] };
            } else if let Some(c) = self.ivars().upgrade() {
                c.send();
            }
        }
    }
);

/// What the model used, folded up.
struct Used {
    title: Retained<NSButton>,
    details: Retained<NSTextField>,
    names: RefCell<Vec<String>>,
}

/// A prompt that is being answered.
struct Running {
    /// Nothing while tools work.
    stream: Option<Stream>,
    events: Arc<Mutex<Vec<Event>>>,
    timer: Retained<NSTimer>,
    /// All that the model said since the prompt.
    said: String,
    bubble: Retained<NSView>,
    label: Retained<NSTextField>,
    turn: usize,
    calls: VecDeque<ToolCall>,
    used: Option<Used>,
}

pub struct Chat {
    me: Weak<Chat>,
    window: Weak<Window>,
    pub view: Retained<NSStackView>,
    list: Retained<NSStackView>,
    scroll: Retained<NSScrollView>,
    prompt: OnceCell<Retained<Prompt>>,
    send: Retained<NSButton>,
    clear: Retained<NSButton>,
    agentic: Retained<NSButton>,
    pictures: Retained<NSStackView>,
    banner: Retained<NSStackView>,
    history: RefCell<Vec<Message>>,
    attached: RefCell<Vec<Picture>>,
    /// Goes to the model with the next answers of the tools.
    seen: RefCell<Option<Message>>,
    running: RefCell<Option<Running>>,
    /// Which design the model wants to change, and into what.
    proposed: RefCell<Option<(Weak<Document>, String)>>,
    preview_after: Cell<bool>,
    ticks: Cell<usize>,
    /// Nothing is shown before the panel is.
    opened: Cell<bool>,
}

fn picture(p: &Picture, size: f64) -> Option<Retained<NSImageView>> {
    let data = NSData::initWithBase64EncodedString_options(
        NSData::alloc(),
        &ui::ns(&p.base64),
        NSDataBase64DecodingOptions::IgnoreUnknownCharacters,
    )?;
    let image = NSImage::initWithData(NSImage::alloc(), &data)?;
    let s = image.size();
    let by = (size / s.width.max(s.height).max(1.0)).min(1.0);
    image.setSize(NSSize::new(s.width * by, s.height * by));
    Some(NSImageView::imageViewWithImage(&image, ui::mtm()))
}

/// The camera in words.
fn describe(c: &Camera) -> String {
    let three = |v: [f64; 3]| format!("[{:.2}, {:.2}, {:.2}]", v[0], v[1], v[2]);
    format!(
        "[Viewport Camera Metadata]\n- Translation (vpt): {}\n- Rotation (vpr): {}\n- Distance (vpd): {:.2}\n- Field of View (vpf): {:.2}\n- Projection: {}\n- Dimensions: {}x{}",
        three(c.translation()),
        three(c.rotation()),
        c.distance,
        c.fov,
        if c.projection == Projection::Orthogonal { "ORTHOGONAL" } else { "PERSPECTIVE" },
        c.width,
        c.height,
    )
}

/// What the user sees of a tool: a title and more.
fn describe_use(name: &str, result: &str) -> (String, String) {
    let title = match name {
        "get_editor_code" => {
            let text = tr("Tool: get_editor_code\nResult: Read %1 lines.").replace("%1", &result.lines().count().to_string());
            return (tr("Inspected current code"), text);
        }
        "set_editor_code" => tr("Applied code changes"),
        "trigger_preview" => tr("Triggered render preview"),
        "get_viewport" => tr("Inspected 3D Viewport"),
        "set_camera" => tr("Adjusted Camera View"),
        _ => tr("Executed tool: %1").replace("%1", name),
    };
    (title, format!("Tool: {name}\nResult: {result}"))
}

impl Chat {
    pub fn new(window: Weak<Window>) -> Rc<Chat> {
        let chat = Rc::new_cyclic(|me: &Weak<Chat>| {
            let call = |f: fn(&Chat)| {
                let me = me.clone();
                move || {
                    if let Some(c) = me.upgrade() {
                        f(&c);
                    }
                }
            };
            let list = ui::column(&[]);
            list.setSpacing(8.0);
            ui::inset(&list, 8.0);
            let scroll = ui::scrolling(&list);

            let menu = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(ui::mtm()), NSRect::ZERO, true);
            let entries = ui::menu("");
            // The first entry is what the button shows.
            entries.addItem(&ui::menu_item("☰", "", NSEventModifierFlags::empty()));
            for (title, f) in [("Export Chat...", Chat::export as fn(&Chat)), ("Import Chat...", Chat::import)] {
                ui::add_item(&entries, &tr(title), true, call(f));
            }
            entries.addItem(&NSMenuItem::separatorItem(ui::mtm()));
            ui::add_item(&entries, &tr("Copy as Markdown"), true, call(Chat::copy));
            menu.setMenu(Some(&entries));
            menu.setToolTip(Some(&ui::ns(&tr("Chat options"))));
            let clear = ui::button("Clear", call(Chat::clear));
            clear.setToolTip(Some(&ui::ns(&tr("Clear chat history"))));
            let head = ui::row(&[&ui::heading("AI Assistant"), &ui::spacer(), &menu, &clear]);

            let banner = ui::row(&[
                &ui::heading("AI proposed code changes:"),
                &ui::button("Review & Apply", call(Chat::review)),
                &ui::button("Discard", call(Chat::discard)),
            ]);
            banner.setHidden(true);
            let pictures = ui::row(&[]);
            pictures.setHidden(true);

            let look = ui::button("Analyze Screen", call(Chat::attach_view));
            look.setToolTip(Some(&ui::ns(&tr("Grab active 3D viewport frame and camera metadata"))));
            let attach = ui::button("Attach Image", call(Chat::attach_file));
            attach.setToolTip(Some(&ui::ns(&tr("Attach local image file"))));
            let agentic = ui::check("Agentic", true, |_| {});
            agentic.setToolTip(Some(&ui::ns(&tr("Agentic mode: allow the AI to call tools in multiple automatic turns per request"))));
            let send = ui::button("Send", call(Chat::send_or_stop));
            let foot = ui::row(&[&look, &attach, &agentic, &ui::spacer(), &send]);

            let view = ui::column(&[&head, &scroll, &banner, &pictures, &foot]);
            ui::inset(&view, 8.0);
            ui::stretch(&view, &[&head, &scroll, &banner, &pictures, &foot]);
            view.setDetachesHiddenViews(true);
            scroll.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Vertical);
            Chat {
                me: me.clone(),
                window,
                view,
                list,
                scroll,
                prompt: OnceCell::new(),
                send,
                clear,
                agentic,
                pictures,
                banner,
                history: RefCell::default(),
                attached: RefCell::default(),
                seen: RefCell::default(),
                running: RefCell::default(),
                proposed: RefCell::default(),
                preview_after: Cell::new(false),
                ticks: Cell::new(0),
                opened: Cell::new(false),
            }
        });
        let prompt = Prompt::alloc(ui::mtm()).set_ivars(chat.me.clone());
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(300.0, 70.0));
        let prompt: Retained<Prompt> = unsafe { msg_send![super(prompt), initWithFrame: frame] };
        prompt.setRichText(false);
        prompt.setAllowsUndo(true);
        prompt.setAutomaticQuoteSubstitutionEnabled(false);
        prompt.setAutomaticDashSubstitutionEnabled(false);
        prompt.setFont(Some(&ui::interface_font(0.0, false)));
        prompt.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        prompt.setMaxSize(NSSize::new(1e7, 1e7));
        prompt.setVerticallyResizable(true);
        let holder = NSScrollView::new(ui::mtm());
        holder.setHasVerticalScroller(true);
        holder.setAutohidesScrollers(true);
        holder.setBorderType(NSBorderType::BezelBorder);
        holder.setDocumentView(Some(&prompt));
        ui::height(&holder, 74.0);
        chat.view.insertArrangedSubview_atIndex(&holder, 4);
        ui::stretch(&chat.view, &[&holder]);
        let _ = chat.prompt.set(prompt);
        chat
    }

    /// Greets the user, once the panel is shown.
    pub fn open(&self) {
        if !self.opened.replace(true) {
            self.greet();
        }
    }

    fn greet(&self) {
        self.add(&crate::about::own(HELLO), false, &[]);
        self.write(&Profile::load().first_prompt());
    }

    fn written(&self) -> String {
        self.prompt.get().map_or(String::new(), |p| p.string().to_string())
    }

    fn write(&self, text: &str) {
        if let Some(p) = self.prompt.get() {
            p.setString(&ui::ns(text));
        }
    }

    // The conversation

    fn insert(&self, v: &NSView, before: Option<&NSView>) {
        let at = before.and_then(|b| self.list.arrangedSubviews().iter().position(|v| *v == *b));
        match at {
            Some(i) => self.list.insertArrangedSubview_atIndex(v, i as isize),
            None => self.list.addArrangedSubview(v),
        }
        ui::stretch(&self.list, &[v]);
        self.scroll_down();
    }

    fn scroll_down(&self) {
        let me = self.me.clone();
        // The new sizes are known a little later.
        ui::after(0.05, move || {
            if let Some(d) = me.upgrade().and_then(|c| c.scroll.documentView()) {
                let r = d.bounds();
                d.scrollRectToVisible(NSRect::new(NSPoint::new(0.0, r.size.height - 1.0), NSSize::new(1.0, 1.0)));
            }
        });
    }

    fn add(&self, text: &str, user: bool, pictures: &[Picture]) -> (Retained<NSView>, Retained<NSTextField>) {
        let label = NSTextField::wrappingLabelWithString(&ui::ns(text), ui::mtm());
        label.setSelectable(true);
        label.setFont(Some(&ui::interface_font(0.0, false)));
        label.setContentCompressionResistancePriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
        let inner = ui::column(&[&label]);
        ui::inset(&inner, 8.0);
        ui::stretch(&inner, &[&label]);
        let small: Vec<_> = pictures.iter().filter_map(|p| picture(p, 120.0)).collect();
        if !small.is_empty() {
            let row = ui::row(&[]);
            small.iter().for_each(|p| row.addArrangedSubview(p));
            inner.addArrangedSubview(&row);
        }
        let bubble = NSBox::new(ui::mtm());
        bubble.setBoxType(NSBoxType::Custom);
        bubble.setTitlePosition(NSTitlePosition::NoTitle);
        bubble.setBorderWidth(0.0);
        bubble.setCornerRadius(10.0);
        bubble.setContentViewMargins(NSSize::ZERO);
        if user {
            bubble.setFillColor(&NSColor::systemBlueColor());
            label.setTextColor(Some(&NSColor::whiteColor()));
        } else {
            bubble.setFillColor(&NSColor::quaternaryLabelColor());
        }
        if let Some(c) = bubble.contentView() {
            ui::fill(&c, &inner);
        }
        // What the user said keeps away from the left, the rest from the right.
        let holder = NSView::new(ui::mtm());
        bubble.setTranslatesAutoresizingMaskIntoConstraints(false);
        holder.addSubview(&bubble);
        let (left, right) = if user { (36.0, 0.0) } else { (0.0, 36.0) };
        for c in [
            bubble.topAnchor().constraintEqualToAnchor(&holder.topAnchor()),
            holder.bottomAnchor().constraintEqualToAnchor(&bubble.bottomAnchor()),
            bubble.leadingAnchor().constraintEqualToAnchor_constant(&holder.leadingAnchor(), left),
            holder.trailingAnchor().constraintEqualToAnchor_constant(&bubble.trailingAnchor(), right),
        ] {
            c.setActive(true);
        }
        self.insert(&holder, None);
        (holder, label)
    }

    /// Shows that a tool was used, together with others before it.
    fn show_use(&self, used: &mut Option<Used>, name: &str, result: &str, before: Option<&NSView>) {
        let (title, more) = describe_use(name, result);
        if let Some(u) = used {
            u.names.borrow_mut().push(title);
            u.title.setTitle(&ui::ns(&u.names.borrow().join(", ")));
            u.details.setStringValue(&ui::ns(&format!("{}\n\n{more}", u.details.stringValue())));
            return self.scroll_down();
        }
        let details = NSTextField::wrappingLabelWithString(&ui::ns(&more), ui::mtm());
        details.setSelectable(true);
        details.setFont(Some(&ui::interface_font(-2.0, false)));
        details.setContentCompressionResistancePriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
        details.setHidden(true);
        let weak = objc2::rc::Weak::new(&*details);
        let b = ui::button("", move || {
            if let Some(d) = weak.load() {
                d.setHidden(!d.isHidden());
            }
        });
        b.setTitle(&ui::ns(&title));
        b.setBezelStyle(NSBezelStyle::Toolbar);
        b.setControlSize(NSControlSize::Small);
        b.setContentCompressionResistancePriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
        let gear = NSImage::imageWithSystemSymbolName_accessibilityDescription(&ui::ns("gearshape"), None);
        b.setImage(gear.as_deref());
        b.setImagePosition(NSCellImagePosition::ImageLeading);
        let all = ui::column(&[&b, &details]);
        ui::stretch(&all, &[&details]);
        self.insert(&all, before);
        *used = Some(Used { title: b, details, names: RefCell::new(vec![title]) });
    }

    fn remove_all(&self) {
        for v in self.list.arrangedSubviews().iter() {
            v.removeFromSuperview();
        }
    }

    /// Shows a conversation from a file.
    fn rebuild(&self) {
        self.remove_all();
        let history = self.history.borrow();
        let mut used = None;
        for (i, m) in history.iter().enumerate() {
            let said = !m.content.is_empty() || !m.pictures.is_empty();
            if m.role == "user" || m.role == "assistant" && said {
                self.add(&m.content, m.role == "user", &m.pictures);
                used = None;
            }
            for c in &m.calls {
                let result = history[i + 1..].iter().find(|a| a.role == "tool" && a.answers == c.id);
                self.show_use(&mut used, &c.name, result.map_or("No response", |a| &a.content), None);
            }
        }
    }

    fn clear(&self) {
        if self.running.borrow().is_none() {
            self.remove_all();
            self.history.borrow_mut().clear();
            self.greet();
        }
    }

    // Asking

    fn send_or_stop(&self) {
        if self.running.borrow().is_some() { self.stop() } else { self.send() }
    }

    fn stop(&self) {
        let Some(r) = self.running.take() else { return };
        r.timer.invalidate();
        if r.said.is_empty() {
            r.bubble.removeFromSuperview();
        } else {
            r.label.setStringValue(&ui::ns(&format!("{}\n\n[Request Stopped by User]", r.said)));
        }
        self.answered(&r.said);
        self.ended();
    }

    /// Every call needs an answer, or the server refuses what comes next.
    fn answered(&self, said: &str) {
        let mut h = self.history.borrow_mut();
        let open: Vec<String> = match h.iter().rposition(|m| !m.calls.is_empty()) {
            Some(i) => {
                let done = |id: &String| h[i + 1..].iter().any(|m| m.answers == *id);
                h[i].calls.iter().map(|c| c.id.clone()).filter(|id| !done(id)).collect()
            }
            None => Vec::new(),
        };
        for id in open {
            h.push(Message { answers: id, ..Message::new("tool", "Stopped by the user.") });
        }
        if !said.is_empty() {
            h.push(Message::new("assistant", said));
        }
    }

    fn ended(&self) {
        self.send.setTitle(&ui::ns(&tr("Send")));
        self.clear.setEnabled(true);
        self.agentic.setEnabled(true);
        self.seen.take();
    }

    pub fn send(&self) {
        let text = self.written().trim().to_string();
        if text.is_empty() || self.running.borrow().is_some() {
            return;
        }
        if text.chars().count() > 100_000 {
            self.add(&tr("Error: Prompt size exceeds the limit of 100,000 characters. Please shorten your prompt."), false, &[]);
            return;
        }
        let profile = Profile::load();
        if self.attached.borrow().is_empty() && profile.attaches_view() {
            self.attached.borrow_mut().extend(self.view_picture(1024));
        }
        let pictures = self.attached.take();
        self.show_attached();
        self.write("");
        self.add(&text, true, &pictures);
        self.history.borrow_mut().push(Message { pictures, ..Message::new("user", &text) });
        let (bubble, label) = self.add(&tr("Thinking"), false, &[]);
        self.send.setTitle(&ui::ns(&tr("Stop")));
        self.clear.setEnabled(false);
        self.agentic.setEnabled(false);
        let me = self.me.clone();
        let timer = ui::timer(0.05, true, move || {
            if let Some(c) = me.upgrade() {
                c.tick();
            }
        });
        *self.running.borrow_mut() = Some(Running {
            stream: None,
            events: Arc::default(),
            timer,
            said: String::new(),
            bubble,
            label,
            turn: 0,
            calls: VecDeque::new(),
            used: None,
        });
        self.ask();
    }

    fn ask(&self) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let stream = Profile::load().ask(&self.history.borrow(), ui::checked(&self.agentic), events.clone());
        let failed = match stream {
            Ok(s) => {
                if let Some(r) = &mut *self.running.borrow_mut() {
                    (r.stream, r.events) = (Some(s), events);
                }
                None
            }
            Err(e) => Some(e),
        };
        if let Some(e) = failed {
            self.fail(&e);
        }
    }

    /// Looks for what has arrived.
    fn tick(&self) {
        let (events, new) = {
            let mut running = self.running.borrow_mut();
            let Some(r) = &mut *running else { return };
            let events = std::mem::take(&mut *r.events.lock().unwrap_or_else(|e| e.into_inner()));
            let before = r.said.len();
            for e in &events {
                if let Event::Text(t) = e {
                    r.said += t;
                }
            }
            if r.said.is_empty() {
                self.ticks.set(self.ticks.get() + 1);
                if self.ticks.get() % 8 == 0 {
                    let dots = ".".repeat(self.ticks.get() / 8 % 4);
                    r.label.setStringValue(&ui::ns(&format!("{}{dots}", tr("Thinking"))));
                }
            } else if r.said.len() != before {
                r.label.setStringValue(&ui::ns(&r.said));
            }
            (events, r.said.len() != before)
        };
        if new {
            self.scroll_down();
        }
        for e in events {
            match e {
                Event::Text(_) => {}
                Event::Failed(e) => return self.fail(&e),
                Event::Done(calls) => return self.said(calls),
            }
        }
    }

    fn fail(&self, error: &str) {
        let Some(r) = self.running.take() else { return };
        r.timer.invalidate();
        let text = ai::explain(error);
        if r.said.is_empty() {
            r.label.setStringValue(&ui::ns(&text));
        } else {
            self.add(&text, false, &[]);
        }
        self.answered(&r.said);
        self.ended();
    }

    /// The model has said all for now and may want something done.
    fn said(&self, calls: Vec<ToolCall>) {
        let calls: Vec<ToolCall> = calls.into_iter().filter(|c| !c.name.is_empty()).collect();
        if calls.is_empty() {
            return self.finish();
        }
        if let Some(r) = &mut *self.running.borrow_mut() {
            r.stream = None;
            r.calls = calls.iter().cloned().collect();
        }
        self.history.borrow_mut().push(Message { calls, ..Message::new("assistant", "") });
        self.next_tool();
    }

    fn next_tool(&self) {
        let call = match &mut *self.running.borrow_mut() {
            Some(r) => r.calls.pop_front(),
            // It was stopped meanwhile.
            None => return,
        };
        if let Some(c) = call {
            return self.use_tool(c);
        }
        if let Some(seen) = self.seen.take() {
            self.history.borrow_mut().push(seen);
        }
        let more = match &mut *self.running.borrow_mut() {
            Some(r) => {
                r.turn += 1;
                r.turn < Profile::load().turns(ui::checked(&self.agentic))
            }
            None => return,
        };
        if more { self.ask() } else { self.finish() }
    }

    fn used(&self, call: &ToolCall, result: String) {
        {
            let mut running = self.running.borrow_mut();
            let Some(r) = &mut *running else { return };
            let bubble = r.bubble.clone();
            self.show_use(&mut r.used, &call.name, &result, Some(&bubble));
        }
        self.history.borrow_mut().push(Message { answers: call.id.clone(), ..Message::new("tool", &result) });
        self.next_tool();
    }

    fn finish(&self) {
        let Some(r) = self.running.take() else { return };
        r.timer.invalidate();
        if r.said.is_empty() {
            r.bubble.removeFromSuperview();
        }
        self.answered(&r.said);
        if !ui::checked(&self.agentic) && self.proposed.borrow().is_none() {
            // Some models only show the code.
            if let Some(code) = ai::code_block(&r.said) {
                self.propose(code);
            }
        }
        self.ended();
    }

    // Tools

    fn use_tool(&self, call: ToolCall) {
        let Some(w) = self.window.upgrade() else { return };
        let arguments = json::parse(call.arguments.as_bytes()).unwrap_or(Json::Null);
        let limit = Profile::load().payload_limit();
        let result = match call.name.as_str() {
            "get_editor_code" => {
                let code = w.doc().code.contents();
                if code.len() > limit {
                    format!("Error: The active editor script is too large ({} bytes). The maximum allowed size for AI analysis is {limit} bytes. Please reduce the script size.", code.len())
                } else {
                    code
                }
            }
            "set_editor_code" => match ai::string(arguments.get("code")) {
                None => "Error: Missing required argument 'code'.".into(),
                Some(code) if code.len() > limit => {
                    format!("Error: Proposed code change is too large ({} bytes). The maximum allowed size is {limit} bytes.", code.len())
                }
                Some(code) if ui::checked(&self.agentic) => {
                    let d = w.doc();
                    d.code.set_contents(&code, false);
                    // Nobody has read this yet, and the assistant can run it.
                    d.trusted.set(None);
                    "Success: Code applied directly to the active editor.".into()
                }
                Some(code) => {
                    self.propose(&code);
                    "Success: Code change proposed for user review. The diff banner is now visible. Do NOT call trigger_preview — it will fire automatically after the user accepts.".into()
                }
            },
            "trigger_preview" if self.proposed.borrow().is_some() => {
                self.preview_after.set(true);
                "Postponed: Code changes are pending user review. The preview will fire automatically once the user accepts the diff.".into()
            }
            "trigger_preview" => {
                let me = self.me.clone();
                return w.preview_then(move |w| {
                    if let Some(c) = me.upgrade() {
                        c.previewed(w, &call);
                    }
                });
            }
            "get_viewport" => {
                let mut text = describe(&w.view().camera());
                if let Some(p) = self.view_picture(1024) {
                    if ui::checked(&self.agentic) {
                        self.remember_view("[Viewport snapshot from get_viewport]", p);
                        text += "\n(Viewport snapshot captured and will be included in the next model context.)";
                    } else {
                        self.attached.borrow_mut().push(p);
                        self.show_attached();
                        text += "\n(Captured viewport snapshot and attached to pending message context)";
                    }
                }
                text
            }
            "set_camera" => {
                let mut c = w.view().camera();
                aim(&mut c, &arguments);
                w.view().change(|old| *old = c.clone());
                format!("Success: Updated 3D viewport camera settings.\n{}", describe(&c))
            }
            name => format!("Error: Unknown tool name '{name}'."),
        };
        self.used(&call, result);
    }

    fn previewed(&self, w: &Window, call: &ToolCall) {
        if self.running.borrow().is_none() {
            return;
        }
        let [warnings, errors] = w.problems();
        let mut text = if errors > 0 {
            format!("Error: Compilation failed with {errors} error(s) and {warnings} warning(s).\n")
        } else if warnings > 0 {
            format!("Success with Warnings: Render completed with 0 errors and {warnings} warning(s).\n")
        } else {
            "Success: Render completed with 0 errors and 0 warnings.\n".into()
        };
        let recent = w.recent_lines(15);
        if !recent.is_empty() {
            text += &format!("Recent console output:\n{recent}\n");
        }
        if let Some(p) = self.view_picture(512) {
            self.remember_view("[Viewport snapshot after trigger_preview]", p);
            text += "\n(Viewport snapshot captured and attached for visual inspection.)";
        }
        self.used(call, text);
    }

    fn remember_view(&self, text: &str, p: Picture) {
        *self.seen.borrow_mut() = Some(Message { pictures: vec![p], ..Message::new("user", text) });
    }

    /// The 3D view, not larger than this.
    fn view_picture(&self, most: u32) -> Option<Picture> {
        let w = self.window.upgrade()?;
        let c = w.view().camera();
        let by = (f64::from(most) / f64::from(c.width.max(c.height).max(1) as u32)).min(1.0);
        let size = [c.width, c.height].map(|s| (f64::from(s as u32) * by).round().max(1.0) as u32);
        let png = w.view().image(Some(size)).ok()?.to_png().ok()?;
        Some(Picture { kind: "image/png".into(), base64: ai::base64(&png) })
    }

    // Pictures

    fn attach_view(&self) {
        let (Some(p), Some(w)) = (self.view_picture(1024), self.window.upgrade()) else {
            ui::ask("Viewport Error", "Failed to capture 3D viewport frame.", &["OK"], true);
            return;
        };
        self.attached.borrow_mut().push(p);
        self.show_attached();
        let (camera, old) = (describe(&w.view().camera()), self.written());
        if old.is_empty() {
            self.write(&format!("{camera}\n\nDescribe what you see in this 3D view: "));
        } else if !old.contains("[Viewport Camera Metadata]") {
            self.write(&format!("{camera}\n\n{old}"));
        }
    }

    fn attach_file(&self) {
        let Some(path) = ui::open_panel(false, false).into_iter().next() else { return };
        let kind = match path.rsplit('.').next().unwrap_or("").to_lowercase().as_str() {
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            _ => {
                ui::ask("File Error", "Only PNG, JPEG and WebP images can be attached.", &["OK"], true);
                return;
            }
        };
        match std::fs::read(&path) {
            Ok(data) => {
                self.attached.borrow_mut().push(Picture { kind: kind.into(), base64: ai::base64(&data) });
                self.show_attached();
            }
            Err(e) => {
                ui::ask("File Error", &format!("{path}: {e}"), &["OK"], true);
            }
        }
    }

    fn show_attached(&self) {
        for v in self.pictures.arrangedSubviews().iter() {
            v.removeFromSuperview();
        }
        let all = self.attached.borrow();
        for (i, p) in all.iter().enumerate() {
            let me = self.me.clone();
            let b = ui::button("✕", move || {
                if let Some(c) = me.upgrade() {
                    c.attached.borrow_mut().remove(i);
                    // This button goes away with the picture.
                    ui::later(move || c.show_attached());
                }
            });
            b.setToolTip(Some(&ui::ns(&tr("Remove attachment"))));
            b.setBezelStyle(NSBezelStyle::Toolbar);
            if let Some(v) = picture(p, 48.0) {
                self.pictures.addArrangedSubview(&v);
            }
            self.pictures.addArrangedSubview(&b);
        }
        self.pictures.addArrangedSubview(&ui::spacer());
        self.pictures.setHidden(all.is_empty());
    }

    // Changes for review

    fn propose(&self, code: &str) {
        let Some(w) = self.window.upgrade() else { return };
        *self.proposed.borrow_mut() = Some((Rc::downgrade(&w.doc()), code.into()));
        self.banner.setHidden(false);
    }

    fn discard(&self) {
        self.proposed.take();
        self.preview_after.set(false);
        self.banner.setHidden(true);
    }

    fn review(&self) {
        let Some((design, new)) = self.proposed.borrow().clone() else { return };
        // It may have been closed meanwhile.
        let Some(design) = design.upgrade() else { return self.discard() };
        // As it is now, so that nothing the user has typed since is lost unseen.
        let old = design.code.contents();
        let table = Table::new(&[("Current Code", 430.0), ("Proposed Code", 430.0)]);
        table.view.setAccessibilityLabel(Some(&ui::ns(&tr("Changes"))));
        let font = ui::font(ui::MONO, 11.0);
        let changes = ai::compare(&old, &new);
        let rows = changes.iter().map(|c| match c {
            Change::Same(l) => vec![l.to_string(), l.to_string()],
            Change::Old(l) => vec![l.to_string(), String::new()],
            Change::New(l) => vec![String::new(), l.to_string()],
        });
        let looks = changes.iter().map(|c| {
            let back = match c {
                Change::Same(_) => None,
                Change::Old(_) => Some(NSColor::systemRedColor()),
                Change::New(_) => Some(NSColor::systemGreenColor()),
            };
            Look { font: Some(font.clone()), back: back.map(|b| b.colorWithAlphaComponent(0.25)), ..Look::default() }
        });
        table.set(rows.collect(), looks.collect());
        ui::width(&table.scroll, 880.0);
        ui::height(&table.scroll, 420.0);
        let about = ui::note("The AI assistant has proposed the following changes. Deletions are shown on the left (red), and additions on the right (green).");
        let preview = ui::check("Trigger preview after applying", true, |_| {});
        let all = ui::column(&[&about, &table.scroll, &preview]);
        ui::stretch(&all, &[&table.scroll]);
        match ui::dialog("Review Code Changes", &all, &["Apply Changes", "Discard Changes", "Cancel"]) {
            0 => {
                let wanted = self.preview_after.get() || ui::checked(&preview);
                self.discard();
                design.code.set_contents(&new, false);
                if let Some(w) = self.window.upgrade().filter(|w| wanted && Rc::ptr_eq(&w.doc(), &design)) {
                    w.run(Action::Preview);
                }
            }
            1 => self.discard(),
            _ => {}
        }
    }

    // Files

    fn export(&self) {
        let Some(path) = ui::save_panel(&tr("Export Chat History"), "chat.json") else { return };
        let f = NSDateFormatter::new();
        f.setLocale(Some(&NSLocale::localeWithLocaleIdentifier(&ui::ns("en_US_POSIX"))));
        f.setDateFormat(Some(&ui::ns("yyyy-MM-dd'T'HH:mm:ss")));
        let when = f.stringFromDate(&NSDate::now()).to_string();
        if let Err(e) = std::fs::write(&path, ai::export(&self.history.borrow(), &when)) {
            ui::ask("Export Warning", &format!("{path}: {e}"), &["OK"], true);
        }
    }

    fn import(&self) {
        if self.running.borrow().is_some() {
            return;
        }
        let Some(path) = ui::open_panel(false, false).into_iter().next() else { return };
        let read = std::fs::read(&path).map_err(|e| e.to_string()).and_then(|f| ai::import(&f));
        match read {
            Ok((history, bad)) => {
                *self.history.borrow_mut() = history;
                self.rebuild();
                if bad > 0 {
                    let text = tr("Imported chat history with warnings: %1 invalid entries were skipped.");
                    ui::ask("Import Warning", &text.replace("%1", &bad.to_string()), &["OK"], true);
                }
            }
            Err(e) => {
                ui::ask("Import Warning", &e, &["OK"], true);
            }
        }
    }

    fn copy(&self) {
        ui::copy(&ai::markdown(&self.history.borrow()));
    }
}

/// Moves the camera as the model wants. What makes no sense is left out.
fn aim(c: &mut Camera, to: &Json) {
    let number = |j: Option<&Json>| match j {
        Some(Json::Number(v, _)) if v.is_finite() => Some(*v),
        _ => None,
    };
    let three = |key: &str| match to.get(key) {
        Some(Json::Array(a)) if a.len() == 3 => {
            let v: Vec<f64> = a.iter().filter_map(|j| number(Some(j))).collect();
            <[f64; 3]>::try_from(v).ok()
        }
        _ => None,
    };
    if let Some(v) = three("vpt") {
        c.set_translation(v);
    }
    if let Some(v) = three("vpr") {
        c.set_rotation(v);
    }
    if let Some(v) = number(to.get("vpd")).filter(|v| *v > 0.0) {
        c.distance = v;
    }
    if let Some(v) = number(to.get("vpf")).filter(|v| (0.0..180.0).contains(v) && *v > 0.0) {
        c.fov = v;
    }
    match ai::string(to.get("projection")).unwrap_or_default().to_lowercase().as_str() {
        "ortho" | "orthogonal" => c.projection = Projection::Orthogonal,
        "perspective" => c.projection = Projection::Perspective,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aims() {
        let mut c = Camera::default();
        let start = c.clone();
        aim(&mut c, &json::parse(br#"{"vpt":[1,2],"vpd":-5,"vpf":"x"}"#).unwrap());
        assert_eq!((c.translation(), c.distance, c.fov), (start.translation(), start.distance, start.fov));
        aim(&mut c, &json::parse(br#"{"vpt":[1,2,3],"vpr":[90,0,0],"vpd":50,"projection":"ortho"}"#).unwrap());
        assert_eq!((c.translation(), c.distance), ([1.0, 2.0, 3.0], 50.0));
        assert!(c.projection == Projection::Orthogonal);
        assert!(describe(&c).contains("vpr): [90.00, 0.00, 0.00]"), "{}", describe(&c));
    }
}
