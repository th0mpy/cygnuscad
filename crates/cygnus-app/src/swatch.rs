//! Colours in a grid, to look at rather than to read.

use crate::{look, ui};
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{define_class, msg_send, AnyThread, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, RefCell};

pub type Named = (String, [u8; 4]);

/// The room for one colour, in points.
pub const CELL: f64 = 22.0;

type Handler = RefCell<Option<Box<dyn Fn(usize)>>>;

#[derive(Default)]
pub struct State {
    colors: RefCell<Vec<Named>>,
    chosen: Cell<Option<usize>>,
    /// The one below the mouse, or chosen with the keyboard.
    pointed: Handler,
    clicked: Handler,
    opened: Handler,
    /// Pointing at a colour is enough to choose it.
    follows: Cell<bool>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADSwatches"]
    #[ivars = State]
    pub struct Swatches;

    unsafe impl NSObjectProtocol for Swatches {}

    impl Swatches {
        #[unsafe(method(isFlipped))]
        fn is_flipped(&self) -> bool {
            true
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            !self.ivars().follows.get()
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let size = NSSize::new(size.width, self.height(size.width));
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.setNeedsDisplay(true);
        }

        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, dirty: NSRect) {
            self.draw(dirty);
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            if self.ivars().follows.get() {
                if let Some(i) = self.at(e) {
                    self.choose(i);
                }
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            let Some(i) = self.at(e) else { return };
            self.choose(i);
            let twice = e.clickCount() == 2;
            let handler = if twice { &self.ivars().opened } else { &self.ivars().clicked };
            if let Some(f) = &*handler.borrow() {
                f(i);
            }
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            match (e.keyCode(), self.chosen()) {
                (36 | 76, Some(i)) => {
                    if let Some(f) = &*self.ivars().opened.borrow() {
                        f(i);
                    }
                }
                (code @ 123..=126, _) => self.go(code),
                _ => {
                    let _: () = unsafe { msg_send![super(self), keyDown: e] };
                }
            }
        }

        #[unsafe(method(becomeFirstResponder))]
        fn become_first(&self) -> bool {
            self.setNeedsDisplay(true);
            true
        }

        #[unsafe(method_id(view:stringForToolTip:point:userData:))]
        fn tool_tip(&self, _: &NSView, _: NSInteger, at: NSPoint, _: *mut std::ffi::c_void) -> Retained<NSString> {
            let name = self.index(at).and_then(|i| self.name(i));
            ui::ns(&name.unwrap_or_default())
        }

        #[unsafe(method(isAccessibilityElement))]
        fn is_accessible(&self) -> bool {
            true
        }

        #[unsafe(method_id(accessibilityRole))]
        fn role(&self) -> Option<Retained<NSString>> {
            // SAFETY: the name is a constant.
            Some(unsafe { NSAccessibilityListRole }.copy())
        }

        #[unsafe(method_id(accessibilityLabel))]
        fn title(&self) -> Option<Retained<NSString>> {
            Some(ui::ns(&crate::i18n::tr("Colors")))
        }

        #[unsafe(method_id(accessibilityValue))]
        fn value(&self) -> Option<Retained<objc2::runtime::AnyObject>> {
            self.chosen().and_then(|i| self.name(i)).map(|n| ui::ns(&n).into_super().into_super())
        }
    }
);

impl Swatches {
    /// With `follows` a colour is chosen by pointing at it.
    pub fn new(follows: bool) -> Retained<Swatches> {
        let this = Swatches::alloc(ui::mtm()).set_ivars(State { follows: Cell::new(follows), ..State::default() });
        // SAFETY: this is how a view is initialised.
        let this: Retained<Swatches> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.setAutoresizingMask(NSAutoresizingMaskOptions::ViewWidthSizable);
        let options = NSTrackingAreaOptions::MouseMoved | NSTrackingAreaOptions::ActiveAlways | NSTrackingAreaOptions::InVisibleRect;
        // SAFETY: the owner is the view that keeps the area.
        let area = unsafe {
            NSTrackingArea::initWithRect_options_owner_userInfo(NSTrackingArea::alloc(), NSRect::ZERO, options, Some(&this), None)
        };
        this.addTrackingArea(&area);
        this
    }

    pub fn set(&self, colors: Vec<Named>) {
        *self.ivars().colors.borrow_mut() = colors;
        self.ivars().chosen.set(None);
        self.setFrameSize(self.frame().size);
        self.removeAllToolTips();
        if !self.ivars().follows.get() {
            let all = NSRect::new(NSPoint::ZERO, NSSize::new(10000.0, 100000.0));
            // SAFETY: the view answers for its own names and outlives them.
            unsafe { self.addToolTipRect_owner_userData(all, self, std::ptr::null_mut()) };
        }
    }

    pub fn on_point(&self, f: impl Fn(usize) + 'static) {
        *self.ivars().pointed.borrow_mut() = Some(Box::new(f));
    }

    pub fn on_click(&self, f: impl Fn(usize) + 'static) {
        *self.ivars().clicked.borrow_mut() = Some(Box::new(f));
    }

    pub fn on_open(&self, f: impl Fn(usize) + 'static) {
        *self.ivars().opened.borrow_mut() = Some(Box::new(f));
    }

    pub fn chosen(&self) -> Option<usize> {
        self.ivars().chosen.get()
    }

    pub fn name(&self, i: usize) -> Option<String> {
        self.ivars().colors.borrow().get(i).map(|c| c.0.clone())
    }

    fn columns(&self, width: f64) -> usize {
        ((width / CELL) as usize).max(1)
    }

    pub fn height(&self, width: f64) -> f64 {
        self.ivars().colors.borrow().len().div_ceil(self.columns(width)) as f64 * CELL
    }

    pub fn choose(&self, i: usize) {
        if i >= self.ivars().colors.borrow().len() || self.ivars().chosen.replace(Some(i)) == Some(i) {
            return;
        }
        self.scrollRectToVisible(self.cell(i));
        self.setNeedsDisplay(true);
        // SAFETY: the name is a constant and the view an element.
        unsafe { NSAccessibilityPostNotification(self, NSAccessibilityValueChangedNotification) };
        if let Some(f) = &*self.ivars().pointed.borrow() {
            f(i);
        }
    }

    /// To the next one in the direction of an arrow key.
    pub fn go(&self, code: u16) {
        let count = self.ivars().colors.borrow().len();
        let row = self.columns(self.bounds().size.width);
        let Some(now) = self.chosen() else { return self.choose(0) };
        let new = match code {
            123 => now.checked_sub(1),
            124 => Some(now + 1),
            125 => Some(now + row),
            _ => now.checked_sub(row),
        };
        if let Some(i) = new.filter(|i| *i < count) {
            self.choose(i);
        }
    }

    fn cell(&self, i: usize) -> NSRect {
        let n = self.columns(self.bounds().size.width);
        NSRect::new(NSPoint::new((i % n) as f64 * CELL, (i / n) as f64 * CELL), NSSize::new(CELL, CELL))
    }

    fn index(&self, p: NSPoint) -> Option<usize> {
        let n = self.columns(self.bounds().size.width);
        if p.x < 0.0 || p.y < 0.0 || p.x >= n as f64 * CELL {
            return None;
        }
        let i = (p.y / CELL) as usize * n + (p.x / CELL) as usize;
        (i < self.ivars().colors.borrow().len()).then_some(i)
    }

    fn at(&self, e: &NSEvent) -> Option<usize> {
        self.index(self.convertPoint_fromView(e.locationInWindow(), None))
    }

    fn draw(&self, dirty: NSRect) {
        for (i, (_, c)) in self.ivars().colors.borrow().iter().enumerate() {
            let r = self.cell(i);
            if r.origin.y > dirty.origin.y + dirty.size.height || r.origin.y + CELL < dirty.origin.y {
                continue;
            }
            let inner = |by: f64| NSRect::new(NSPoint::new(r.origin.x + by, r.origin.y + by), NSSize::new(CELL - 2.0 * by, CELL - 2.0 * by));
            let round = |by: f64, radius: f64| NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(inner(by), radius, radius);
            ui::of_color(c.map(|v| v as f32 / 255.0)).set();
            round(2.0, 4.0).fill();
            // So that colours like that of the background have an edge.
            look::ink().colorWithAlphaComponent(0.2).set();
            round(2.5, 3.5).stroke();
            if self.chosen() == Some(i) {
                look::ink().set();
                let p = round(1.0, 5.0);
                p.setLineWidth(2.0);
                p.stroke();
            }
        }
    }
}
