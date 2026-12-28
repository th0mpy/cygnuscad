//! The code editor: a text view with colours, line numbers, folding,
//! bookmarks, completion and editing of numbers.

use crate::edit::{self, Template};
use crate::engine::Control;
use crate::highlight::{self, Token};
use crate::i18n::tr;
use crate::notes::{self, Note};
use crate::swatch::{self, Swatches};
use crate::table::{Look, Table};
use crate::theme::Theme;
use crate::{look, panels, settings, ui, view3d};
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;
use std::rc::Rc;

pub enum Event {
    Changed,
    /// The caret moved.
    Moved,
    /// A number was changed with the keyboard or the mouse wheel.
    Tuned,
    Files(Vec<String>),
    Open(String),
}

/// A value in the text while a control changes it. All of it is undone at once.
struct Dial {
    name: String,
    start: usize,
    old: String,
    new: RefCell<String>,
    last: Cell<std::time::Instant>,
}

/// Something marked behind the text.
#[derive(Clone)]
struct Patch {
    range: Range<usize>,
    color: Retained<NSColor>,
}

pub struct State {
    undo: Retained<NSUndoManager>,
    theme: RefCell<Theme>,
    text: RefCell<Vec<u16>>,
    tokens: RefCell<Vec<Token>>,
    starts: RefCell<Vec<usize>>,
    folds: RefCell<Vec<(usize, usize)>>,
    /// First and last line of the parts that are folded.
    folded: RefCell<BTreeSet<(usize, usize)>>,
    /// Lines with a bookmark.
    bookmarks: RefCell<BTreeSet<usize>>,
    /// The place of an error, and its line.
    error: Cell<Option<usize>>,
    /// Shown below their lines.
    notes: RefCell<Vec<Note>>,
    braces: RefCell<Vec<Patch>>,
    shown: RefCell<Vec<Patch>>,
    names: RefCell<Vec<String>>,
    folders: RefCell<Vec<String>>,
    links: RefCell<Vec<(Range<usize>, String)>>,
    popup: RefCell<Option<Popup>>,
    tip: RefCell<Option<Retained<NSPanel>>>,
    handler: RefCell<Option<Box<dyn Fn(Event)>>>,
    gutter: RefCell<Option<Retained<Gutter>>>,
    wheel: Cell<f64>,
    changing: Cell<bool>,
    /// The value that a control changes just now.
    dial: RefCell<Option<Rc<Dial>>>,
    /// A value here has just been changed by a control, and when.
    dialed: Cell<Option<(usize, std::time::Instant)>>,
    /// Where text was replaced since it was coloured.
    replaced: Cell<Range<usize>>,
    /// How wrapped lines go on, unless it is the same for all.
    wraps: RefCell<Option<Wraps>>,
}

struct Wraps {
    base: Retained<NSMutableParagraphStyle>,
    /// The width of a letter, letters to a tab, and how many to go further in.
    space: f64,
    tab: usize,
    more: usize,
    /// By the letters in front.
    known: HashMap<usize, Retained<NSMutableParagraphStyle>>,
}

/// How many letters wide the space before a line is.
fn leading(text: &[u16], tab: usize) -> usize {
    let mut width = 0;
    for c in text {
        match c {
            32 => width += 1,
            9 => width += tab - width % tab,
            _ => break,
        }
    }
    width
}

enum Offer {
    Words(Table),
    Colors(Retained<Swatches>),
}

/// The list of words to complete with, or of colours.
struct Popup {
    panel: Retained<NSPanel>,
    offer: Offer,
    /// What a colour or a font takes the place of.
    range: Option<Range<usize>>,
    typed: usize,
    templates: Vec<Template>,
}

const NOTHING: Range<usize> = usize::MAX..0;

define_class!(
    #[unsafe(super(NSTextView, NSText, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADCodeView"]
    #[ivars = State]
    pub struct CodeView;

    unsafe impl NSObjectProtocol for CodeView {}

impl CodeView {
        #[unsafe(method_id(undoManager))]
        fn undo_manager(&self) -> Option<Retained<NSUndoManager>> {
            Some(self.ivars().undo.clone())
        }

        #[unsafe(method(didChangeText))]
        fn did_change_text(&self) {
            let _: () = unsafe { msg_send![super(self), didChangeText] };
            self.changed();
        }

        #[unsafe(method(shouldChangeTextInRange:replacementString:))]
        fn should_change(&self, range: NSRange, text: Option<&NSString>) -> bool {
            let end = range.location + text.map_or(range.length, |t| t.length());
            let before = self.ivars().replaced.replace(NOTHING);
            self.ivars().replaced.set(before.start.min(range.location)..before.end.max(end));
            unsafe { msg_send![super(self), shouldChangeTextInRange: range, replacementString: text] }
        }

        #[unsafe(method(setSelectedRanges:affinity:stillSelecting:))]
        fn set_selected_ranges(&self, ranges: &NSArray<NSValue>, affinity: NSSelectionAffinity, still: bool) {
            let _: () = unsafe {
                msg_send![super(self), setSelectedRanges: ranges, affinity: affinity, stillSelecting: still]
            };
            if !still {
                self.caret_moved();
            }
        }

        #[unsafe(method(insertText:replacementRange:))]
        fn insert_text(&self, text: &AnyObject, range: NSRange) {
            let _: () = unsafe { msg_send![super(self), insertText: text, replacementRange: range] };
            self.offer(false);
        }

        #[unsafe(method(deleteBackward:))]
        fn delete_backward(&self, sender: Option<&AnyObject>) {
            let unindent = settings::flag("editor/backspaceUnindents") && self.unindent_before_caret();
            if !unindent {
                let _: () = unsafe { msg_send![super(self), deleteBackward: sender] };
            }
            if self.ivars().popup.borrow().is_some() {
                self.offer(false);
            }
        }

        #[unsafe(method(insertNewline:))]
        fn insert_newline(&self, _: Option<&AnyObject>) {
            let indent = if settings::flag("editor/autoIndent") { self.indent_at_caret() } else { String::new() };
            self.replace(self.selection(), &format!("\n{indent}"));
        }

        #[unsafe(method(insertTab:))]
        fn insert_tab(&self, _: Option<&AnyObject>) {
            let selection = self.selection();
            let lines = self.line_of(selection.start) != self.line_of(selection.end);
            if lines || settings::text("editor/tabKeyFunction") == "Indent" {
                self.tab();
            } else {
                self.replace(selection, "\t");
            }
        }

        #[unsafe(method(insertBacktab:))]
        fn insert_backtab(&self, _: Option<&AnyObject>) {
            self.indent(false);
        }

        #[unsafe(method(cancelOperation:))]
        fn cancel_operation(&self, _: Option<&AnyObject>) {
            self.close_popup();
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            if !self.special_key(e) {
                let _: () = unsafe { msg_send![super(self), keyDown: e] };
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            self.close_popup();
            let place = self.convertPoint_fromView(e.locationInWindow(), None);
            if let Some(i) = self.note_at(place) {
                return self.accept_fix(i);
            }
            if e.modifierFlags().contains(NSEventModifierFlags::Command) {
                let p = self.convertPoint_fromView(e.locationInWindow(), None);
                let at = self.characterIndexForInsertionAtPoint(p);
                let link = self.ivars().links.borrow().iter().find(|l| l.0.contains(&at)).map(|l| l.1.clone());
                if let Some(path) = link {
                    return self.tell(Event::Open(path));
                }
            }
            let _: () = unsafe { msg_send![super(self), mouseDown: e] };
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, e: &NSEvent) {
            self.close_popup();
            let keys = e.modifierFlags();
            let key = match settings::text("editor/modifierNumberScrollWheel").as_str() {
                "Alt" => keys.contains(NSEventModifierFlags::Option),
                "Left Mouse Button" => NSEvent::pressedMouseButtons() & 1 == 1,
                _ => keys.contains(NSEventModifierFlags::Option) || NSEvent::pressedMouseButtons() & 1 == 1,
            };
            let step = |size: f64| {
                let total = self.ivars().wheel.get() + e.scrollingDeltaY();
                self.ivars().wheel.set(if total.abs() >= size { 0.0 } else { total });
                (total.abs() >= size).then_some(total > 0.0)
            };
            let size = if e.hasPreciseScrollingDeltas() { 12.0 } else { 0.1 };
            if key && settings::flag("editor/enableNumberScrollWheel") {
                if let Some(up) = step(size) {
                    self.tune(up);
                }
            } else if keys.contains(NSEventModifierFlags::Command) && settings::flag("editor/ctrlmousewheelzoom") {
                if let Some(up) = step(size) {
                    self.zoom(if up { 1.0 } else { -1.0 });
                }
            } else {
                let _: () = unsafe { msg_send![super(self), scrollWheel: e] };
            }
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign(&self) -> bool {
            self.close_popup();
            unsafe { msg_send![super(self), resignFirstResponder] }
        }

        #[unsafe(method(drawViewBackgroundInRect:))]
        fn draw_background(&self, rect: NSRect) {
            let _: () = unsafe { msg_send![super(self), drawViewBackgroundInRect: rect] };
            self.draw_patches();
        }

        #[unsafe(method(updateDragTypeRegistration))]
        fn update_drag_types(&self) {
            let _: () = unsafe { msg_send![super(self), updateDragTypeRegistration] };
            // SAFETY: the type is a constant.
            self.registerForDraggedTypes(&NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]));
        }

        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            if view3d::dropped_files(&info.draggingPasteboard()).is_empty() {
                unsafe { msg_send![super(self), draggingEntered: info] }
            } else {
                NSDragOperation::Copy
            }
        }

        #[unsafe(method(draggingUpdated:))]
        fn dragging_updated(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            if view3d::dropped_files(&info.draggingPasteboard()).is_empty() {
                unsafe { msg_send![super(self), draggingUpdated: info] }
            } else {
                NSDragOperation::Copy
            }
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            let files = view3d::dropped_files(&info.draggingPasteboard());
            if files.is_empty() {
                return unsafe { msg_send![super(self), performDragOperation: info] };
            }
            self.tell(Event::Files(files));
            true
        }
    }

    unsafe impl NSLayoutManagerDelegate for CodeView {
        #[unsafe(method(layoutManager:shouldGenerateGlyphs:properties:characterIndexes:font:forGlyphRange:))]
        fn glyphs(
            &self, manager: &NSLayoutManager, glyphs: *const CGGlyph, properties: *const NSGlyphProperty,
            characters: *const NSUInteger, font: &NSFont, range: NSRange,
        ) -> NSUInteger {
            if self.ivars().folded.borrow().is_empty() {
                return 0;
            }
            // SAFETY: the arrays have as many entries as there are glyphs.
            let (old, places) = unsafe {
                (std::slice::from_raw_parts(properties, range.length), std::slice::from_raw_parts(characters, range.length))
            };
            let mut new = old.to_vec();
            let mut any = false;
            for (p, at) in new.iter_mut().zip(places) {
                if self.hidden(*at) {
                    // Line ends stay control characters, which take no room below.
                    let end = self.ivars().text.borrow().get(*at) == Some(&10);
                    *p = if end { NSGlyphProperty::ControlCharacter } else { NSGlyphProperty::Null };
                    any = true;
                }
            }
            if !any {
                return 0;
            }
            // SAFETY: all arrays are as long as the range says.
            unsafe {
                let _: () = msg_send![manager, setGlyphs: glyphs, properties: new.as_ptr(), characterIndexes: characters,
                    font: font, forGlyphRange: range];
            }
            range.length
        }

        #[unsafe(method(layoutManager:shouldUseAction:forControlCharacterAtIndex:))]
        fn control_action(&self, _: &NSLayoutManager, action: NSControlCharacterAction, at: NSUInteger) -> NSControlCharacterAction {
            if self.hidden(at) { NSControlCharacterAction::ZeroAdvancement } else { action }
        }

        /// The space before a line is no place to break it, as that would leave a row empty.
        #[unsafe(method(layoutManager:shouldBreakLineByWordBeforeCharacterAtIndex:))]
        fn may_break(&self, _: &NSLayoutManager, at: NSUInteger) -> bool {
            let text = self.ivars().text.borrow();
            text.get(..at).is_none_or(|t| !matches!(t.iter().rev().find(|c| !matches!(c, 9 | 32)), None | Some(10)))
        }

        /// Makes room for notes below their lines.
        #[unsafe(method(layoutManager:shouldSetLineFragmentRect:lineFragmentUsedRect:baselineOffset:inTextContainer:forGlyphRange:))]
        fn line_fragment(
            &self, manager: &NSLayoutManager, rect: *mut NSRect, _: *mut NSRect, _: *mut f64,
            container: &NSTextContainer, glyphs: NSRange,
        ) -> bool {
            let more = if self.ivars().notes.borrow().is_empty() {
                0.0
            } else {
                // SAFETY: no pointer is given.
                let r = unsafe { manager.characterRangeForGlyphRange_actualGlyphRange(glyphs, std::ptr::null_mut()) };
                self.room_for_notes(r.location..r.location + r.length, container)
            };
            if more > 0.0 {
                // SAFETY: the manager gives a place that can be changed.
                unsafe { (*rect).size.height += more };
            }
            more > 0.0
        }
    }
);

type CGGlyph = u16;

define_class!(
    /// Line numbers, bookmarks and the marks for folding.
    #[unsafe(super(NSRulerView, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADGutter"]
    pub struct Gutter;

    impl Gutter {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            if let Some(code) = self.code() {
                code.draw_gutter(self);
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            let Some(code) = self.code() else { return };
            let p = self.convertPoint_fromView(e.locationInWindow(), None);
            let line = code.line_of(code.characterIndexForInsertionAtPoint(NSPoint::new(1.0, self.convertPoint_toView(p, Some(&code)).y)));
            if p.x > self.bounds().size.width - FOLD_WIDTH {
                code.toggle_fold(line);
            } else {
                code.toggle_bookmark(line);
            }
        }
    }
);

const FOLD_WIDTH: f64 = 14.0;
/// Inside of the box of a note, and below it.
const NOTE_PAD: f64 = 5.0;
const NOTE_GAP: f64 = 5.0;

fn note_color(n: &Note) -> Retained<NSColor> {
    if n.error { NSColor::systemRedColor() } else { NSColor::systemOrangeColor() }
}

impl Gutter {
    fn code(&self) -> Option<Retained<CodeView>> {
        self.clientView()?.downcast::<CodeView>().ok()
    }
}

fn ns_range(r: &Range<usize>) -> NSRange {
    NSRange::new(r.start, r.len())
}

impl CodeView {
    /// The view, and the scroll view to put into a window.
    pub fn create(folders: Vec<String>) -> (Retained<CodeView>, Retained<NSScrollView>) {
        let state = State {
            undo: NSUndoManager::new(ui::mtm()),
            theme: RefCell::new(Theme::off()),
            text: RefCell::default(),
            tokens: RefCell::default(),
            starts: RefCell::new(vec![0]),
            folds: RefCell::default(),
            folded: RefCell::default(),
            bookmarks: RefCell::default(),
            error: Cell::new(None),
            notes: RefCell::default(),
            braces: RefCell::default(),
            shown: RefCell::default(),
            wraps: RefCell::default(),
            names: RefCell::default(),
            folders: RefCell::new(folders),
            links: RefCell::default(),
            popup: RefCell::default(),
            tip: RefCell::default(),
            handler: RefCell::default(),
            gutter: RefCell::default(),
            wheel: Cell::new(0.0),
            changing: Cell::new(false),
            dial: RefCell::default(),
            dialed: Cell::new(None),
            replaced: Cell::new(NOTHING),
        };
        let this = CodeView::alloc(ui::mtm()).set_ivars(state);
        let frame = NSRect::new(NSPoint::ZERO, NSSize::new(400.0, 400.0));
        let this: Retained<CodeView> = unsafe { msg_send![super(this), initWithFrame: frame] };
        // Asking for the layout manager chooses the kind that can hide lines.
        // SAFETY: the view is its own delegate and clears it by going away.
        if let Some(l) = unsafe { this.layoutManager() } {
            l.setDelegate(Some(ProtocolObject::from_ref(&*this)));
            l.setAllowsNonContiguousLayout(true);
        }
        this.setRichText(false);
        this.setImportsGraphics(false);
        this.setAllowsUndo(true);
        this.setUsesFindBar(false);
        this.setAutomaticQuoteSubstitutionEnabled(false);
        this.setAutomaticDashSubstitutionEnabled(false);
        this.setAutomaticTextReplacementEnabled(false);
        this.setAutomaticSpellingCorrectionEnabled(false);
        this.setAutomaticLinkDetectionEnabled(false);
        this.setAutomaticDataDetectionEnabled(false);
        this.setContinuousSpellCheckingEnabled(false);
        this.setGrammarCheckingEnabled(false);
        this.setAutomaticTextCompletionEnabled(false);
        this.setSmartInsertDeleteEnabled(false);
        // Since macOS 14
        if this.respondsToSelector(objc2::sel!(setInlinePredictionType:)) {
            this.setInlinePredictionType(NSTextInputTraitType::No);
        }
        this.setMinSize(NSSize::ZERO);
        this.setMaxSize(NSSize::new(1e7, 1e7));
        this.setVerticallyResizable(true);

        let scroll = NSScrollView::new(ui::mtm());
        scroll.setHasVerticalScroller(true);
        scroll.setHorizontalScrollElasticity(NSScrollElasticity::None);
        scroll.setAutohidesScrollers(true);
        scroll.setDocumentView(Some(&this));
        let gutter = Gutter::alloc(ui::mtm()).set_ivars(());
        let gutter: Retained<Gutter> = unsafe {
            msg_send![super(gutter), initWithScrollView: &*scroll, orientation: NSRulerOrientation::VerticalRuler]
        };
        gutter.setClientView(Some(&this));
        gutter.setClipsToBounds(true);
        scroll.setVerticalRulerView(Some(&gutter));
        scroll.setHasVerticalRuler(true);
        let clip = scroll.contentView();
        clip.setPostsBoundsChangedNotifications(true);
        let (weak, code) = (objc2::rc::Weak::new(&*gutter), objc2::rc::Weak::new(&*this));
        // SAFETY: the name is a constant.
        ui::observe(&clip, unsafe { NSViewBoundsDidChangeNotification }, objc2::sel!(boundsDidChange:), move || {
            if let (Some(g), Some(v)) = (weak.load(), code.load()) {
                g.setNeedsDisplay(true);
                v.fit_width();
            }
        });
        clip.setPostsFrameChangedNotifications(true);
        let weak = objc2::rc::Weak::new(&*this);
        // SAFETY: the name is a constant.
        ui::observe(&clip, unsafe { NSViewFrameDidChangeNotification }, objc2::sel!(frameDidChange:), move || {
            if let Some(v) = weak.load() {
                v.fit_width();
            }
        });
        *this.ivars().gutter.borrow_mut() = Some(gutter);
        this.apply_settings();
        (this, scroll)
    }

    pub fn on_event(&self, f: impl Fn(Event) + 'static) {
        *self.ivars().handler.borrow_mut() = Some(Box::new(f));
    }

    fn tell(&self, e: Event) {
        if let Some(f) = &*self.ivars().handler.borrow() {
            f(e);
        }
    }

    /// Reads the preferences again.
    pub fn apply_settings(&self) {
        let theme = Theme::chosen();
        let size = settings::number("editor/fontsize").clamp(4.0, 200.0);
        let font = ui::font(&settings::text("editor/fontfamily"), size);
        let paper = if theme.is_automatic() { NSColor::clearColor() } else { theme.paper() };
        self.setBackgroundColor(&paper);
        if let Some(s) = self.enclosingScrollView() {
            s.setDrawsBackground(false);
        }
        self.setTextColor(Some(&theme.text()));
        self.setInsertionPointColor(Some(&theme.caret()));
        self.setFont(Some(&font));

        // SAFETY: the selection's attributes have the types that belong to the names.
        unsafe {
            let space = ui::styled(" ", &font, None, None).size().width;
            let style = NSMutableParagraphStyle::new();
            style.setTabStops(Some(&NSArray::new()));
            style.setDefaultTabInterval(space * settings::number("editor/tabWidth").max(1.0));
            let wrap = settings::text("editor/lineWrap");
            if wrap == "Char" {
                style.setLineBreakMode(NSLineBreakMode::ByCharWrapping);
            }
            let indent = settings::number("editor/lineWrapIndentation").clamp(0.0, 100.0);
            let kind = settings::text("editor/lineWrapIndentationStyle");
            let more = match kind.as_str() {
                "Same" => Some(0),
                "Indented" => Some(settings::number("editor/indentationWidth").clamp(0.0, 32.0) as usize),
                _ => {
                    style.setHeadIndent(space * indent);
                    None
                }
            };
            self.setDefaultParagraphStyle(Some(&style));
            let typing = NSMutableDictionary::<NSString, AnyObject>::new();
            typing.setObject_forKey(&**font, ProtocolObject::from_ref(NSFontAttributeName));
            typing.setObject_forKey(&*theme.text(), ProtocolObject::from_ref(NSForegroundColorAttributeName));
            typing.setObject_forKey(&**style, ProtocolObject::from_ref(NSParagraphStyleAttributeName));
            self.setTypingAttributes(&typing);
            if let Some(s) = self.textStorage() {
                let all = NSRange::new(0, s.length());
                s.addAttribute_value_range(NSParagraphStyleAttributeName, &style, all);
            }
            let tab = settings::number("editor/tabWidth").max(1.0) as usize;
            *self.ivars().wraps.borrow_mut() = more.map(|more| Wraps { base: style, space, tab, more, known: HashMap::new() });
            self.indent_wrapped(0..usize::MAX);
            if let (Some(back), Some(front)) = (theme.color("selection-background"), theme.color("selection-foreground")) {
                let selected = NSMutableDictionary::<NSString, AnyObject>::new();
                selected.setObject_forKey(&*back, ProtocolObject::from_ref(NSBackgroundColorAttributeName));
                selected.setObject_forKey(&*front, ProtocolObject::from_ref(NSForegroundColorAttributeName));
                self.setSelectedTextAttributes(&selected);
            }
            if let Some(l) = self.layoutManager() {
                l.setShowsInvisibleCharacters(settings::text("editor/showWhitespaces") != "Never");
            }
        }
        *self.ivars().theme.borrow_mut() = theme;
        if let Some(s) = self.enclosingScrollView() {
            s.setRulersVisible(true);
        }
        self.color(0..usize::MAX);
        self.size_gutter();
        self.fit_width();
        self.caret_moved();
        self.setNeedsDisplay(true);
    }

    /// What is wrapped goes on below the first word of its line, or further in.
    fn indent_wrapped(&self, r: Range<usize>) {
        let s = self.ivars();
        let mut wraps = s.wraps.borrow_mut();
        // SAFETY: the attribute is a paragraph style, as its name says.
        let (Some(w), Some(storage)) = (&mut *wraps, unsafe { self.textStorage() }) else { return };
        let (text, starts) = (s.text.borrow(), s.starts.borrow());
        let end = r.end.min(text.len());
        let first = starts.partition_point(|l| *l <= r.start).max(1) - 1;
        storage.beginEditing();
        let mut line = first;
        while line < starts.len() && starts[line] <= end {
            let from = starts[line];
            let depth = leading(&text[from..], w.tab);
            // Neighbours with the same style get it together.
            while line + 1 < starts.len() && starts[line + 1] <= end && leading(&text[starts[line + 1]..], w.tab) == depth {
                line += 1;
            }
            line += 1;
            let to = starts.get(line).copied().unwrap_or(text.len());
            let (base, by) = (&w.base, w.space * (depth.min(40) + w.more) as f64);
            let style = w.known.entry(depth).or_insert_with(|| {
                let style = base.mutableCopy();
                style.setHeadIndent(by);
                style
            });
            if to > from {
                unsafe { storage.addAttribute_value_range(NSParagraphStyleAttributeName, style, ns_range(&(from..to))) };
            }
        }
        storage.endEditing();
    }

    /// Long lines end where the visible part does, if they are wrapped.
    fn fit_width(&self) {
        let wraps = settings::text("editor/lineWrap") != "None";
        // SAFETY: the container belongs to this view.
        let (Some(container), Some(scroll)) = (unsafe { self.textContainer() }, self.enclosingScrollView()) else { return };
        container.setWidthTracksTextView(wraps);
        self.setHorizontallyResizable(!wraps);
        // The gutter lies above the left part.
        let clip = scroll.contentView();
        let (bounds, inset) = (clip.bounds(), clip.contentInsets());
        let (width, height) = (bounds.size.width - inset.left - inset.right, bounds.size.height);
        scroll.setHasHorizontalScroller(!wraps);
        if wraps {
            let now = self.frame().size;
            if now.width != width || now.height < height {
                self.setMinSize(NSSize::new(0.0, height));
                self.setFrameSize(NSSize::new(width, now.height.max(height)));
            }
            if bounds.origin.x != -inset.left {
                clip.scrollToPoint(NSPoint::new(-inset.left, bounds.origin.y));
                scroll.reflectScrolledClipView(&clip);
            }
        } else {
            self.setMinSize(NSSize::new(width, height));
            container.setContainerSize(NSSize::new(1e7, 1e7));
        }
    }

    pub fn contents(&self) -> String {
        self.string().to_string()
    }

    /// Replaces everything, also what could be undone if `fresh`.
    pub fn set_contents(&self, text: &str, fresh: bool) {
        self.ivars().folded.borrow_mut().clear();
        if fresh {
            self.ivars().bookmarks.borrow_mut().clear();
            self.ivars().notes.borrow_mut().clear();
            self.setString(&ui::ns(text));
            self.changed();
            self.indent_wrapped(0..usize::MAX);
            self.ivars().undo.removeAllActions();
            self.select(0..0);
        } else {
            let at = self.selection();
            self.replace(0..self.length(), text);
            let end = self.length();
            self.select(at.start.min(end)..at.end.min(end));
        }
    }

    fn length(&self) -> usize {
        self.ivars().text.borrow().len()
    }

    pub fn selection(&self) -> Range<usize> {
        let r = {
            let v: &NSTextView = self;
            NSTextInputClient::selectedRange(v)
        };
        // In the middle of a change the selection may be ahead of the text.
        let end = self.length();
        r.location.min(end)..(r.location.min(end) + r.length).min(end)
    }

    pub fn select(&self, r: Range<usize>) {
        self.setSelectedRange(ns_range(&r));
    }

    /// Selects something, unfolds it and scrolls to it.
    pub fn reveal(&self, r: Range<usize>) {
        let end = self.length();
        let r = r.start.min(end)..r.end.min(end);
        let lines = self.line_of(r.start)..=self.line_of(r.end);
        let hides = |f: &(usize, usize)| lines.clone().any(|l| f.0 < l && l <= f.1);
        let hidden: Vec<_> = self.ivars().folded.borrow().iter().filter(|f| hides(f)).copied().collect();
        if !hidden.is_empty() {
            self.ivars().folded.borrow_mut().retain(|f| !hidden.contains(f));
            self.lay_out_again();
        }
        self.select(r.clone());
        self.scrollRangeToVisible(ns_range(&r));
    }

    /// Goes to a line and column, both from 1.
    pub fn go_to(&self, place: [usize; 2]) {
        let at = edit::position(&self.ivars().text.borrow(), place);
        self.reveal(at..at);
        if let Some(w) = self.window() {
            w.makeFirstResponder(Some(self));
        }
    }

    /// Replaces a part in a way that can be undone.
    pub fn replace(&self, r: Range<usize>, text: &str) {
        let (range, text) = (ns_range(&r), ui::ns(text));
        if self.shouldChangeTextInRange_replacementString(range, Some(&text)) {
            if let Some(s) = unsafe { self.textStorage() } {
                s.replaceCharactersInRange_withString(range, &text);
                // SAFETY: these are the attributes of this very view.
                unsafe {
                    s.setAttributes_range(Some(&self.typingAttributes()), NSRange::new(r.start, text.length()));
                }
            }
            self.didChangeText();
        }
    }

    pub fn insert(&self, text: &str) {
        self.replace(self.selection(), text);
    }

    pub fn line_of(&self, at: usize) -> usize {
        self.ivars().starts.borrow().partition_point(|s| *s <= at).max(1) - 1
    }

    /// Without its line end.
    fn line_range(&self, line: usize) -> Range<usize> {
        let starts = self.ivars().starts.borrow();
        starts[line]..starts.get(line + 1).map_or(self.length(), |s| s - 1)
    }

    /// Everything that depends on the text.
    fn changed(&self) {
        let s = self.ivars();
        let new: Vec<u16> = self.string().to_string().encode_utf16().collect();
        let old = s.text.replace(new);
        let text = s.text.borrow();
        let first = old.iter().zip(text.iter()).take_while(|(a, b)| a == b).count();
        let same = old[first..].iter().rev().zip(text[first..].iter().rev()).take_while(|(a, b)| a == b).count();
        let (removed, added) = (&old[first..old.len() - same], &text[first..text.len() - same]);
        let newlines = |t: &[u16]| t.iter().filter(|c| **c == 10).count();
        let (gone, more) = (newlines(removed), newlines(added));

        let at = s.starts.borrow().partition_point(|l| *l <= first).max(1) - 1;
        if gone != more {
            // Marks of lines after the change move with them.
            let moved = |line: usize| if line > at { (line + more).checked_sub(gone).filter(|l| *l > at) } else { Some(line) };
            s.bookmarks.replace_with(|b| b.iter().filter_map(|l| moved(*l)).collect());
            s.folded.replace_with(|f| f.iter().filter_map(|f| Some((moved(f.0)?, moved(f.1)?))).collect());
        }
        let kept = notes::keep(&s.notes.borrow(), at, gone, more);
        let tokens = highlight::tokens(&text);
        s.starts.replace(highlight::line_starts(&text));
        let folds = highlight::folds(&text, &tokens, &s.starts.borrow());
        s.folded.borrow_mut().retain(|f| folds.contains(f));
        s.folds.replace(folds);

        // Colours move with the text, so only what became different needs new ones.
        let old = s.tokens.replace(tokens);
        let tokens = s.tokens.borrow();
        let shift = added.len() as isize - removed.len() as isize;
        let start = old.iter().zip(tokens.iter()).take_while(|(a, b)| a == b && b.range.end < first).count();
        let equal = |(a, b): &(&Token, &Token)| {
            a.style == b.style
                && a.range.start as isize + shift == b.range.start as isize
                && a.range.end as isize + shift == b.range.end as isize
                && b.range.start > first + added.len()
        };
        let end = old[start..].iter().rev().zip(tokens[start..].iter().rev()).take_while(equal).count();
        let from = if start > 0 { tokens[start - 1].range.end } else { 0 };
        let to = if end > 0 { tokens[tokens.len() - end].range.start } else { usize::MAX };
        let touched = first..first + added.len();
        drop((tokens, text));
        self.indent_wrapped(touched);
        // Text that was replaced by the same has lost its colours too.
        let replaced = s.replaced.replace(NOTHING);
        let (from, to) = (from.min(replaced.start), to.max(replaced.end));
        s.error.set(None);
        s.links.borrow_mut().clear();
        s.shown.borrow_mut().clear();
        self.color(from..to);
        self.set_notes(kept);
        self.size_gutter();
        self.caret_moved();
        if !s.changing.get() {
            self.tell(Event::Changed);
        }
    }

    fn color(&self, r: Range<usize>) {
        let s = self.ivars();
        let r = r.start.min(self.length())..r.end.min(self.length());
        // SAFETY: the attribute is a colour, as its name says.
        unsafe {
            let Some(l) = self.layoutManager() else { return };
            l.removeTemporaryAttribute_forCharacterRange(NSForegroundColorAttributeName, ns_range(&r));
            let theme = s.theme.borrow();
            let mut colors = HashMap::new();
            let tokens = s.tokens.borrow();
            let first = tokens.partition_point(|t| t.range.end <= r.start);
            for t in tokens[first..].iter().take_while(|t| t.range.start < r.end) {
                let color = colors.entry(t.style as u8).or_insert_with(|| theme.style(t.style));
                if let Some(c) = color {
                    l.addTemporaryAttribute_value_forCharacterRange(NSForegroundColorAttributeName, c, ns_range(&t.range));
                }
            }
        }
    }

    fn caret_moved(&self) {
        let s = self.ivars();
        let mut braces = Vec::new();
        if settings::flag("editor/enableBraceMatching") {
            let at = self.selection();
            let (text, tokens, theme) = (s.text.borrow(), s.tokens.borrow(), s.theme.borrow());
            let near = [Some(at.start), at.start.checked_sub(1)];
            let found = near.into_iter().flatten().find_map(|i| highlight::matching(&text, &tokens, i));
            if let Some((a, b)) = found.filter(|_| at.is_empty()) {
                let name = if b.is_some() { "matched-brace-background" } else { "unmatched-brace-background" };
                if let Some(color) = theme.color(name) {
                    braces.extend([Some(a), b].into_iter().flatten().map(|i| Patch { range: i..i + 1, color: color.clone() }));
                }
            }
        }
        *s.braces.borrow_mut() = braces;
        self.setNeedsDisplay(true);
        if let Some(g) = &*s.gutter.borrow() {
            g.setNeedsDisplay(true);
        }
        self.show_tip();
        self.tell(Event::Moved);
    }

    /// Names from the design for completion.
    pub fn set_names(&self, names: Vec<String>) {
        *self.ivars().names.borrow_mut() = names;
    }

    /// Files that open with a click while the command key is down.
    pub fn set_links(&self, links: Vec<(usize, [usize; 2], String)>) {
        let text = self.ivars().text.borrow();
        let range = |line, [a, b]: [usize; 2]| edit::position(&text, [line, a])..edit::position(&text, [line, b]);
        *self.ivars().links.borrow_mut() = links.into_iter().map(|(l, c, path)| (range(l, c), path)).collect();
    }

    pub fn show_error(&self, at: Option<usize>) {
        self.ivars().error.set(at.map(|a| a.min(self.length())));
        self.setNeedsDisplay(true);
        if let Some(g) = &*self.ivars().gutter.borrow() {
            g.setNeedsDisplay(true);
        }
    }

    /// Shows what is wrong below the lines it is about.
    pub fn set_notes(&self, mut new: Vec<Note>) {
        let s = self.ivars();
        let lines = s.starts.borrow().len();
        new.retain(|n| n.line < lines && self.length() > 0);
        if *s.notes.borrow() == new {
            return;
        }
        let old = s.notes.replace(new);
        // SAFETY: the values have the types that belong to the names.
        unsafe {
            let Some(l) = self.layoutManager() else { return };
            let all = NSRange::new(0, self.length());
            l.removeTemporaryAttribute_forCharacterRange(NSUnderlineStyleAttributeName, all);
            l.removeTemporaryAttribute_forCharacterRange(NSUnderlineColorAttributeName, all);
            for n in s.notes.borrow().iter() {
                let Some(r) = self.word_of(n) else { continue };
                let thick = NSNumber::new_i64(NSUnderlineStyle::Thick.0 as i64);
                l.addTemporaryAttribute_value_forCharacterRange(NSUnderlineStyleAttributeName, &thick, ns_range(&r));
                l.addTemporaryAttribute_value_forCharacterRange(NSUnderlineColorAttributeName, &note_color(n), ns_range(&r));
            }
            for n in old.iter().chain(s.notes.borrow().iter()).filter(|n| n.line < lines) {
                let r = self.line_range(n.line);
                let whole = NSRange::new(r.start, (r.len() + 1).min(self.length() - r.start));
                l.invalidateLayoutForCharacterRange_actualCharacterRange(whole, std::ptr::null_mut());
            }
        }
        self.setNeedsDisplay(true);
        if let Some(g) = &*s.gutter.borrow() {
            g.setNeedsDisplay(true);
        }
    }

    /// Where the word is that a note is about.
    fn word_of(&self, n: &Note) -> Option<Range<usize>> {
        let (line, word) = (self.line_range(n.line), n.word.clone()?);
        let r = line.start + word.start..line.start + word.end;
        (r.end <= line.end).then_some(r)
    }

    fn note_text(&self, n: &Note) -> Retained<NSMutableAttributedString> {
        let size = (self.font().map_or(12.0, |f| f.pointSize()) - 1.0).max(9.0);
        let (plain, bold) = (NSFont::systemFontOfSize(size), NSFont::boldSystemFontOfSize(size));
        let front = self.ivars().theme.borrow().text();
        let t = ui::styled(&n.text, &plain, Some(&front), None);
        if let Some(fix) = &n.fix {
            let question = tr("Did you mean %1?");
            let (before, after) = question.split_once("%1").unwrap_or((&question, ""));
            t.appendAttributedString(&ui::styled(&format!(" {before}"), &plain, Some(&front), None));
            let word = ui::styled(fix, &bold, Some(&front), None);
            // SAFETY: a number is what the attribute takes.
            unsafe {
                let one = NSNumber::new_i64(NSUnderlineStyle::Single.0 as i64);
                word.addAttribute_value_range(NSUnderlineStyleAttributeName, &one, NSRange::new(0, word.length()));
            }
            t.appendAttributedString(&word);
            t.appendAttributedString(&ui::styled(after, &plain, Some(&front), None));
        }
        t
    }

    /// The height of a note with the space around it.
    fn note_height(&self, n: &Note, container: &NSTextContainer) -> f64 {
        let width = self.note_width(container) - 2.0 * NOTE_PAD;
        let options = NSStringDrawingOptions::UsesLineFragmentOrigin;
        let text = self.note_text(n);
        let r = text.boundingRectWithSize_options_context(NSSize::new(width, 1e5), options, None);
        r.size.height.ceil() + 2.0 * NOTE_PAD + NOTE_GAP
    }

    /// Lines can be endless, notes are not.
    fn note_width(&self, container: &NSTextContainer) -> f64 {
        let shown = self.enclosingScrollView().map_or(400.0, |s| {
            let clip = s.contentView();
            clip.bounds().size.width - clip.contentInsets().left
        });
        (container.containerSize().width.min(shown) - 8.0).max(80.0)
    }

    /// Whether a row with these characters is the last one of a note's line.
    fn ends_line_of(&self, n: &Note, row: &Range<usize>) -> bool {
        if n.line >= self.ivars().starts.borrow().len() {
            return false;
        }
        let end = self.line_range(n.line).end;
        row.contains(&end) || end == self.length() && row.end == end && !row.is_empty()
    }

    fn room_for_notes(&self, row: Range<usize>, container: &NSTextContainer) -> f64 {
        let notes = self.ivars().notes.borrow();
        notes.iter().filter(|n| self.ends_line_of(n, &row)).map(|n| self.note_height(n, container)).sum()
    }

    /// The boxes of the notes, in their order.
    fn note_places(&self) -> Vec<NSRect> {
        let notes = self.ivars().notes.borrow();
        // SAFETY: only used here, while the view exists, and no pointer is given.
        unsafe {
            let Some((l, container)) = self.layoutManager().zip(self.textContainer()) else { return Vec::new() };
            let (origin, width) = (self.textContainerOrigin(), self.note_width(&container));
            let rows: Vec<NSRect> = notes
                .iter()
                .map(|n| {
                    let end = self.line_range(n.line).end.min(self.length().saturating_sub(1));
                    let glyph = l.glyphIndexForCharacterAtIndex(end);
                    l.lineFragmentRectForGlyphAtIndex_effectiveRange(glyph, std::ptr::null_mut())
                })
                .collect();
            let heights: Vec<f64> = notes.iter().map(|n| self.note_height(n, &container)).collect();
            // Those of the same row are below each other.
            let below = |i: usize| (i..rows.len()).take_while(|j| rows[*j].origin.y == rows[i].origin.y).map(|j| heights[j]).sum::<f64>();
            let place = |i: usize| {
                let y = rows[i].origin.y + rows[i].size.height - below(i) + origin.y;
                NSRect::new(NSPoint::new(origin.x + 4.0, y + 1.0), NSSize::new(width, heights[i] - NOTE_GAP))
            };
            (0..rows.len()).map(place).collect()
        }
    }

    fn draw_notes(&self) {
        if self.ivars().notes.borrow().is_empty() {
            return;
        }
        let visible = self.visibleRect();
        for (n, r) in self.ivars().notes.borrow().iter().zip(self.note_places()) {
            if r.origin.y > visible.origin.y + visible.size.height || r.origin.y + r.size.height < visible.origin.y {
                continue;
            }
            note_color(n).colorWithAlphaComponent(0.16).setFill();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(r, 6.0, 6.0).fill();
            let inner = NSRect::new(
                NSPoint::new(r.origin.x + NOTE_PAD, r.origin.y + NOTE_PAD),
                NSSize::new(r.size.width - 2.0 * NOTE_PAD, r.size.height - 2.0 * NOTE_PAD + 1.0),
            );
            self.note_text(n).drawWithRect_options_context(inner, NSStringDrawingOptions::UsesLineFragmentOrigin, None);
        }
    }

    fn note_at(&self, p: NSPoint) -> Option<usize> {
        let inside = |r: &NSRect| {
            (r.origin.x..r.origin.x + r.size.width).contains(&p.x) && (r.origin.y..r.origin.y + r.size.height).contains(&p.y)
        };
        self.note_places().iter().position(inside)
    }

    /// Writes what a note suggests, and shows the result.
    fn accept_fix(&self, i: usize) {
        let note = self.ivars().notes.borrow().get(i).cloned();
        let Some(n) = note else { return };
        match (self.word_of(&n), &n.fix) {
            (Some(r), Some(fix)) => {
                self.replace(r.clone(), fix);
                let end = r.start + fix.encode_utf16().count();
                self.select(end..end);
                self.tell(Event::Tuned);
            }
            // Without a suggestion it leads to its place.
            _ => self.go_to_note(&n),
        }
    }

    fn go_to_note(&self, n: &Note) {
        let start = self.line_range(n.line).start;
        self.reveal(self.word_of(n).unwrap_or(start..start));
        if let Some(w) = self.window() {
            w.makeFirstResponder(Some(self));
        }
    }

    /// Goes to the next note after the caret, starting over at the end. False without any.
    pub fn next_note(&self) -> bool {
        let caret = self.selection();
        let notes = self.ivars().notes.borrow().clone();
        let start = |n: &Note| self.word_of(n).map_or(self.line_range(n.line).start, |r| r.start);
        let after = |n: &&Note| start(n) > caret.start;
        let next = notes.iter().find(after).or(notes.first());
        next.inspect(|n| self.go_to_note(n)).is_some()
    }

    /// The first note with a suggestion, from the line of the caret on.
    fn suggestion(&self) -> Option<usize> {
        let line = self.line_of(self.selection().start);
        let notes = self.ivars().notes.borrow();
        let good = |n: &Note| n.fix.is_some();
        notes.iter().position(|n| good(n) && n.line >= line).or(notes.iter().position(good))
    }

    pub fn has_suggestion(&self) -> bool {
        self.suggestion().is_some()
    }

    pub fn use_suggestion(&self) {
        if let Some(i) = self.suggestion() {
            self.accept_fix(i);
        }
    }

    /// Marks places that belong to an object in the view. The first is the most important.
    pub fn show_places(&self, places: &[[[usize; 2]; 2]]) {
        let text = self.ivars().text.borrow();
        let patches = places.iter().enumerate().map(|(i, [a, b])| Patch {
            range: edit::position(&text, *a)..edit::position(&text, *b),
            color: NSColor::systemOrangeColor().colorWithAlphaComponent(if i == 0 { 0.45 } else { 0.2 }),
        });
        *self.ivars().shown.borrow_mut() = patches.collect();
        self.setNeedsDisplay(true);
    }

    pub fn show_no_places(&self) {
        self.ivars().shown.borrow_mut().clear();
        self.setNeedsDisplay(true);
    }

    fn draw_patches(&self) {
        let s = self.ivars();
        // SAFETY: only used here, while the view exists.
        let Some((l, container)) = (unsafe { self.layoutManager().zip(self.textContainer()) }) else { return };
        let origin = self.textContainerOrigin();
        let theme = s.theme.borrow();
        let width = self.bounds().size.width;
        let noted = !s.notes.borrow().is_empty();
        let line = |at: usize, color: &NSColor| {
            let r = self.line_rect(at);
            color.setFill();
            NSBezierPath::fillRect(NSRect::new(NSPoint::new(0.0, r.origin.y), NSSize::new(width, r.size.height)));
        };
        if settings::flag("editor/highlightCurrentLine") && self.selection().is_empty() {
            if let Some(c) = theme.line() {
                line(self.selection().start, &c);
            }
        }
        if let Some((at, _)) = s.dialed.get().filter(|d| d.0 <= self.length()) {
            line(at, &look::plain(look::ACCENT).colorWithAlphaComponent(0.3));
        }
        if let Some(at) = s.error.get().filter(|_| !s.notes.borrow().iter().any(|n| n.error)) {
            if let Some(c) = theme.color("error-indicator") {
                line(at, &c);
            }
        }
        self.draw_notes();
        for p in s.shown.borrow().iter().rev().chain(s.braces.borrow().iter()) {
            if p.range.end > self.length() || p.range.is_empty() {
                continue;
            }
            p.color.setFill();
            let none = NSRange::new(NSNotFound as usize, 0);
            // Notes below the line are not part of it.
            let row = self.font().map_or(f64::MAX, |f| l.defaultLineHeightForFont(&f));
            let block = block2::RcBlock::new(move |mut r: NSRect, _: std::ptr::NonNull<objc2::runtime::Bool>| {
                r.size.height = if noted { r.size.height.min(row) } else { r.size.height };
                let place = NSPoint::new(r.origin.x + origin.x, r.origin.y + origin.y);
                NSBezierPath::fillRect(NSRect::new(place, r.size));
            });
            // SAFETY: the block does not outlive the call.
            unsafe {
                let glyphs = l.glyphRangeForCharacterRange_actualCharacterRange(ns_range(&p.range), std::ptr::null_mut());
                l.enumerateEnclosingRectsForGlyphRange_withinSelectedGlyphRange_inTextContainer_usingBlock(
                    glyphs, none, &container, &block,
                );
            }
        }
    }

    /// Where the line of a character is in the view, with all of its rows.
    fn line_rect(&self, at: usize) -> NSRect {
        let line = self.line_range(self.line_of(at));
        // SAFETY: only used here, while the view exists.
        unsafe {
            let Some((l, container)) = self.layoutManager().zip(self.textContainer()) else { return NSRect::ZERO };
            let origin = self.textContainerOrigin();
            let mut r = if line.is_empty() && line.start == self.length() {
                l.ensureLayoutForTextContainer(&container);
                l.extraLineFragmentRect()
            } else {
                let range = NSRange::new(line.start, line.len().max(1));
                let glyphs = l.glyphRangeForCharacterRange_actualCharacterRange(range, std::ptr::null_mut());
                let r = l.lineFragmentRectForGlyphAtIndex_effectiveRange(glyphs.location, std::ptr::null_mut());
                let last = (glyphs.location + glyphs.length.max(1)) - 1;
                let end = l.lineFragmentRectForGlyphAtIndex_effectiveRange(last, std::ptr::null_mut());
                let notes = self.room_for_notes(line.start..line.end + 1, &container);
                NSRect::new(r.origin, NSSize::new(r.size.width, end.origin.y + end.size.height - r.origin.y - notes))
            };
            if r.size.height == 0.0 {
                r.size.height = self.font().map_or(14.0, |f| l.defaultLineHeightForFont(&f));
            }
            r.origin.y += origin.y;
            r
        }
    }

    fn size_gutter(&self) {
        let Some(g) = self.ivars().gutter.borrow().clone() else { return };
        let digits = self.ivars().starts.borrow().len().to_string().len().max(3) as f64;
        let numbers = if settings::flag("editor/enableLineNumbers") {
            digits * settings::number("editor/fontsize").clamp(4.0, 200.0) * 0.62
        } else {
            4.0
        };
        let width = (numbers + 12.0 + FOLD_WIDTH).ceil();
        if g.ruleThickness() != width {
            g.setRuleThickness(width);
        }
        g.setNeedsDisplay(true);
    }

    fn draw_gutter(&self, g: &Gutter) {
        let s = self.ivars();
        let theme = s.theme.borrow();
        let bounds = g.bounds();
        let paper = theme.color("margin-background").unwrap_or_else(|| theme.paper());
        // Code that is scrolled sideways goes on behind it.
        let clip = self.enclosingScrollView().map(|s| s.contentView());
        let covers = clip.is_some_and(|c| c.bounds().origin.x > -c.contentInsets().left + 0.5);
        if covers || !theme.is_automatic() {
            paper.setFill();
            NSBezierPath::fillRect(bounds);
        }
        let front = theme.color("margin-foreground").unwrap_or_else(NSColor::grayColor);
        let Some(font) = self.font() else { return };
        let visible = self.visibleRect();
        // SAFETY: only used here, while the view exists.
        let Some((l, container)) = (unsafe { self.layoutManager().zip(self.textContainer()) }) else { return };
        let glyphs = l.glyphRangeForBoundingRect_inTextContainer(visible, &container);
        // SAFETY: no pointer is given.
        let characters = unsafe { l.characterRangeForGlyphRange_actualGlyphRange(glyphs, std::ptr::null_mut()) };
        let first = self.line_of(characters.location);
        let last = self.line_of(characters.location + characters.length);
        let (folds, folded) = (s.folds.borrow(), s.folded.borrow());
        let numbers = settings::flag("editor/enableLineNumbers");
        let notes = s.notes.borrow();
        // The note says it better.
        let error = s.error.get().filter(|_| !notes.iter().any(|n| n.error)).map(|e| self.line_of(e));
        for line in first..=last {
            if folded.iter().any(|f| f.0 < line && line <= f.1) {
                continue;
            }
            let r = self.line_rect(s.starts.borrow()[line]);
            let y = self.convertPoint_toView(r.origin, Some(g)).y;
            let height = l.defaultLineHeightForFont(&font);
            if Some(line) == error {
                theme.color("error-marker").unwrap_or_else(NSColor::redColor).setFill();
                NSBezierPath::bezierPathWithOvalInRect(NSRect::new(NSPoint::new(2.0, y + height / 2.0 - 4.0), NSSize::new(8.0, 8.0))).fill();
            } else if let Some(n) = notes.iter().find(|n| n.line == line) {
                note_color(n).setFill();
                NSBezierPath::bezierPathWithOvalInRect(NSRect::new(NSPoint::new(2.0, y + height / 2.0 - 4.0), NSSize::new(8.0, 8.0))).fill();
            } else if s.bookmarks.borrow().contains(&line) {
                NSColor::controlAccentColor().setFill();
                let shape = NSRect::new(NSPoint::new(2.0, y + height / 2.0 - 4.0), NSSize::new(8.0, 8.0));
                NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(shape, 2.0, 2.0).fill();
            }
            let edge = bounds.size.width - FOLD_WIDTH;
            if numbers {
                let t = ui::styled(&(line + 1).to_string(), &font, Some(&front), None);
                t.drawAtPoint(NSPoint::new(edge - t.size().width - 2.0, y));
            }
            if folds.iter().any(|f| f.0 == line) {
                let closed = folded.iter().any(|f| f.0 == line);
                let small = NSFont::systemFontOfSize(font.pointSize() * 0.8);
                let t = ui::styled(if closed { "▶" } else { "▼" }, &small, Some(&front), None);
                let size = t.size();
                t.drawAtPoint(NSPoint::new(edge + (FOLD_WIDTH - size.width) / 2.0, y + (height - size.height) / 2.0));
            }
        }
    }

    fn hidden(&self, at: usize) -> bool {
        let s = self.ivars();
        let folded = s.folded.borrow();
        if folded.is_empty() {
            return false;
        }
        let line = self.line_of(at);
        // The end of the first line goes, that of the last one stays.
        folded.iter().any(|f| {
            let hides = |l: usize, end: bool| if end { f.0 <= l && l < f.1 } else { f.0 < l && l <= f.1 };
            hides(line, s.text.borrow().get(at) == Some(&10))
        })
    }

    fn lay_out_again(&self) {
        // SAFETY: no pointer is given, and the range is that of the whole text.
        unsafe {
            if let Some(l) = self.layoutManager() {
                let all = NSRange::new(0, self.length());
                l.invalidateGlyphsForCharacterRange_changeInLength_actualCharacterRange(all, 0, std::ptr::null_mut());
                l.invalidateLayoutForCharacterRange_actualCharacterRange(all, std::ptr::null_mut());
            }
        }
        self.color(0..usize::MAX);
        self.setNeedsDisplay(true);
        self.size_gutter();
    }

    fn toggle_fold(&self, line: usize) {
        let fold = self.ivars().folds.borrow().iter().find(|f| f.0 == line).copied();
        let Some(fold) = fold else { return };
        let mut folded = self.ivars().folded.borrow_mut();
        if !folded.remove(&fold) {
            folded.insert(fold);
        }
        drop(folded);
        self.lay_out_again();
        self.leave_hidden();
    }

    /// Folds the outermost parts, or unfolds everything.
    pub fn toggle_all_folds(&self) {
        let s = self.ivars();
        let mut folded = s.folded.borrow_mut();
        if folded.is_empty() {
            let mut end = None;
            for f in s.folds.borrow().iter() {
                if end.is_none_or(|e| f.0 > e) {
                    folded.insert(*f);
                    end = Some(f.1);
                }
            }
        } else {
            folded.clear();
        }
        drop(folded);
        self.lay_out_again();
        self.leave_hidden();
    }

    /// The caret goes to the end of the line a hidden part belongs to.
    fn leave_hidden(&self) {
        let line = self.line_of(self.selection().start);
        let fold = self.ivars().folded.borrow().iter().find(|f| f.0 < line && line <= f.1).copied();
        if let Some(f) = fold {
            let end = self.line_range(f.0).end;
            self.select(end..end);
        }
    }

    pub fn toggle_bookmark(&self, line: usize) {
        let mut b = self.ivars().bookmarks.borrow_mut();
        if !b.remove(&line) {
            b.insert(line);
        }
        drop(b);
        self.size_gutter();
    }

    pub fn toggle_bookmark_here(&self) {
        self.toggle_bookmark(self.line_of(self.selection().start));
    }

    /// Goes to the next bookmark or the one before, starting over at the end.
    pub fn next_bookmark(&self, forward: bool) {
        let line = self.line_of(self.selection().start);
        let b = self.ivars().bookmarks.borrow().clone();
        let found = if forward {
            b.range(line + 1..).next().or(b.first())
        } else {
            b.range(..line).next_back().or(b.last())
        };
        if let Some(l) = found {
            self.go_to([l + 1, 1]);
        }
    }

    fn unit(&self) -> String {
        if settings::text("editor/indentStyle") == "Tabs" {
            "\t".into()
        } else {
            " ".repeat(settings::number("editor/indentationWidth").clamp(1.0, 16.0) as usize)
        }
    }

    fn indent_at_caret(&self) -> String {
        let at = self.selection().start;
        let text = self.ivars().text.borrow();
        let start = self.line_range(self.line_of(at)).start;
        let line = &text[start..at];
        let blank = line.iter().take_while(|c| **c == 32 || **c == 9).count();
        let mut indent = String::from_utf16_lossy(&line[..blank]);
        let last = line.iter().rev().find(|c| **c != 32 && **c != 9);
        if last.is_some_and(|c| [b'{' as u16, b'(' as u16, b'[' as u16].contains(c)) {
            indent += &self.unit();
        }
        indent
    }

    /// Spaces up to the next stop, or the lines of the selection moved right.
    fn tab(&self) {
        let r = self.selection();
        if !r.is_empty() {
            return self.indent(true);
        }
        let unit = self.unit();
        let column = r.start - self.line_range(self.line_of(r.start)).start;
        let text = if unit == "\t" { unit } else { " ".repeat(unit.len() - column % unit.len()) };
        self.replace(r, &text);
    }

    fn unindent_before_caret(&self) -> bool {
        let r = self.selection();
        let start = self.line_range(self.line_of(r.start)).start;
        let blank = self.ivars().text.borrow()[start..r.start].iter().all(|c| *c == 32);
        let width = self.unit().len();
        if !r.is_empty() || r.start == start || !blank {
            return false;
        }
        let remove = match (r.start - start) % width {
            0 => width,
            n => n,
        };
        self.replace(r.start - remove..r.start, "");
        true
    }

    /// Changes each line of the selection.
    fn change_lines(&self, f: impl Fn(&str) -> String) {
        let r = self.selection();
        let first = self.line_of(r.start);
        let mut last = self.line_of(r.end);
        if last > first && self.line_range(last).start == r.end {
            last -= 1;
        }
        let whole = self.line_range(first).start..self.line_range(last).end;
        let old = String::from_utf16_lossy(&self.ivars().text.borrow()[whole.clone()]);
        let new = old.split('\n').map(f).collect::<Vec<_>>().join("\n");
        if new == old {
            return;
        }
        let length = new.encode_utf16().count();
        self.replace(whole.clone(), &new);
        if r.is_empty() {
            let at = (r.start + length).saturating_sub(whole.len()).max(whole.start);
            self.select(at..at);
        } else {
            self.select(whole.start..whole.start + length);
        }
    }

    pub fn indent(&self, right: bool) {
        let unit = self.unit();
        let width = settings::number("editor/indentationWidth").clamp(1.0, 16.0) as usize;
        self.change_lines(|l| {
            if right {
                return if l.is_empty() { l.into() } else { format!("{unit}{l}") };
            }
            let blank = l.chars().take(width).take_while(|c| *c == ' ').count();
            if l.starts_with('\t') { l[1..].into() } else { l[blank..].into() }
        });
    }

    pub fn comment(&self, on: bool) {
        self.change_lines(|l| {
            let start = l.len() - l.trim_start().len();
            match l[start..].strip_prefix("//") {
                _ if on => format!("//{l}"),
                Some(rest) => format!("{}{rest}", &l[..start]),
                None => l.into(),
            }
        });
    }

    /// Removes the marks of a comment if all lines have them.
    pub fn toggle_comment(&self) {
        let r = self.selection();
        let text = self.ivars().text.borrow();
        let whole = self.line_range(self.line_of(r.start)).start..self.line_range(self.line_of(r.end)).end;
        let old = String::from_utf16_lossy(&text[whole]);
        drop(text);
        let mut lines = old.lines().map(str::trim_start).filter(|l| !l.is_empty()).peekable();
        let on = lines.peek().is_none() || !lines.all(|l| l.starts_with("//"));
        self.comment(on);
    }

    pub fn move_lines(&self, up: bool) {
        let r = self.selection();
        let (first, last) = (self.line_of(r.start), self.line_of(r.end));
        let lines = self.ivars().starts.borrow().len();
        if up && first == 0 || !up && last + 1 >= lines {
            return;
        }
        let part = |r: Range<usize>| String::from_utf16_lossy(&self.ivars().text.borrow()[r]);
        let own = self.line_range(first).start..self.line_range(last).end;
        let other = self.line_range(if up { first - 1 } else { last + 1 });
        let (a, b) = (part(own.clone()), part(other.clone()));
        if up {
            self.replace(other.start..own.end, &format!("{a}\n{b}"));
            let by = other.len() + 1;
            self.select(r.start - by..r.end - by);
        } else {
            self.replace(own.start..other.end, &format!("{b}\n{a}"));
            let by = other.len() + 1;
            self.select(r.start + by..r.end + by);
        }
    }

    pub fn tabs_to_spaces(&self) {
        let width = settings::number("editor/tabWidth").clamp(1.0, 64.0) as usize;
        let mut out = String::new();
        let mut column = 0;
        let old = self.contents();
        for c in old.chars() {
            if c == '\t' {
                let n = width - column % width;
                out.extend(std::iter::repeat_n(' ', n));
                column += n;
            } else {
                column = if c == '\n' { 0 } else { column + 1 };
                out.push(c);
            }
        }
        if out != old {
            self.set_contents(&out, false);
        }
    }

    pub fn zoom(&self, by: f64) {
        let size = (settings::number("editor/fontsize") + by).clamp(4.0, 200.0);
        settings::set("editor/fontsize", &size.to_string());
        self.apply_settings();
    }

    /// Changes the number at the caret.
    fn tune(&self, up: bool) -> bool {
        let step = settings::number("editor/stepSize").max(1.0) as i64;
        let caret = self.selection().end;
        let change = edit::change_number(&self.ivars().text.borrow(), caret, up, step);
        let Some((range, new, at)) = change else { return false };
        self.replace(range, &new);
        self.select(at..at);
        self.tell(Event::Tuned);
        true
    }

    /// Writes the new value of a parameter. False if there is no plain value of it.
    pub fn set_value(&self, name: &str, control: &Control, value: &str) -> bool {
        let s = self.ivars();
        let found = edit::value_of(&s.text.borrow(), &s.tokens.borrow(), name);
        let Some(range) = found else { return false };
        let old = String::from_utf16_lossy(&s.text.borrow()[range.clone()]);
        let Some(new) = edit::written(&old, control, value) else { return false };
        if new == old {
            return true;
        }
        let event = NSApplication::sharedApplication(ui::mtm()).currentEvent().map(|e| e.r#type());
        let pressed = event == Some(NSEventType::LeftMouseDown);
        let dragged = event == Some(NSEventType::LeftMouseDragged);
        let going_on = s.dial.borrow().clone().filter(|d| {
            let same = d.name == name && d.start == range.start && *d.new.borrow() == old;
            same && !pressed && (dragged || d.last.get().elapsed().as_secs_f64() < 1.0)
        });
        self.replace_unseen(range.clone(), &new);
        self.show_dialed(range.start);
        match going_on {
            Some(d) => {
                *d.new.borrow_mut() = new;
                d.last.set(std::time::Instant::now());
            }
            None => {
                let now = Cell::new(std::time::Instant::now());
                let d = Rc::new(Dial { name: name.into(), start: range.start, old, new: RefCell::new(new), last: now });
                *s.dial.borrow_mut() = Some(d.clone());
                self.can_undo_dial(d);
            }
        }
        true
    }

    /// Marks the line of a value for a moment, so that one sees where it is.
    fn show_dialed(&self, at: usize) {
        let now = std::time::Instant::now();
        self.ivars().dialed.set(Some((at, now)));
        self.setNeedsDisplay(true);
        let weak = objc2::rc::Weak::new(self);
        ui::after(1.0, move || {
            // Not while the control goes on moving.
            if let Some(v) = weak.load().filter(|v| v.ivars().dialed.get().is_some_and(|d| d.1 == now)) {
                v.ivars().dialed.set(None);
                v.setNeedsDisplay(true);
            }
        });
    }

    /// Replaces something without making it possible to undo it.
    fn replace_unseen(&self, r: Range<usize>, text: &str) {
        self.breakUndoCoalescing();
        self.ivars().undo.disableUndoRegistration();
        self.replace(r, text);
        self.ivars().undo.enableUndoRegistration();
    }

    /// Lets a movement of a control be undone, and that be undone again.
    fn can_undo_dial(&self, d: Rc<Dial>) {
        let undo = block2::RcBlock::new(move |view: std::ptr::NonNull<AnyObject>| {
            // SAFETY: the target is this view, which is alive when it is told.
            let view = unsafe { view.cast::<CodeView>().as_ref() };
            view.ivars().dial.take();
            let new = d.new.borrow().clone();
            view.replace_unseen(d.start..d.start + new.encode_utf16().count(), &d.old);
            let back = Dial { name: d.name.clone(), start: d.start, old: new, new: RefCell::new(d.old.clone()), last: d.last.clone() };
            view.can_undo_dial(Rc::new(back));
        });
        // SAFETY: the block takes the target it is registered with.
        unsafe { self.ivars().undo.registerUndoWithTarget_handler(self, &undo) };
    }

    /// Keys that mean something else than in other text views.
    fn special_key(&self, e: &NSEvent) -> bool {
        let keys = e.modifierFlags() & NSEventModifierFlags::DeviceIndependentFlagsMask;
        let keys = keys & !(NSEventModifierFlags::NumericPad | NSEventModifierFlags::Function | NSEventModifierFlags::CapsLock);
        const UP: u16 = 126;
        const DOWN: u16 = 125;
        let code = e.keyCode();
        let colors = self.ivars().popup.borrow().as_ref().and_then(|p| match &p.offer {
            Offer::Colors(c) => Some(c.clone()),
            Offer::Words(_) => None,
        });
        if let Some(c) = colors.filter(|_| keys.is_empty()) {
            match (code, c.chosen()) {
                // Left and right move the caret as long as nothing is chosen.
                (UP | DOWN, _) | (123 | 124, Some(_)) => c.go(code),
                (36 | 48 | 76, Some(i)) => self.accept(i),
                (53, _) => self.close_popup(),
                _ => return false,
            }
            return true;
        }
        let popup = self.ivars().popup.borrow().as_ref().and_then(|p| match &p.offer {
            Offer::Words(t) => Some((t.clone(), t.selected(), p.range.is_some())),
            Offer::Colors(_) => None,
        });
        if let Some((table, selected, name)) = popup.filter(|_| keys.is_empty()) {
            // Nobody has asked for a font by opening a bracket.
            if name && selected.is_none() && matches!(code, 36 | 48 | 76) {
                return false;
            }
            let row = selected.unwrap_or(0);
            match code {
                UP => table.select(row.saturating_sub(1)),
                DOWN => table.select((row + 1).min(table.len().saturating_sub(1))),
                // Return, tab and enter
                36 | 48 | 76 => self.accept(row),
                // Escape
                53 => self.close_popup(),
                _ => return false,
            }
            return true;
        }
        if keys == NSEventModifierFlags::Option && (code == UP || code == DOWN) {
            return self.tune(code == UP);
        }
        if keys == NSEventModifierFlags::Option && (code == 123 || code == 124) {
            return self.next_digit(code == 124);
        }
        // Control and space
        if keys == NSEventModifierFlags::Control && code == 49 {
            self.offer(true);
            return true;
        }
        false
    }

    /// Moves within a number, so that another digit can be changed.
    fn next_digit(&self, right: bool) -> bool {
        let text = self.ivars().text.borrow();
        let number = |i: Option<usize>| {
            let c = i.and_then(|i| text.get(i)).and_then(|c| u8::try_from(*c).ok());
            c.is_some_and(|c| c.is_ascii_digit() || c == b'.')
        };
        let at = self.selection().end;
        let next = if right { Some(at + 1) } else { at.checked_sub(1) };
        let ok = if right { number(Some(at)) } else { number(at.checked_sub(1)) };
        let Some(mut next) = next.filter(|_| ok) else { return false };
        // The caret belongs behind a digit, not behind the point.
        if next > 0 && text[next - 1] == b'.' as u16 {
            next = if right { next + 1 } else { next - 1 };
        }
        drop(text);
        self.select(next.min(self.length())..next.min(self.length()));
        true
    }

    fn below_caret(&self, size: NSSize) -> NSPoint {
        // SAFETY: no pointer is given.
        let r = unsafe { self.firstRectForCharacterRange_actualRange(NSRange::new(self.selection().end, 0), std::ptr::null_mut()) };
        let bottom = self.window().and_then(|w| w.screen()).map_or(0.0, |s| s.visibleFrame().origin.y);
        let below = r.origin.y - size.height - 2.0;
        NSPoint::new(r.origin.x, if below < bottom { r.origin.y + r.size.height + 2.0 } else { below })
    }

    fn panel(size: NSSize) -> Retained<NSPanel> {
        let style = NSWindowStyleMask::Borderless | NSWindowStyleMask::NonactivatingPanel;
        let p = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(ui::mtm()),
            NSRect::new(NSPoint::ZERO, size),
            style,
            NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: it is released with the last reference, not when closed.
        unsafe { p.setReleasedWhenClosed(false) };
        p.setHasShadow(true);
        p
    }

    /// Shows words that fit. Asked for by the user, it does so from the start.
    fn offer(&self, asked: bool) {
        if !asked && !settings::flag("editor/enableAutocomplete") {
            return;
        }
        let s = self.ivars();
        let caret = self.selection().end;
        let wanted = edit::wanted(&s.text.borrow(), caret, &s.tokens.borrow());
        if let Some(w) = wanted.filter(|_| self.selection().is_empty()) {
            return if w.color { self.offer_colors(w) } else { self.offer_fonts(w) };
        }
        let found = if self.selection().is_empty() {
            let caret = self.selection().end;
            edit::complete(&s.text.borrow(), caret, &s.tokens.borrow(), &s.names.borrow(), &s.folders.borrow())
        } else {
            None
        };
        let least = if asked { 0 } else { settings::number("editor/characterThreshold").max(1.0) as usize };
        let Some(c) = found.filter(|c| !c.words.is_empty() && c.typed >= least) else { return self.close_popup() };
        // There is nothing to offer when it has been written in full.
        let caret = self.selection().end;
        let typed = String::from_utf16_lossy(&s.text.borrow()[caret - c.typed..caret]);
        if c.words == [typed] {
            return self.close_popup();
        }
        self.pop_up(c.typed, c.words, Vec::new());
    }

    /// Colours to choose from. They stay as long as something fits.
    fn offer_colors(&self, w: edit::Wanted) {
        self.close_popup();
        let colors = panels::web_colors(&w.typed);
        // There is nothing to offer when it has been written in full.
        if colors.is_empty() || colors.len() == 1 && colors[0].0 == w.typed {
            return;
        }
        let grid = Swatches::new(true);
        let width = colors.len().min(16).max(8) as f64 * swatch::CELL;
        grid.set(colors);
        grid.setFrameSize(NSSize::new(width, 0.0));
        let height = grid.height(width);
        ui::width(&grid, width);
        ui::height(&grid, height);
        let name = ui::label(&crate::i18n::tr("Choose a color, or type its name"));
        name.setTextColor(Some(&look::soft()));
        let (weak, label) = (objc2::rc::Weak::new(&*grid), objc2::rc::Weak::new(&*name));
        grid.on_point(move |i| {
            if let (Some(g), Some(l)) = (weak.load(), label.load()) {
                l.setStringValue(&ui::ns(&g.name(i).unwrap_or_default()));
            }
        });
        let weak = objc2::rc::Weak::new(self);
        grid.on_click(move |i| {
            let weak = weak.clone();
            // The view that was clicked goes away with this.
            ui::later(move || {
                if let Some(v) = weak.load() {
                    v.accept(i);
                }
            });
        });
        if !w.typed.is_empty() {
            grid.choose(0);
        }
        let all = ui::column(&[&name, &grid]);
        all.setSpacing(4.0);
        ui::inset(&all, 8.0);
        let size = NSSize::new(width + 16.0, all.fittingSize().height);
        self.open_popup(&all, size, Offer::Colors(grid), Some(w.range), 0, Vec::new());
    }

    /// Fonts to choose from, each written in itself.
    fn offer_fonts(&self, w: edit::Wanted) {
        self.close_popup();
        let weak = objc2::rc::Weak::new(self);
        let all = panels::families(move || {
            if let Some(v) = weak.load().filter(|v| v.window().is_some_and(|w| w.isKeyWindow())) {
                v.offer(false);
            }
        });
        let part = w.typed.to_lowercase();
        let mut names: Vec<String> = all.iter().flat_map(|a| a.iter()).filter(|n| n.to_lowercase().contains(&part)).cloned().collect();
        // First those that begin like this.
        names.sort_by_key(|n| !n.to_lowercase().starts_with(&part));
        if names.is_empty() || names.len() == 1 && names[0] == w.typed {
            return;
        }
        let size = NSSize::new(300.0, names.len().min(10) as f64 * 24.0 + 4.0);
        let table = self.word_table(size.width);
        table.view.setRowHeight(22.0);
        let looks = names.iter().map(|n| Look { font: Some(ui::font(n, 14.0)), ..Look::default() }).collect();
        table.set(names.into_iter().map(|n| vec![n]).collect(), looks);
        if !w.typed.is_empty() {
            table.select(0);
        }
        self.open_popup(&table.scroll.clone(), size, Offer::Words(table), Some(w.range), 0, Vec::new());
    }

    pub fn offer_templates(&self) {
        let folders: Vec<String> = crate::resources::folders().iter().map(|f| format!("{f}/templates")).collect();
        let all = Template::all(&folders);
        let names = all.iter().map(|t| t.name.clone()).collect::<Vec<_>>();
        if !names.is_empty() {
            self.pop_up(0, names, all);
        }
    }

    fn pop_up(&self, typed: usize, words: Vec<String>, templates: Vec<Template>) {
        self.close_popup();
        let longest = words.iter().map(|w| w.chars().count()).max().unwrap_or(0) as f64;
        let size = NSSize::new((longest * 8.0 + 30.0).clamp(120.0, 400.0), words.len().min(10) as f64 * 20.0 + 4.0);
        let table = self.word_table(size.width);
        table.set(words.into_iter().map(|w| vec![w]).collect(), Vec::new());
        table.select(0);
        self.open_popup(&table.scroll.clone(), size, Offer::Words(table), None, typed, templates);
    }

    fn word_table(&self, width: f64) -> Table {
        let table = Table::new(&[("", width - 16.0)]);
        table.view.setAccessibilityLabel(Some(&ui::ns(&tr("Suggestions"))));
        table.scroll.setHasHorizontalScroller(false);
        let weak = objc2::rc::Weak::new(self);
        let accept = move |row| {
            if let Some(v) = weak.load() {
                v.accept(row);
            }
        };
        table.on_open(accept);
        table
    }

    fn open_popup(&self, view: &NSView, size: NSSize, offer: Offer, range: Option<Range<usize>>, typed: usize, templates: Vec<Template>) {
        let Some(window) = self.window() else { return };
        let panel = Self::panel(size);
        panel.setBackgroundColor(Some(&look::panel()));
        panel.setContentView(Some(view));
        panel.setFrameOrigin(self.below_caret(size));
        if let Offer::Words(t) = &offer {
            // It was selected when the list had no size yet.
            panel.layoutIfNeeded();
            t.view.scrollRowToVisible(0);
        }
        // SAFETY: the panel is removed again by `close_popup`.
        unsafe { window.addChildWindow_ordered(&panel, NSWindowOrderingMode::Above) };
        *self.ivars().popup.borrow_mut() = Some(Popup { panel, offer, range, typed, templates });
    }

    fn close_popup(&self) {
        if let Some(p) = self.ivars().popup.take() {
            close_panel(&p.panel);
        }
    }

    fn accept(&self, row: usize) {
        let Some(p) = self.ivars().popup.take() else { return };
        close_panel(&p.panel);
        let caret = self.selection().end;
        let word = match &p.offer {
            Offer::Words(t) => t.row(row).and_then(|r| r.into_iter().next()),
            Offer::Colors(c) => c.name(row),
        };
        if let Some(range) = p.range {
            if let Some(name) = word {
                self.replace(range, &format!("\"{name}\""));
            }
        } else if let Some(t) = p.templates.get(row) {
            let column = caret - self.line_range(self.line_of(caret)).start;
            let (text, at) = t.text(column, &self.unit());
            let start = self.selection().start;
            self.insert(&text);
            self.select(start + at..start + at);
        } else if let Some(word) = word {
            self.replace(caret - p.typed..caret, &word);
        }
    }

    fn show_tip(&self) {
        let s = self.ivars();
        let focus = self.window().is_some_and(|w| w.isKeyWindow() && w.firstResponder().is_some_and(|f| std::ptr::eq(&*f as *const NSResponder as *const u8, self as *const CodeView as *const u8)));
        let text = (focus && settings::flag("editor/enableAutocomplete") && self.selection().is_empty())
            .then(|| edit::call_tip(&s.text.borrow(), self.selection().end))
            .flatten();
        if let Some(p) = s.tip.take() {
            close_panel(&p);
        }
        let (Some(text), Some(window)) = (text, self.window()) else { return };
        let label = ui::label("");
        label.setMaximumNumberOfLines(0);
        label.setStringValue(&ui::ns(&text));
        label.setFont(Some(&NSFont::monospacedSystemFontOfSize_weight(11.0, 0.0)));
        let want = label.fittingSize();
        let size = NSSize::new(want.width + 12.0, want.height + 8.0);
        let panel = Self::panel(size);
        panel.setIgnoresMouseEvents(true);
        if let Some(v) = panel.contentView() {
            ui::fill_with(&v, &label, 4.0);
        }
        // Above the line, so that it does not cover the list.
        let below = self.below_caret(NSSize::new(0.0, 0.0));
        let height = self.font().map_or(16.0, |f| f.pointSize() * 1.4);
        panel.setFrameOrigin(NSPoint::new(below.x, below.y + height + 8.0));
        // SAFETY: the panel is removed again above.
        unsafe { window.addChildWindow_ordered(&panel, NSWindowOrderingMode::Above) };
        *s.tip.borrow_mut() = Some(panel);
    }

    pub fn hide_tip(&self) {
        if let Some(p) = self.ivars().tip.take() {
            close_panel(&p);
        }
        self.close_popup();
    }

    /// Selects the next place with a text. Starts at the selection itself if it `grows`.
    pub fn find(&self, what: &str, forward: bool, grows: bool) -> bool {
        let (text, r) = (self.string(), self.selection());
        let end = text.length();
        let mut options = NSStringCompareOptions::CaseInsensitiveSearch;
        if !forward {
            options |= NSStringCompareOptions::BackwardsSearch;
        }
        let from = if grows { r.start } else { r.end };
        let first = if forward { from..end } else { 0..r.start };
        // Goes on at the other end.
        for part in [first, 0..end] {
            let found = text.rangeOfString_options_range(&ui::ns(what), options, ns_range(&part));
            if found.length > 0 {
                let r = found.location..found.location + found.length;
                self.reveal(r.clone());
                self.showFindIndicatorForRange(ns_range(&r));
                return true;
            }
        }
        false
    }

    pub fn selected_text(&self) -> String {
        String::from_utf16_lossy(&self.ivars().text.borrow()[self.selection()])
    }

    /// Replaces the selection if it is what was searched for.
    pub fn replace_found(&self, what: &str, with: &str) {
        if self.selected_text().to_lowercase() == what.to_lowercase() {
            self.insert(with);
        }
        self.find(what, true, false);
    }

    pub fn replace_all(&self, what: &str, with: &str) {
        if what.is_empty() {
            return;
        }
        let new = self.string().stringByReplacingOccurrencesOfString_withString_options_range(
            &ui::ns(what),
            &ui::ns(with),
            NSStringCompareOptions::CaseInsensitiveSearch,
            NSRange::new(0, self.length()),
        );
        self.set_contents(&new.to_string(), false);
    }

    /// Changes the text without telling anyone.
    pub fn quietly(&self, f: impl FnOnce()) {
        self.ivars().changing.set(true);
        f();
        self.ivars().changing.set(false);
    }

    pub fn can_undo(&self) -> bool {
        self.ivars().undo.canUndo()
    }

    pub fn can_redo(&self) -> bool {
        self.ivars().undo.canRedo()
    }

    pub fn undo(&self, redo: bool) {
        if redo { self.ivars().undo.redo() } else { self.ivars().undo.undo() }
    }
}

fn close_panel(p: &NSPanel) {
    if let Some(w) = p.parentWindow() {
        w.removeChildWindow(p);
    }
    p.orderOut(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn space_before_a_line_is_known() {
        let of = |t: &str| leading(&t.encode_utf16().collect::<Vec<_>>(), 4);
        assert_eq!([of("cube();"), of("    a"), of("\ta"), of("  \ta"), of("  "), of("\n  a")], [0, 4, 4, 4, 2, 0]);
    }
}
