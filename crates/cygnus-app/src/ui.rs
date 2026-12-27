//! Small helpers to build user interfaces from closures.

use crate::i18n::tr;
use crate::settings;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, Sel};
use objc2::{define_class, ffi, msg_send, sel, AnyThread, ClassType, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::RefCell;
use std::ffi::c_void;

pub fn mtm() -> MainThreadMarker {
    MainThreadMarker::new().expect("the user interface lives on the main thread")
}

pub fn ns(s: &str) -> Retained<NSString> {
    NSString::from_str(s)
}

define_class!(
    /// Calls a closure as the target of a control or the observer of a notification.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADAction"]
    #[ivars = Box<dyn Fn(&AnyObject)>]
    struct Action;

    impl Action {
        #[unsafe(method(perform:))]
        fn perform(&self, sender: &AnyObject) {
            (self.ivars())(sender)
        }
    }
);

impl Action {
    fn new(f: impl Fn(&AnyObject) + 'static) -> Retained<Action> {
        let this = Action::alloc(mtm()).set_ivars(Box::new(f));
        unsafe { msg_send![super(this), init] }
    }
}

/// Lets `owner` keep `value` alive. Each `key` holds one value.
pub fn attach(owner: &AnyObject, key: Sel, value: &AnyObject) {
    // SAFETY: a selector is a unique address, and the value is retained.
    unsafe {
        ffi::objc_setAssociatedObject(
            owner as *const AnyObject as *mut AnyObject,
            key.name().as_ptr() as *const c_void,
            value as *const AnyObject as *mut AnyObject,
            ffi::OBJC_ASSOCIATION_RETAIN_NONATOMIC,
        );
    }
}

/// Runs `f` when a control is used.
pub fn on(control: &NSControl, f: impl Fn() + 'static) {
    let action = Action::new(move |_| f());
    // SAFETY: the target takes any object and stays alive with the control.
    unsafe {
        control.setTarget(Some(&action));
        control.setAction(Some(sel!(perform:)));
    }
    attach(control, sel!(perform:), &action);
}

pub fn on_item(item: &NSMenuItem, f: impl Fn() + 'static) {
    let action = Action::new(move |_| f());
    // SAFETY: as above.
    unsafe {
        item.setTarget(Some(&action));
        item.setAction(Some(sel!(perform:)));
    }
    attach(item, sel!(perform:), &action);
}

/// Runs `f` for each notification that `object` sends, as long as it lives.
/// Only one for each `key`.
pub fn observe(object: &AnyObject, name: &NSNotificationName, key: Sel, f: impl Fn() + 'static) {
    let action = Action::new(move |_| f());
    // SAFETY: the observer takes any object. It is removed by itself when it goes away.
    unsafe {
        NSNotificationCenter::defaultCenter().addObserver_selector_name_object(
            &action,
            sel!(perform:),
            Some(name),
            Some(object),
        );
    }
    attach(object, key, &action);
}

/// Runs `f` for each notification of a centre of its own, as long as `owner` lives.
pub fn observe_in(center: &NSNotificationCenter, owner: &AnyObject, name: &NSNotificationName, f: impl Fn() + 'static) {
    let action = Action::new(move |_| f());
    // SAFETY: the observer takes any object. It is removed by itself when it goes away.
    unsafe { center.addObserver_selector_name_object(&action, sel!(perform:), Some(name), None) };
    attach(owner, sel!(notificationCenter), &action);
}

/// Runs `f` with every change of the text.
pub fn on_text(field: &NSTextField, f: impl Fn(String) + 'static) {
    let weak = objc2::rc::Weak::new(field);
    // SAFETY: the name is a constant.
    let name = unsafe { NSControlTextDidChangeNotification };
    observe(field, name, sel!(controlTextDidChange:), move || {
        if let Some(field) = weak.load() {
            f(field.stringValue().to_string());
        }
    });
}

/// Runs `f` on the main thread after everything that is waiting there.
pub fn later(f: impl FnOnce() + 'static) {
    after(0.0, f);
}

pub fn after(seconds: f64, f: impl FnOnce() + 'static) {
    let f = std::cell::Cell::new(Some(f));
    let _ = timer(seconds, false, move || {
        if let Some(f) = f.take() {
            f();
        }
    });
}

/// Repeats until it is invalidated.
pub fn timer(seconds: f64, repeats: bool, f: impl Fn() + 'static) -> Retained<NSTimer> {
    let block = block2::RcBlock::new(move |_: std::ptr::NonNull<NSTimer>| f());
    // SAFETY: timers run on the thread that made them, which is the main one.
    unsafe {
        let _ = mtm();
        let t = NSTimer::timerWithTimeInterval_repeats_block(seconds, repeats, &block);
        // Also while a menu is open or a window is resized.
        NSRunLoop::mainRunLoop().addTimer_forMode(&t, NSRunLoopCommonModes);
        t
    }
}

pub fn label(text: &str) -> Retained<NSTextField> {
    let l = NSTextField::labelWithString(&ns(&tr(text)), mtm());
    l.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    l.setFont(Some(&interface_font(0.0, false)));
    l
}

/// Text that takes as many lines as it needs.
pub fn note(text: &str) -> Retained<NSTextField> {
    let l = NSTextField::wrappingLabelWithString(&ns(&tr(text)), mtm());
    l.setSelectable(false);
    l.setFont(Some(&interface_font(0.0, false)));
    l
}

pub fn heading(text: &str) -> Retained<NSTextField> {
    let l = label(text);
    l.setIdentifier(Some(&ns(HEADING)));
    l.setFont(Some(&interface_font(0.0, true)));
    l
}

pub fn button(title: &str, f: impl Fn() + 'static) -> Retained<NSButton> {
    // SAFETY: the target is set right after.
    let b = unsafe { NSButton::buttonWithTitle_target_action(&ns(&tr(title)), None, None, mtm()) };
    b.setFont(Some(&interface_font(0.0, false)));
    on(&b, f);
    b
}

/// Tells check boxes from other buttons.
pub const CHECK: &str = "check";
pub const HEADING: &str = "heading";

pub fn check(title: &str, value: bool, f: impl Fn(bool) + 'static) -> Retained<NSButton> {
    // SAFETY: the target is set right after.
    let b = unsafe { NSButton::checkboxWithTitle_target_action(&ns(&tr(title)), None, None, mtm()) };
    b.setIdentifier(Some(&ns(CHECK)));
    b.setFont(Some(&interface_font(0.0, false)));
    set_checked(&b, value);
    let weak = objc2::rc::Weak::new(&*b);
    on(&b, move || {
        if let Some(b) = weak.load() {
            f(checked(&b));
        }
    });
    b
}

pub fn checked(b: &NSButton) -> bool {
    b.state() == NSControlStateValueOn
}

pub fn set_checked(b: &NSButton, value: bool) {
    b.setState(if value { NSControlStateValueOn } else { NSControlStateValueOff });
}

/// A list to choose from. `f` gets the position.
pub fn choice(items: &[String], selected: usize, f: impl Fn(usize) + 'static) -> Retained<NSPopUpButton> {
    let p = NSPopUpButton::initWithFrame_pullsDown(NSPopUpButton::alloc(mtm()), NSRect::ZERO, false);
    p.setFont(Some(&interface_font(0.0, false)));
    set_items(&p, items, selected);
    let weak = objc2::rc::Weak::new(&*p);
    on(&p, move || {
        if let Some(i) = weak.load().and_then(|p| usize::try_from(p.indexOfSelectedItem()).ok()) {
            f(i);
        }
    });
    p
}

/// Some words next to each other, of which one is chosen.
pub fn segments(names: &[&str], selected: usize, f: impl Fn(usize) + 'static) -> Retained<NSSegmentedControl> {
    let labels: Vec<_> = names.iter().map(|n| ns(n)).collect();
    // SAFETY: there is no target yet.
    let c = unsafe {
        NSSegmentedControl::segmentedControlWithLabels_trackingMode_target_action(
            &NSArray::from_retained_slice(&labels), NSSegmentSwitchTracking::SelectOne, None, None, mtm(),
        )
    };
    c.setSelectedSegment(selected as isize);
    let weak = objc2::rc::Weak::new(&*c);
    on(&c, move || {
        if let Some(c) = weak.load() {
            f(c.selectedSegment().max(0) as usize);
        }
    });
    c
}

pub fn set_items(p: &NSPopUpButton, items: &[String], selected: usize) {
    p.removeAllItems();
    // Unlike the button's own function, this allows the same text twice.
    if let Some(menu) = p.menu() {
        for i in items {
            menu.addItem(&menu_item(i, "", NSEventModifierFlags::empty()));
        }
    }
    p.selectItemAtIndex(selected as isize);
}

/// `f` runs with every change.
pub fn field(value: &str, f: impl Fn(String) + 'static) -> Retained<NSTextField> {
    let t = NSTextField::textFieldWithString(&ns(value), mtm());
    t.setFont(Some(&interface_font(0.0, false)));
    on_text(&t, f);
    t
}

/// What a field for a number tells: whether it has the keyboard, and the keys
/// up and down.
#[derive(Default)]
pub struct Listener {
    focus: RefCell<Option<Box<dyn Fn(bool)>>>,
    step: RefCell<Option<Box<dyn Fn(bool)>>>,
}

define_class!(
    #[unsafe(super(NSTextField, NSControl, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADNumberField"]
    #[ivars = Listener]
    struct NumberField;

    impl NumberField {
        #[unsafe(method(becomeFirstResponder))]
        fn become_first(&self) -> bool {
            let done: bool = unsafe { msg_send![super(self), becomeFirstResponder] };
            if let Some(f) = self.ivars().focus.borrow().as_ref().filter(|_| done) {
                f(true);
            }
            done
        }

        #[unsafe(method(textDidEndEditing:))]
        fn ended(&self, n: &NSNotification) {
            let _: () = unsafe { msg_send![super(self), textDidEndEditing: n] };
            if let Some(f) = &*self.ivars().focus.borrow() {
                f(false);
            }
        }

        /// The keys up and down change the number, as the arrows do.
        #[unsafe(method(textView:doCommandBySelector:))]
        fn key(&self, view: &NSTextView, command: Sel) -> bool {
            let up = command == sel!(moveUp:);
            let step = self.ivars().step.borrow();
            if let Some(f) = step.as_ref().filter(|_| up || command == sel!(moveDown:)) {
                f(up);
                true
            } else {
                drop(step);
                let known = NSTextField::class().instance_method(sel!(textView:doCommandBySelector:)).is_some();
                known && unsafe { msg_send![super(self), textView: view, doCommandBySelector: command] }
            }
        }
    }
);

impl NumberField {
    fn new(text: &str) -> Retained<NumberField> {
        let this = NumberField::alloc(mtm()).set_ivars(Listener::default());
        // SAFETY: this is how a view is initialised.
        let this: Retained<NumberField> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.setStringValue(&ns(text));
        this.setFont(Some(&interface_font(0.0, false)));
        if let Some(c) = this.cell() {
            c.setScrollable(true);
        }
        this
    }
}

/// A field for a number with arrows next to it.
#[derive(Clone)]
pub struct Spinner {
    pub view: Retained<NSStackView>,
    pub field: Retained<NSTextField>,
    stepper: Retained<NSStepper>,
    number: Retained<NumberField>,
}

impl Spinner {
    /// `f` runs with every valid change.
    pub fn new(value: f64, [min, max, step]: [f64; 3], f: impl Fn(f64) + Clone + 'static) -> Spinner {
        let stepper = NSStepper::new(mtm());
        stepper.setMinValue(min);
        stepper.setMaxValue(max);
        stepper.setIncrement(step);
        stepper.setValueWraps(false);
        stepper.setDoubleValue(value);
        let (s, g) = (stepper.clone(), f.clone());
        let number = NumberField::new(&shown(value));
        on_text(&number, move |t| {
            if let Ok(v) = t.trim().replace(',', ".").parse::<f64>() {
                if v.is_finite() {
                    let v = v.clamp(min, max);
                    s.setDoubleValue(v);
                    g(v);
                }
            }
        });
        // The fields belong to the arrows, not the other way round.
        let field = number.clone().into_super();
        let (t, s, g) = (field.clone(), objc2::rc::Weak::new(&*stepper), f.clone());
        on(&stepper, move || {
            if let Some(s) = s.load() {
                t.setStringValue(&ns(&shown(s.doubleValue())));
                g(s.doubleValue());
            }
        });
        let (t, s) = (objc2::rc::Weak::new(&*field), objc2::rc::Weak::new(&*stepper));
        *number.ivars().step.borrow_mut() = Some(Box::new(move |up| {
            if let (Some(t), Some(s)) = (t.load(), s.load()) {
                let v = s.doubleValue() + if up { step } else { -step };
                // Without noise in the last digits.
                let v = ((v * 1e9).round() / 1e9).clamp(min, max);
                s.setDoubleValue(v);
                t.setStringValue(&ns(&shown(v)));
                f(v);
            }
        }));
        width(&field, 70.0);
        let view = row(&[&field, &stepper]);
        view.setSpacing(2.0);
        Spinner { view, field, stepper, number }
    }

    /// Puts the arrows in front of the number, where they are seen only when
    /// `show_arrows` says so. The numbers of several rows line up like this.
    pub fn with_quiet_arrows(self, wide: f64, focus: impl Fn(bool) + 'static) -> Spinner {
        self.view.removeArrangedSubview(&self.stepper);
        self.view.insertArrangedSubview_atIndex(&self.stepper, 0);
        for c in self.field.constraints().iter().filter(|c| c.firstAttribute() == NSLayoutAttribute::Width) {
            c.setConstant(wide);
        }
        self.field.setAlignment(NSTextAlignment::Right);
        *self.number.ivars().focus.borrow_mut() = Some(Box::new(focus));
        self.show_arrows(false);
        self
    }

    pub fn show_arrows(&self, on: bool) {
        self.stepper.setAlphaValue(if on { 1.0 } else { 0.0 });
    }

    pub fn set(&self, value: f64) {
        self.stepper.setDoubleValue(value);
        // The user may be typing something that means the same.
        if self.field.stringValue().to_string().trim().parse() != Ok(value) {
            self.field.setStringValue(&ns(&shown(value)));
        }
    }
}

/// At most a few digits, so that nothing like 0.30000000000000004 shows up.
pub fn shown(v: f64) -> String {
    cygnus_core::numfmt::stream(v)
}

fn stack(views: &[&NSView], vertical: bool) -> Retained<NSStackView> {
    let s = NSStackView::stackViewWithViews(&NSArray::from_slice(views), mtm());
    s.setOrientation(if vertical {
        NSUserInterfaceLayoutOrientation::Vertical
    } else {
        NSUserInterfaceLayoutOrientation::Horizontal
    });
    s.setAlignment(if vertical { NSLayoutAttribute::Leading } else { NSLayoutAttribute::CenterY });
    s
}

pub fn row(views: &[&NSView]) -> Retained<NSStackView> {
    stack(views, false)
}

pub fn column(views: &[&NSView]) -> Retained<NSStackView> {
    stack(views, true)
}

pub fn inset(s: &NSStackView, by: f64) {
    s.setEdgeInsets(NSEdgeInsets { top: by, left: by, bottom: by, right: by });
}

/// Takes all the room that is left in a row or a column.
pub fn spacer() -> Retained<NSView> {
    let v = NSView::new(mtm());
    for o in [NSLayoutConstraintOrientation::Horizontal, NSLayoutConstraintOrientation::Vertical] {
        v.setContentHuggingPriority_forOrientation(1.0, o);
        v.setContentCompressionResistancePriority_forOrientation(1.0, o);
    }
    v
}

/// Holds a row that is as wide as there is room, and scrolls if it cannot be.
pub fn strip(row: &NSStackView) -> Retained<NSScrollView> {
    let s = NSScrollView::new(mtm());
    s.setDrawsBackground(false);
    s.setHorizontalScrollElasticity(NSScrollElasticity::Allowed);
    s.setVerticalScrollElasticity(NSScrollElasticity::None);
    s.setDocumentView(Some(row));
    row.setTranslatesAutoresizingMaskIntoConstraints(false);
    let clip = s.contentView();
    let wide = row.widthAnchor().constraintEqualToAnchor(&clip.widthAnchor());
    // Above that of what gives way, below that of a split view, which must not grow with it.
    wide.setPriority(240.0);
    let all = [
        wide,
        row.widthAnchor().constraintGreaterThanOrEqualToAnchor(&clip.widthAnchor()),
        row.leadingAnchor().constraintEqualToAnchor(&clip.leadingAnchor()),
        row.topAnchor().constraintEqualToAnchor(&clip.topAnchor()),
        s.heightAnchor().constraintEqualToAnchor(&row.heightAnchor()),
    ];
    all.iter().for_each(|c| c.setActive(true));
    s
}

pub fn separator() -> Retained<NSBox> {
    let b = NSBox::new(mtm());
    b.setBoxType(NSBoxType::Separator);
    b
}

/// Gives controls that have no words of their own those that stand beside them.
pub fn name_controls(v: &NSView, name: &str) {
    let name = name.trim_end_matches(':');
    if name.is_empty() {
        return;
    }
    let silent = match v.downcast_ref::<NSButton>() {
        // A popup button only tells its value.
        Some(b) => b.downcast_ref::<NSPopUpButton>().is_some() || b.title().is_empty(),
        None => match v.downcast_ref::<NSTextField>() {
            Some(f) => f.isEditable(),
            None => v.downcast_ref::<NSControl>().is_some() || v.downcast_ref::<NSTextView>().is_some(),
        },
    };
    if silent && v.accessibilityLabel().is_none_or(|l| l.is_empty()) {
        v.setAccessibilityLabel(Some(&ns(name)));
    }
    v.subviews().iter().for_each(|s| name_controls(&s, name));
}

/// Says something to those who listen instead of looking.
pub fn announce(text: &str) {
    let app = NSApplication::sharedApplication(mtm());
    // SAFETY: the names are constants, and the values have the types that belong to them.
    unsafe {
        let info = NSMutableDictionary::<NSString, AnyObject>::new();
        info.setObject_forKey(&*ns(text), objc2::runtime::ProtocolObject::from_ref(NSAccessibilityAnnouncementKey));
        let medium = NSNumber::new_isize(NSAccessibilityPriorityLevel::Medium.0);
        info.setObject_forKey(&*medium, objc2::runtime::ProtocolObject::from_ref(NSAccessibilityPriorityKey));
        if let Some(w) = app.mainWindow() {
            NSAccessibilityPostNotificationWithUserInfo(&w, NSAccessibilityAnnouncementRequestedNotification, Some(&info));
        }
    }
}

/// Labels in front of controls, lined up.
pub fn form(rows: &[(&str, &NSView)]) -> Retained<NSGridView> {
    let grid = NSGridView::gridViewWithNumberOfColumns_rows(2, 0, mtm());
    for (text, view) in rows {
        let l = label(text);
        name_controls(view, &l.stringValue().to_string());
        grid.addRowWithViews(&NSArray::from_slice(&[&*l as &NSView, view]));
    }
    grid.setRowAlignment(NSGridRowAlignment::FirstBaseline);
    grid.columnAtIndex(0).setXPlacement(NSGridCellPlacement::Trailing);
    grid
}

pub fn width(v: &NSView, w: f64) {
    v.widthAnchor().constraintEqualToConstant(w).setActive(true);
}

pub fn height(v: &NSView, h: f64) {
    v.heightAnchor().constraintEqualToConstant(h).setActive(true);
}

/// Puts a view into another one and lets it fill it.
pub fn fill(outer: &NSView, inner: &NSView) {
    fill_with(outer, inner, 0.0);
}

pub fn fill_with(outer: &NSView, inner: &NSView, margin: f64) {
    inner.setTranslatesAutoresizingMaskIntoConstraints(false);
    outer.addSubview(inner);
    for c in [
        inner.leadingAnchor().constraintEqualToAnchor_constant(&outer.leadingAnchor(), margin),
        inner.topAnchor().constraintEqualToAnchor_constant(&outer.topAnchor(), margin),
        outer.trailingAnchor().constraintEqualToAnchor_constant(&inner.trailingAnchor(), margin),
        outer.bottomAnchor().constraintEqualToAnchor_constant(&inner.bottomAnchor(), margin),
    ] {
        c.setActive(true);
    }
}

/// Makes the parts of a column as wide as the column.
pub fn stretch(column: &NSStackView, views: &[&NSView]) {
    let e = column.edgeInsets();
    for v in views {
        v.widthAnchor()
            .constraintEqualToAnchor_constant(&column.widthAnchor(), -(e.left + e.right))
            .setActive(true);
    }
}

define_class!(
    /// Hears when the pointer comes and goes.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADPointer"]
    #[ivars = Box<dyn Fn(bool)>]
    struct Pointer;

    impl Pointer {
        #[unsafe(method(mouseEntered:))]
        fn entered(&self, _: &NSEvent) {
            (self.ivars())(true)
        }

        #[unsafe(method(mouseExited:))]
        fn exited(&self, _: &NSEvent) {
            (self.ivars())(false)
        }
    }
);

/// Runs `f` when the pointer comes to a view and when it leaves.
pub fn on_pointer(view: &NSView, f: impl Fn(bool) + 'static) {
    let pointer = Pointer::alloc(mtm()).set_ivars(Box::new(f));
    let pointer: Retained<Pointer> = unsafe { msg_send![super(pointer), init] };
    let options = NSTrackingAreaOptions::MouseEnteredAndExited | NSTrackingAreaOptions::ActiveInKeyWindow | NSTrackingAreaOptions::InVisibleRect;
    // SAFETY: the owner stays alive with the view that has the area.
    let area = unsafe {
        NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), NSRect::ZERO, options, Some(&pointer), None)
    };
    view.addTrackingArea(&area);
    attach(view, sel!(mouseEntered:), &pointer);
}

define_class!(
    /// Starts at the top, as scrolling content should.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADFlipped"]
    pub struct Flipped;

    impl Flipped {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }
    }
);

/// Scrolls up and down, with the content as wide as the view.
pub fn scrolling(content: &NSView) -> Retained<NSScrollView> {
    let s = NSScrollView::new(mtm());
    s.setHasVerticalScroller(true);
    s.setDrawsBackground(false);
    let holder: Retained<Flipped> = unsafe { msg_send![Flipped::alloc(mtm()), init] };
    fill(&holder, content);
    holder.setTranslatesAutoresizingMaskIntoConstraints(false);
    s.setDocumentView(Some(&holder));
    let clip = s.contentView();
    for c in [
        holder.leadingAnchor().constraintEqualToAnchor(&clip.leadingAnchor()),
        holder.topAnchor().constraintEqualToAnchor(&clip.topAnchor()),
        holder.widthAnchor().constraintEqualToAnchor(&clip.widthAnchor()),
    ] {
        c.setActive(true);
    }
    s
}

pub fn menu_item(title: &str, key: &str, modifiers: NSEventModifierFlags) -> Retained<NSMenuItem> {
    // SAFETY: without an action nothing can be called wrongly.
    let i = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(NSMenuItem::alloc(mtm()), &ns(title), None, &ns(key))
    };
    i.setKeyEquivalentModifierMask(modifiers);
    i
}

pub fn menu(title: &str) -> Retained<NSMenu> {
    NSMenu::initWithTitle(NSMenu::alloc(mtm()), &ns(title))
}

/// An entry of a menu that opens at the mouse.
pub fn add_item(menu: &NSMenu, title: &str, enabled: bool, f: impl Fn() + 'static) {
    let i = menu_item(title, "", NSEventModifierFlags::empty());
    if enabled {
        on_item(&i, f);
    }
    menu.addItem(&i);
}

/// Shows a message. Returns the position of the button that was pressed.
pub fn ask(title: &str, text: &str, buttons: &[&str], warning: bool) -> usize {
    let a = NSAlert::new(mtm());
    a.setMessageText(&ns(&tr(title)));
    a.setInformativeText(&ns(&tr(text)));
    if warning {
        a.setAlertStyle(NSAlertStyle::Warning);
    }
    for b in buttons {
        a.addButtonWithTitle(&ns(&tr(b)));
    }
    (a.runModal() - NSAlertFirstButtonReturn).max(0) as usize
}

/// Asks for a line of text.
pub fn ask_text(title: &str, text: &str, value: &str) -> Option<String> {
    let a = NSAlert::new(mtm());
    a.setMessageText(&ns(&tr(title)));
    a.setInformativeText(&ns(&tr(text)));
    a.addButtonWithTitle(&ns(&tr("OK")));
    a.addButtonWithTitle(&ns(&tr("Cancel")));
    let f = NSTextField::textFieldWithString(&ns(value), mtm());
    f.setFrame(NSRect::new(NSPoint::ZERO, NSSize::new(260.0, 24.0)));
    a.setAccessoryView(Some(&f));
    a.window().setInitialFirstResponder(Some(&f));
    (a.runModal() == NSAlertFirstButtonReturn).then(|| f.stringValue().to_string())
}

pub fn to_url(path: &str) -> Retained<NSURL> {
    NSURL::fileURLWithPath(&ns(path))
}

pub fn from_url(url: &NSURL) -> Option<String> {
    url.isFileURL().then(|| url.path()).flatten().map(|p| p.to_string())
}

/// With the program that the user has for such files.
pub fn open_file(path: &str) {
    NSWorkspace::sharedWorkspace().openURL(&to_url(path));
}

pub fn open_url(url: &str) {
    if let Some(url) = NSURL::URLWithString(&ns(url)) {
        NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

/// Asks where to save a file, starting from a suggestion.
pub fn save_panel(title: &str, suggestion: &str) -> Option<String> {
    let p = NSSavePanel::savePanel(mtm());
    p.setTitle(Some(&ns(title)));
    p.setMessage(Some(&ns(title)));
    let (folder, name) = suggestion.rsplit_once('/').unwrap_or(("", suggestion));
    p.setNameFieldStringValue(&ns(name));
    if !folder.is_empty() {
        p.setDirectoryURL(Some(&to_url(folder)));
    }
    if p.runModal() != NSModalResponseOK {
        return None;
    }
    let path = p.URL().and_then(|u| from_url(&u))?;
    if crate::resources::is_ours(&path) {
        ask("This folder belongs to a program", "Nothing can be saved there. Please choose another folder.", &["OK"], true);
        return None;
    }
    Some(path)
}

pub fn open_panel(folders: bool, several: bool) -> Vec<String> {
    let p = NSOpenPanel::openPanel(mtm());
    p.setCanChooseFiles(!folders);
    p.setCanChooseDirectories(folders);
    p.setAllowsMultipleSelection(several);
    if p.runModal() != NSModalResponseOK {
        return Vec::new();
    }
    p.URLs().iter().filter_map(|u| from_url(&u)).collect()
}

pub fn copy(text: &str) {
    let board = NSPasteboard::generalPasteboard();
    board.clearContents();
    // SAFETY: the type is a constant.
    board.setString_forType(&ns(text), unsafe { NSPasteboardTypeString });
}

/// `#rrggbb`, `#aarrggbb` as in editor colour schemes, or a name.
pub fn color(text: &str) -> Option<Retained<NSColor>> {
    let part = |i: usize| u8::from_str_radix(text.get(i..i + 2)?, 16).ok().map(|v| v as f32 / 255.0);
    let c = if text.starts_with('#') && text.len() == 9 {
        [part(3)?, part(5)?, part(7)?, part(1)?]
    } else {
        cygnus_core::color::parse(text.as_bytes())?
    };
    Some(of_color(c))
}

pub fn of_color(c: [f32; 4]) -> Retained<NSColor> {
    let [r, g, b, a] = c.map(f64::from);
    NSColor::colorWithSRGBRed_green_blue_alpha(r, g, b, a)
}

/// The font for controls, `step` points larger than normal.
pub fn interface_font(step: f64, bold: bool) -> Retained<NSFont> {
    let size = (settings::number("advanced/applicationFontSize").clamp(6.0, 72.0) + step).max(6.0);
    let f = font(&settings::text("advanced/applicationFontFamily"), size);
    if bold { bolder(&f) } else { f }
}

pub fn bolder(f: &NSFont) -> Retained<NSFont> {
    NSFontManager::sharedFontManager(mtm()).convertFont_toHaveTrait(f, NSFontTraitMask::BoldFontMask)
}

fn is_bold(f: &NSFont) -> bool {
    NSFontManager::sharedFontManager(mtm()).traitsOfFont(f).contains(NSFontTraitMask::BoldFontMask)
}

/// Gives all controls in all windows the font from the preferences if it has changed.
pub fn apply_interface_font() {
    thread_local!(static LAST: std::cell::RefCell<Option<Retained<NSFont>>> = const { std::cell::RefCell::new(None) });
    let new = interface_font(0.0, false);
    // Until the first change it is what the settings had at the start.
    let old = LAST.with(|l| l.borrow_mut().replace(new.clone())).unwrap_or_else(|| new.clone());
    if old.fontName() == new.fontName() && old.pointSize() == new.pointSize() {
        return;
    }
    fn walk(v: &NSView, old: &NSFont) {
        if let Some(c) = v.downcast_ref::<NSControl>() {
            if let Some(f) = c.font().filter(|f| f.familyName() == old.familyName()) {
                c.setFont(Some(&interface_font(f.pointSize() - old.pointSize(), is_bold(&f))));
            }
        }
        if let Some(t) = v.downcast_ref::<NSTableView>() {
            t.setRowHeight(row_height());
            t.reloadData();
        }
        v.subviews().iter().for_each(|v| walk(&v, old));
    }
    for w in NSApplication::sharedApplication(mtm()).windows().iter() {
        if let Some(v) = w.contentView() {
            walk(&v, &old);
        }
    }
}

/// Room for a line in a table.
pub fn row_height() -> f64 {
    (interface_font(0.0, false).pointSize() * 1.35).ceil()
}

/// The system's font for code, which is not listed with the others.
pub const MONO: &str = "SF Mono";

/// Without a family it is the one of the interface.
pub fn font(family: &str, size: f64) -> Retained<NSFont> {
    let own = if family.is_empty() { settings::text("advanced/applicationFontFamily") } else { String::new() };
    let family = if own.is_empty() { family } else { &own };
    let size = if size >= 1.0 { size } else { NSFont::systemFontSize() };
    if family == MONO {
        // SAFETY: the weight is a constant.
        return NSFont::monospacedSystemFontOfSize_weight(size, unsafe { NSFontWeightRegular });
    }
    let found = NSFontManager::sharedFontManager(mtm()).fontWithFamily_traits_weight_size(
        &ns(family),
        NSFontTraitMask::empty(),
        5,
        size,
    );
    found.unwrap_or_else(|| NSFont::systemFontOfSize(size))
}

/// Text with a font and colours.
pub fn styled(text: &str, font: &NSFont, color: Option<&NSColor>, back: Option<&NSColor>) -> Retained<NSMutableAttributedString> {
    let s = NSMutableAttributedString::initWithString(NSMutableAttributedString::alloc(), &ns(text));
    let all = NSRange::new(0, s.length());
    // SAFETY: the values have the types that belong to the names.
    unsafe {
        s.addAttribute_value_range(NSFontAttributeName, font, all);
        if let Some(c) = color {
            s.addAttribute_value_range(NSForegroundColorAttributeName, c, all);
        }
        if let Some(c) = back {
            s.addAttribute_value_range(NSBackgroundColorAttributeName, c, all);
        }
    }
    s
}


/// Asks something with controls of its own. Returns which button was pressed;
/// the last one also belongs to the escape key.
pub fn dialog(title: &str, content: &NSView, buttons: &[&str]) -> usize {
    let bar = row(&[&spacer()]);
    // The first one is on the right, where it is expected.
    for (i, name) in buttons.iter().enumerate().rev() {
        let b = button(name, move || NSApplication::sharedApplication(mtm()).stopModalWithCode(i as isize));
        if i == 0 {
            b.setKeyEquivalent(&ns("\r"));
        } else if i + 1 == buttons.len() {
            b.setKeyEquivalent(&ns("\u{1b}"));
        }
        bar.addArrangedSubview(&b);
    }
    let all = column(&[content, &bar]);
    all.setSpacing(12.0);
    inset(&all, 16.0);
    stretch(&all, &[content, &bar]);
    let w = window(title, &all, NSWindowStyleMask::Titled);
    w.setAnimationBehavior(NSWindowAnimationBehavior::None);
    let answer = NSApplication::sharedApplication(mtm()).runModalForWindow(&w);
    w.orderOut(None);
    usize::try_from(answer).unwrap_or(buttons.len() - 1)
}

/// A window as large as its content, in the middle of the screen.
pub fn window(title: &str, content: &NSView, style: NSWindowStyleMask) -> Retained<NSWindow> {
    // SAFETY: the window is released with the last reference, not when closed.
    let w = unsafe {
        let w = NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm()),
            NSRect::new(NSPoint::ZERO, NSSize::new(200.0, 100.0)),
            style,
            NSBackingStoreType::Buffered,
            false,
        );
        w.setReleasedWhenClosed(false);
        w
    };
    w.setTitle(&ns(&tr(title)));
    w.setTitlebarAppearsTransparent(true);
    w.setBackgroundColor(Some(&crate::look::panel()));
    w.setTabbingMode(NSWindowTabbingMode::Disallowed);
    w.setContentView(Some(content));
    w.setContentSize(content.fittingSize());
    w.center();
    w
}

type Waiting = std::collections::HashMap<u64, Box<dyn FnOnce(Box<dyn std::any::Any + Send>)>>;
thread_local!(static WAITING: std::cell::RefCell<(u64, Waiting)> = std::cell::RefCell::default());

/// Works in the background and then calls `done` on the main thread.
pub fn background<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static, done: impl FnOnce(T) + 'static) {
    let id = WAITING.with(|w| {
        let mut w = w.borrow_mut();
        w.0 += 1;
        let id = w.0;
        w.1.insert(id, Box::new(move |r| {
            if let Ok(r) = r.downcast::<T>() {
                done(*r);
            }
        }));
        id
    });
    std::thread::spawn(move || {
        let result: Box<dyn std::any::Any + Send> = Box::new(work());
        dispatch2::DispatchQueue::main().exec_async(move || later(move || {
            let done = WAITING.with(|w| w.borrow_mut().1.remove(&id));
            if let Some(f) = done {
                f(result);
            }
        }));
    });
}
