//! The 3D view: shows a scene and turns mouse input into camera moves.

use crate::navigate::{self, Drag, BUTTONS, DRAGS};
use crate::{settings, ui};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use objc2_quartz_core::{CALayer, CAMetalLayer};
use cygnus_core::camera::{Camera, Projection};
use cygnus_render::scheme::Scheme;
use cygnus_render::{point_behind, Cut, Extras, Image, Mark, Renderer, Scene, Stage};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub enum Event {
    /// The camera was moved here.
    Moved,
    /// A click without a drag, on a pixel.
    Click([u32; 2]),
    /// The right button, with the event for a menu.
    Menu([u32; 2], Retained<NSEvent>),
    Hover([u32; 2]),
    Files(Vec<String>),
    /// A letter was typed while the view has the keyboard.
    Key(char),
    /// The system has changed between light and dark.
    Appearance,
    /// Drawing failed.
    Trouble(String),
}

type Handler = Box<dyn Fn(Event)>;

pub struct State {
    /// Belongs to the back, which can be larger than this view.
    layer: Retained<CAMetalLayer>,
    back: Retained<Back>,
    /// What is drawn as the stage, and what it is about to be.
    stage: Cell<Stage>,
    growing: RefCell<Option<Retained<NSTimer>>>,
    renderer: RefCell<Option<Renderer>>,
    scene: RefCell<Rc<Scene>>,
    camera: RefCell<Camera>,
    scheme: RefCell<Scheme>,
    extras: Cell<Extras>,
    cut: Cell<Option<Cut>>,
    pale: Cell<bool>,
    marks: RefCell<Vec<Mark>>,
    moved: Cell<bool>,
    /// It has a shape of its own, which has to be seen.
    shaped: Cell<bool>,
    /// It will be painted soon.
    waiting: Cell<bool>,
    /// Runs until the picture has been the same for a moment.
    settling: RefCell<Option<Retained<NSTimer>>>,
    /// How many seconds smooth edges took the last time.
    effort: Cell<f64>,
    last: Cell<NSPoint>,
    handler: RefCell<Option<Handler>>,
}

define_class!(
    /// Has the picture, also where panels cover it. The view in front of it takes the mouse.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADBack"]
    #[ivars = Retained<CAMetalLayer>]
    pub struct Back;

    unsafe impl NSObjectProtocol for Back {}

    impl Back {
        #[unsafe(method_id(makeBackingLayer))]
        fn make_layer(&self) -> Retained<CALayer> {
            self.ivars().clone().into_super()
        }

        #[unsafe(method(wantsUpdateLayer))]
        fn wants_update_layer(&self) -> bool {
            true
        }

        #[unsafe(method(updateLayer))]
        fn update_layer(&self) {}

        #[unsafe(method(isAccessibilityElement))]
        fn is_accessible(&self) -> bool {
            false
        }
    }
);

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADView3D"]
    #[ivars = State]
    pub struct View3d;

    unsafe impl NSObjectProtocol for View3d {}

    impl View3d {
        #[unsafe(method(wantsUpdateLayer))]
        fn wants_update_layer(&self) -> bool {
            true
        }

        #[unsafe(method(updateLayer))]
        fn update_layer(&self) {
            self.paint(self.is_quick());
            self.settle();
        }

        #[unsafe(method(setFrameSize:))]
        fn set_frame_size(&self, size: NSSize) {
            let _: () = unsafe { msg_send![super(self), setFrameSize: size] };
            self.fit();
        }

        #[unsafe(method(viewDidChangeBackingProperties))]
        fn backing_changed(&self) {
            self.fit();
        }

        #[unsafe(method(viewDidChangeEffectiveAppearance))]
        fn appearance_changed(&self) {
            self.tell(Event::Appearance);
        }

        #[unsafe(method(viewDidMoveToWindow))]
        fn moved_to_window(&self) {
            self.fit();
        }

        #[unsafe(method(acceptsFirstResponder))]
        fn accepts_first_responder(&self) -> bool {
            true
        }

        /// A frame shows where the keyboard is, but only to those who use it to get here.
        #[unsafe(method(becomeFirstResponder))]
        fn become_first(&self) -> bool {
            let now = NSApplication::sharedApplication(ui::mtm()).currentEvent();
            if now.is_some_and(|e| e.r#type() == NSEventType::KeyDown) {
                if let Some(l) = self.layer() {
                    l.setBorderColor(Some(&NSColor::keyboardFocusIndicatorColor().CGColor()));
                    l.setBorderWidth(3.0);
                }
            }
            true
        }

        #[unsafe(method(resignFirstResponder))]
        fn resign_first(&self) -> bool {
            self.frame_shape();
            true
        }

        #[unsafe(method(isAccessibilityElement))]
        fn is_accessible(&self) -> bool {
            true
        }

        #[unsafe(method_id(accessibilityRole))]
        fn role(&self) -> Option<Retained<NSString>> {
            // SAFETY: the name is a constant.
            Some(unsafe { NSAccessibilityImageRole }.copy())
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(keyDown:))]
        fn key_down(&self, e: &NSEvent) {
            let text = e.charactersIgnoringModifiers().map(|c| c.to_string()).unwrap_or_default();
            let plain = !e.modifierFlags().intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control);
            let shift = e.modifierFlags().contains(NSEventModifierFlags::Shift);
            // The tab key. The order is worked out here, as the panels come and go.
            if let (true, 48, Some(w)) = (plain, e.keyCode(), self.window()) {
                w.recalculateKeyViewLoop();
                return if shift { w.selectKeyViewPrecedingView(self) } else { w.selectKeyViewFollowingView(self) };
            }
            if plain && self.steer(e.keyCode(), text.chars().next(), shift) {
                return;
            }
            match text.chars().next() {
                // Escape ends what a letter began.
                Some(c) if plain && matches!(c, 'a' | 'd' | '\u{1b}') => self.tell(Event::Key(c)),
                _ => {
                    let _: () = unsafe { msg_send![super(self), keyDown: e] };
                }
            }
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            if let Some(w) = self.window() {
                w.makeFirstResponder(Some(self));
            }
            self.press(e);
            if e.clickCount() == 2 {
                self.center_on(self.pixel(e));
            }
        }

        #[unsafe(method(rightMouseDown:))]
        fn right_mouse_down(&self, e: &NSEvent) {
            self.press(e);
        }

        #[unsafe(method(otherMouseDown:))]
        fn other_mouse_down(&self, e: &NSEvent) {
            self.press(e);
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            self.drag(e, 0);
        }

        #[unsafe(method(rightMouseDragged:))]
        fn right_mouse_dragged(&self, e: &NSEvent) {
            self.drag(e, 2);
        }

        #[unsafe(method(otherMouseDragged:))]
        fn other_mouse_dragged(&self, e: &NSEvent) {
            self.drag(e, 1);
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            if !self.ivars().moved.get() && e.clickCount() == 1 {
                self.tell(Event::Click(self.pixel(e)));
            }
        }

        #[unsafe(method(rightMouseUp:))]
        fn right_mouse_up(&self, e: &NSEvent) {
            if !self.ivars().moved.get() {
                self.tell(Event::Menu(self.pixel(e), e.copy()));
            }
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            self.tell(Event::Hover(self.pixel(e)));
        }

        #[unsafe(method(scrollWheel:))]
        fn scroll_wheel(&self, e: &NSEvent) {
            let shift = e.modifierFlags().contains(NSEventModifierFlags::Shift);
            // With shift, a mouse wheel scrolls sideways.
            let d = if shift && e.scrollingDeltaY() == 0.0 { e.scrollingDeltaX() } else { e.scrollingDeltaY() };
            // A trackpad counts pixels, a wheel lines.
            let steps = if e.hasPreciseScrollingDeltas() { d * 4.0 } else { d.signum() * d.abs().clamp(1.0, 5.0) * 120.0 };
            if d != 0.0 {
                self.wheel(e, steps, shift);
            }
        }

        #[unsafe(method(magnifyWithEvent:))]
        fn magnify(&self, e: &NSEvent) {
            self.wheel(e, e.magnification() * 1000.0, false);
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking(&self) {
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
            for a in self.trackingAreas().iter() {
                self.removeTrackingArea(&a);
            }
            let options = NSTrackingAreaOptions::MouseMoved
                | NSTrackingAreaOptions::ActiveInKeyWindow
                | NSTrackingAreaOptions::InVisibleRect;
            // SAFETY: the owner is this view, which outlives its tracking areas.
            let area = unsafe {
                NSTrackingArea::initWithRect_options_owner_userInfo(
                    <NSTrackingArea as objc2::AnyThread>::alloc(),
                    NSRect::ZERO,
                    options,
                    Some(self),
                    None,
                )
            };
            self.addTrackingArea(&area);
        }
    }

    unsafe impl NSDraggingDestination for View3d {
        #[unsafe(method(draggingEntered:))]
        fn dragging_entered(&self, _: &ProtocolObject<dyn NSDraggingInfo>) -> NSDragOperation {
            NSDragOperation::Copy
        }

        #[unsafe(method(performDragOperation:))]
        fn perform_drag(&self, info: &ProtocolObject<dyn NSDraggingInfo>) -> bool {
            let files = dropped_files(&info.draggingPasteboard());
            let any = !files.is_empty();
            if any {
                self.tell(Event::Files(files));
            }
            any
        }
    }
);

/// The files that were dropped somewhere.
pub fn dropped_files(board: &NSPasteboard) -> Vec<String> {
    let items = board.pasteboardItems();
    let items = items.iter().flat_map(|i| i.iter());
    // SAFETY: the type is a constant.
    let urls = items.filter_map(|i| i.stringForType(unsafe { NSPasteboardTypeFileURL }));
    urls.filter_map(|u| NSURL::URLWithString(&u).and_then(|u| ui::from_url(&u))).collect()
}

impl View3d {
    pub fn new(scheme: Scheme) -> Retained<View3d> {
        let layer = CAMetalLayer::new();
        layer.setOpaque(true);
        let back = Back::alloc(ui::mtm()).set_ivars(layer.clone());
        // SAFETY: this is how a view is initialised.
        let back: Retained<Back> = unsafe { msg_send![super(back), initWithFrame: NSRect::ZERO] };
        back.setWantsLayer(true);
        back.setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::DuringViewResize);
        let state = State {
            layer,
            back,
            stage: Cell::new(Stage::under(None)),
            growing: RefCell::default(),
            shaped: Cell::new(false),
            renderer: RefCell::default(),
            scene: RefCell::default(),
            pale: Cell::new(false),
            camera: RefCell::default(),
            scheme: RefCell::new(scheme),
            extras: Cell::default(),
            cut: Cell::default(),
            marks: RefCell::default(),
            moved: Cell::new(false),
            waiting: Cell::new(false),
            settling: RefCell::default(),
            effort: Cell::new(1.0),
            last: Cell::new(NSPoint::ZERO),
            handler: RefCell::default(),
        };
        let this = View3d::alloc(ui::mtm()).set_ivars(state);
        let this: Retained<View3d> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.setWantsLayer(true);
        this.setLayerContentsRedrawPolicy(NSViewLayerContentsRedrawPolicy::DuringViewResize);
        // SAFETY: the type is a constant.
        this.registerForDraggedTypes(&NSArray::from_slice(&[unsafe { NSPasteboardTypeFileURL }]));
        // SAFETY: the layer lives as long as this view, which owns the renderer.
        let renderer = unsafe { Renderer::for_layer(Retained::as_ptr(&this.ivars().layer) as *mut _) };
        match renderer {
            Ok(r) => *this.ivars().renderer.borrow_mut() = Some(r),
            Err(e) => eprintln!("{}: {e}", crate::about::NAME),
        }
        this
    }

    pub fn on_event(&self, f: impl Fn(Event) + 'static) {
        *self.ivars().handler.borrow_mut() = Some(Box::new(f));
    }

    fn tell(&self, e: Event) {
        if let Some(f) = &*self.ivars().handler.borrow() {
            f(e);
        }
    }

    /// Paints once, however often this is called in between. AppKit does not
    /// ask layers of this kind to paint themselves.
    pub fn redraw(&self) {
        if !self.ivars().waiting.replace(true) {
            let this = objc2::rc::Weak::new(self);
            ui::later(move || {
                if let Some(v) = this.load() {
                    v.ivars().waiting.set(false);
                    let (quick, start) = (v.is_quick(), std::time::Instant::now());
                    v.paint(quick);
                    // The design may have become a larger one.
                    if quick && start.elapsed().as_secs_f64() > 0.03 {
                        v.ivars().effort.set(1.0);
                    }
                    v.settle();
                }
            });
        }
    }

    /// Whether there is time for smooth edges in every picture.
    fn is_quick(&self) -> bool {
        self.ivars().effort.get() < 0.01
    }

    /// Otherwise they come as soon as nothing moves any more.
    fn settle(&self) {
        if let Some(t) = self.ivars().settling.take() {
            t.invalidate();
        }
        if self.is_quick() {
            return;
        }
        let this = objc2::rc::Weak::new(self);
        let timer = ui::timer(0.12, false, move || {
            if let Some(v) = this.load() {
                let start = std::time::Instant::now();
                v.paint(true);
                v.ivars().effort.set(start.elapsed().as_secs_f64());
            }
        });
        *self.ivars().settling.borrow_mut() = Some(timer);
    }

    /// Pixels for each point.
    fn ratio(&self) -> f64 {
        self.window().map_or(2.0, |w| w.backingScaleFactor())
    }

    /// Belongs behind everything in the window.
    pub fn back(&self) -> &NSView {
        &self.ivars().back
    }

    pub fn set_shaped(&self, on: bool) {
        self.ivars().shaped.set(on);
        self.frame_shape();
    }

    fn frame_shape(&self) {
        if let Some(l) = self.layer() {
            l.setBorderColor(Some(&NSColor::grayColor().CGColor()));
            l.setBorderWidth(if self.ivars().shaped.get() { 1.0 } else { 0.0 });
        }
    }

    /// How much more the picture has than this view, in pixels: on the left, at the top, on the
    /// right and at the bottom.
    fn around(&self) -> [u32; 4] {
        let (back, ratio) = (&self.ivars().back, self.ratio());
        if self.window().is_none() || back.window().is_none() {
            return [0; 4];
        }
        let (all, me) = (back.bounds().size, back.convertRect_fromView(self.bounds(), Some(self)));
        let left = me.origin.x;
        let bottom = me.origin.y;
        let sides = [left, all.height - bottom - me.size.height, all.width - left - me.size.width, bottom];
        sides.map(|x| (x * ratio).round().clamp(0.0, 16384.0) as u32)
    }

    pub fn fit(&self) {
        let (size, ratio) = (self.bounds().size, self.ratio());
        self.ivars().layer.setContentsScale(ratio);
        let mut c = self.ivars().camera.borrow_mut();
        c.width = (size.width * ratio).round().max(1.0) as u32;
        c.height = (size.height * ratio).round().max(1.0) as u32;
        drop(c);
        self.redraw();
    }

    fn paint(&self, fine: bool) {
        let s = self.ivars();
        let (size, around) = (self.bounds().size, self.around());
        if size.width < 1.0 || size.height < 1.0 {
            return;
        }
        let result = match &mut *s.renderer.borrow_mut() {
            Some(r) => r.show(
                &s.scene.borrow(),
                &s.camera.borrow(),
                &s.scheme.borrow(),
                Extras { cut: s.cut.get(), pale: s.pale.get(), around, ..self.extras() },
                &s.marks.borrow(),
                self.ratio(),
                fine,
            ),
            None => Ok(()),
        };
        if let Err(e) = result {
            // Once is enough.
            *s.renderer.borrow_mut() = None;
            self.tell(Event::Trouble(e));
        }
    }

    fn extras(&self) -> Extras {
        let s = self.ivars();
        let extras = s.extras.get();
        Extras { stage: extras.stage.map(|_| s.stage.get()), ..extras }
    }

    pub fn gpu_name(&self) -> String {
        self.ivars().renderer.borrow().as_ref().map_or("none".into(), |r| r.name())
    }

    pub fn camera(&self) -> Camera {
        self.ivars().camera.borrow().clone()
    }

    /// Everything but the size is taken over.
    pub fn set_camera(&self, new: &Camera) {
        self.change(|c| *c = Camera { width: c.width, height: c.height, ..new.clone() });
    }

    /// Moves the camera and tells about it.
    pub fn change(&self, f: impl FnOnce(&mut Camera)) {
        f(&mut self.ivars().camera.borrow_mut());
        self.redraw();
        self.tell(Event::Moved);
    }

    /// Turns the design with the arrow keys, moves it with shift, and zooms with + and −.
    fn steer(&self, code: u16, letter: Option<char>, shift: bool) -> bool {
        let to = match code {
            123 => [-1.0, 0.0],
            124 => [1.0, 0.0],
            125 => [0.0, -1.0],
            126 => [0.0, 1.0],
            _ => {
                let by = match letter {
                    Some('+' | '=') => 1.0 / 1.2,
                    Some('-') => 1.2,
                    _ => return false,
                };
                self.change(|c| c.distance *= by);
                return true;
            }
        };
        self.change(|c| {
            if shift {
                let step = c.distance * 0.05;
                navigate::pan(c, [to[0] * step, 0.0, to[1] * step]);
            } else {
                let mut r = c.rotation();
                r[0] = (r[0] - to[1] * 10.0).rem_euclid(360.0);
                r[2] = (r[2] - to[0] * 10.0).rem_euclid(360.0);
                c.set_rotation(r);
            }
        });
        true
    }

    /// The stage follows the size of the scene, softly if it is `same` design as before.
    pub fn set_scene(&self, scene: Rc<Scene>, same: bool) {
        self.set_stage(Stage::under(cygnus_render::seen(&scene)), same);
        *self.ivars().scene.borrow_mut() = scene;
        self.redraw();
    }

    fn set_stage(&self, to: Stage, softly: bool) {
        const SECONDS: f64 = 0.18;
        let s = self.ivars();
        if let Some(t) = s.growing.take() {
            t.invalidate();
        }
        let from = s.stage.get();
        let still = NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion();
        if from == to || !softly || still || s.extras.get().stage.is_none() {
            return s.stage.set(to);
        }
        let (this, start) = (objc2::rc::Weak::new(self), std::time::Instant::now());
        *s.growing.borrow_mut() = Some(ui::timer(1.0 / 60.0, true, move || {
            let Some(v) = this.load() else { return };
            let t = (start.elapsed().as_secs_f64() / SECONDS).min(1.0);
            v.ivars().stage.set(if t < 1.0 { from.toward(&to, 1.0 - (1.0 - t).powi(3)) } else { to });
            v.redraw();
            if t >= 1.0 {
                if let Some(t) = v.ivars().growing.take() {
                    t.invalidate();
                }
            }
        }));
    }

    pub fn view_all(&self) {
        let (scene, cut) = (self.ivars().scene.borrow().clone(), self.ivars().cut.get());
        // Some room around it is for what floats over the view.
        self.change(|c| cygnus_render::fit(c, &scene, cut, 0.8));
    }

    pub fn set_scheme(&self, scheme: Scheme) {
        *self.ivars().scheme.borrow_mut() = scheme;
        self.redraw();
    }

    pub fn set_extras(&self, extras: Extras) {
        self.ivars().extras.set(extras);
        self.redraw();
    }

    /// The corners of what is shown.
    pub fn corners(&self) -> Option<[[f64; 3]; 2]> {
        self.ivars().scene.borrow().corners()
    }

    /// Takes a part away, to look inside.
    pub fn set_cut(&self, cut: Option<Cut>) {
        if self.ivars().cut.replace(cut) != cut {
            self.redraw();
        }
    }

    /// Shows that this is not what the design is now.
    pub fn set_pale(&self, on: bool) {
        if self.ivars().pale.replace(on) != on {
            self.redraw();
        }
    }

    pub fn is_pale(&self) -> bool {
        self.ivars().pale.get()
    }

    pub fn set_marks(&self, marks: Vec<Mark>) {
        if *self.ivars().marks.borrow() != marks {
            *self.ivars().marks.borrow_mut() = marks;
            self.redraw();
        }
    }

    pub fn set_orthogonal(&self, on: bool) {
        self.ivars().camera.borrow_mut().projection =
            if on { Projection::Orthogonal } else { Projection::Perspective };
        self.redraw();
    }

    /// The place of the design at a pixel, and the number of what it belongs to.
    pub fn object_at(&self, pixel: [u32; 2]) -> Option<usize> {
        self.ivars().scene.borrow().owner_at(self.point_at(pixel)?)
    }

    fn point_at(&self, pixel: [u32; 2]) -> Option<[f64; 3]> {
        let s = self.ivars();
        // Without a design there is nothing to find either.
        s.renderer.borrow().as_ref()?.point_at(&s.camera.borrow(), self.around(), pixel).ok().flatten()
    }

    /// Two points on the line of sight through a pixel.
    pub fn sight(&self, pixel: [u32; 2]) -> Option<[[f64; 3]; 2]> {
        let c = self.ivars().camera.borrow();
        let p = pixel.map(f64::from);
        Some([point_behind(&c, p, 0.0)?, point_behind(&c, p, 1.0)?])
    }

    /// What is shown, or the same in another size.
    pub fn image(&self, size: Option<[u32; 2]>) -> Result<Image, String> {
        let s = self.ivars();
        let mut camera = self.camera();
        if let Some([w, h]) = size {
            (camera.width, camera.height) = (w, h);
        }
        let mut renderer = s.renderer.borrow_mut();
        let renderer = renderer.as_mut().ok_or("there is no graphics processor")?;
        renderer.picture(&s.scene.borrow(), &camera, &s.scheme.borrow(), Extras { cube: false, cut: s.cut.get(), ..self.extras() }, &[], true)
    }

    /// All of the design from another side, or from where the user looks. What the user sees stays
    /// as it is.
    pub fn picture_from(&self, side: Option<[f64; 3]>, cut: Option<Cut>, [width, height]: [u32; 2]) -> Result<Image, String> {
        let s = self.ivars();
        let scene = s.scene.borrow();
        let mut camera = Camera { width, height, ..self.camera() };
        if let Some(rotation) = side {
            camera.object_rot = rotation;
            cygnus_render::fit(&mut camera, &scene, cut, 0.85);
        }
        let mut renderer = s.renderer.borrow_mut();
        let renderer = renderer.as_mut().ok_or("there is no graphics processor")?;
        let extras = Extras { cube: false, cut, pale: false, ..self.extras() };
        renderer.picture(&scene, &camera, &s.scheme.borrow(), extras, &[], true)
    }

    /// A small picture of the design, without anything around it.
    pub fn portrait(&self) -> Option<Image> {
        let scheme = self.ivars().scheme.borrow().clone();
        self.portrait_in(&scheme)
    }

    pub fn portrait_in(&self, scheme: &Scheme) -> Option<Image> {
        let s = self.ivars();
        crate::pictures::draw(s.renderer.borrow_mut().as_mut()?, &s.scene.borrow(), &self.camera(), scheme)
    }

    fn center_on(&self, pixel: [u32; 2]) {
        if let Some(p) = self.point_at(pixel) {
            self.change(|c| (0..3).for_each(|i| c.object_trans[i] = -p[i]));
        }
    }

    fn place(&self, e: &NSEvent) -> NSPoint {
        self.convertPoint_fromView(e.locationInWindow(), None)
    }

    /// Counted from the top left.
    fn pixel(&self, e: &NSEvent) -> [u32; 2] {
        let (p, r) = (self.place(e), self.ratio());
        let c = self.ivars().camera.borrow();
        let x = (p.x * r).clamp(0.0, c.width as f64 - 1.0);
        let y = ((self.bounds().size.height - p.y) * r).clamp(0.0, c.height as f64 - 1.0);
        [x as u32, y as u32]
    }

    fn press(&self, e: &NSEvent) {
        self.ivars().moved.set(false);
        self.ivars().last.set(e.locationInWindow());
    }

    fn drag(&self, e: &NSEvent, button: usize) {
        let s = self.ivars();
        let (last, now) = (s.last.replace(e.locationInWindow()), e.locationInWindow());
        let by = [now.x - last.x, last.y - now.y];
        if by == [0.0; 2] {
            return;
        }
        s.moved.set(true);
        // Two buttons at the same time do nothing.
        if NSEvent::pressedMouseButtons().count_ones() > 1 {
            return;
        }
        // The command key is what other systems call control.
        let keys = e.modifierFlags();
        let shift = keys.contains(NSEventModifierFlags::Shift) as usize;
        let ctrl = keys.intersects(NSEventModifierFlags::Command | NSEventModifierFlags::Control) as usize;
        let index = button + 3 * shift + 6 * ctrl;
        let custom = || {
            let stored = settings::text(&format!("inputMouse/{}", BUTTONS[index]));
            stored.parse::<usize>().ok().or(navigate::preset(1).map(|p| p[index]))
        };
        let preset = navigate::preset(settings::number("inputMouse/preset") as usize);
        let action = preset.map(|p| p[index]).or_else(custom).unwrap_or(0);
        let kind = DRAGS.get(action).map_or(Drag::None, |d| d.0);
        let size = self.bounds().size;
        self.change(|c| navigate::drag(c, kind, by, [size.width.max(1.0), size.height.max(1.0)]));
    }

    fn wheel(&self, e: &NSEvent, steps: f64, field: bool) {
        let (p, size) = (self.place(e), self.bounds().size);
        let at = [2.0 * p.x / size.width.max(1.0) - 1.0, 2.0 * p.y / size.height.max(1.0) - 1.0];
        self.change(|c| {
            if field {
                c.fov = (c.fov * 0.9f64.powf(steps / 120.0)).clamp(0.01, 175.0);
            } else if settings::flag("3dview/mouseCentricZoom") {
                navigate::zoom_at(c, steps, at);
            } else {
                navigate::zoom(c, steps);
            }
        });
    }
}
