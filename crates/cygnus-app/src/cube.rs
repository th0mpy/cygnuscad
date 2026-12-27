//! A small cube that turns with the design. A click on a side looks from there.

use crate::i18n::tr;
use crate::menus::Command;
use crate::{look, ui};
use objc2::rc::Retained;
use objc2::runtime::{NSObject, NSObjectProtocol};
use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_foundation::*;
use cygnus_core::camera::Camera;
use cygnus_core::math::Matrix4;
use cygnus_render::turning;
use std::cell::{Cell, RefCell};

/// The width of the view, and half the width of the cube.
const SIZE: f64 = 116.0;
const HALF: f64 = 25.0;

type Vector = [f64; 3];

/// Its name, the direction it faces, and right and up on it.
struct Side(&'static str, Command, Vector, Vector, Vector);

const X: Vector = [1.0, 0.0, 0.0];
const Y: Vector = [0.0, 1.0, 0.0];
const Z: Vector = [0.0, 0.0, 1.0];

const fn minus([x, y, z]: Vector) -> Vector {
    [-x, -y, -z]
}

const SIDES: [Side; 6] = [
    Side("Front", Command::Front, minus(Y), X, Z),
    Side("Back", Command::Back, Y, minus(X), Z),
    Side("Right", Command::Right, X, Y, Z),
    Side("Left", Command::Left, minus(X), minus(Y), Z),
    Side("Top", Command::Top, Z, X, Y),
    Side("Bottom", Command::Bottom, minus(Z), X, minus(Y)),
];

/// The axes with the two sides that meet at each.
const AXES: [(&str, Vector, [usize; 2]); 3] = [("X", X, [0, 5]), ("Y", Y, [3, 5]), ("Z", Z, [0, 3])];

/// Right, away and up as the viewer sees it.
fn seen(m: &Matrix4, p: Vector) -> Vector {
    [0, 1, 2].map(|i| (0..3).map(|j| m[i][j] * p[j]).sum())
}

fn faces_viewer(m: &Matrix4, side: usize) -> bool {
    seen(m, SIDES[side].2)[1] < -0.02
}

/// The side at a point, counted from the middle with up being positive.
fn side_at(m: &Matrix4, at: [f64; 2]) -> Option<usize> {
    (0..6).filter(|i| faces_viewer(m, *i)).find(|i| {
        let Side(_, _, n, u, v) = SIDES[*i];
        let [n, u, v] = [n, u, v].map(|a| seen(m, a));
        let (x, y) = (at[0] / HALF - n[0], at[1] / HALF - n[2]);
        let d = u[0] * v[2] - v[0] * u[2];
        let (a, b) = ((x * v[2] - v[0] * y) / d, (u[0] * y - x * u[2]) / d);
        a.abs() <= 1.0 && b.abs() <= 1.0
    })
}

pub enum Event {
    Side(Command),
    /// Dragged to the right and down.
    Turn([f64; 2]),
}

pub struct State {
    turned: Cell<Matrix4>,
    under_mouse: Cell<Option<usize>>,
    moved: Cell<bool>,
    last: Cell<NSPoint>,
    handler: RefCell<Option<Box<dyn Fn(Event)>>>,
}

define_class!(
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADViewCube"]
    #[ivars = State]
    pub struct Cube;

    unsafe impl NSObjectProtocol for Cube {}

    impl Cube {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            self.draw();
        }

        #[unsafe(method(acceptsFirstMouse:))]
        fn accepts_first_mouse(&self, _: Option<&NSEvent>) -> bool {
            true
        }

        #[unsafe(method(mouseDownCanMoveWindow))]
        fn moves_window(&self) -> bool {
            false
        }

        /// What is beside the cube belongs to the view behind it.
        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, at: NSPoint) -> Option<Retained<NSView>> {
            // SAFETY: only used here.
            let outer = unsafe { self.superview() };
            let [x, y] = self.from_middle(self.convertPoint_fromView(at, outer.as_deref()));
            let near = !self.isHidden() && x.hypot(y) < HALF * 1.75;
            near.then(|| self.retain().into_super())
        }

        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            self.ivars().moved.set(false);
            self.ivars().last.set(e.locationInWindow());
        }

        #[unsafe(method(mouseDragged:))]
        fn mouse_dragged(&self, e: &NSEvent) {
            let now = e.locationInWindow();
            let last = self.ivars().last.get();
            let by = [now.x - last.x, last.y - now.y];
            // A hand is never quite still.
            if self.ivars().moved.get() || by[0].hypot(by[1]) > 2.0 {
                self.ivars().moved.set(true);
                self.ivars().last.set(now);
                self.tell(Event::Turn(by));
            }
        }

        #[unsafe(method(mouseUp:))]
        fn mouse_up(&self, e: &NSEvent) {
            if !self.ivars().moved.get() {
                if let Some(i) = self.side(e) {
                    self.tell(Event::Side(SIDES[i].1));
                }
            }
        }

        #[unsafe(method(mouseMoved:))]
        fn mouse_moved(&self, e: &NSEvent) {
            self.mark(self.side(e));
        }

        #[unsafe(method(mouseExited:))]
        fn mouse_exited(&self, _: &NSEvent) {
            self.mark(None);
        }

        #[unsafe(method(updateTrackingAreas))]
        fn update_tracking(&self) {
            let _: () = unsafe { msg_send![super(self), updateTrackingAreas] };
            for a in self.trackingAreas().iter() {
                self.removeTrackingArea(&a);
            }
            let options = NSTrackingAreaOptions::MouseMoved
                | NSTrackingAreaOptions::MouseEnteredAndExited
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
);

impl Cube {
    pub fn new() -> Retained<Cube> {
        let state = State {
            turned: Cell::new(turning(&Camera::default())),
            under_mouse: Cell::new(None),
            moved: Cell::new(false),
            last: Cell::new(NSPoint::ZERO),
            handler: RefCell::default(),
        };
        let this = Cube::alloc(ui::mtm()).set_ivars(state);
        // SAFETY: this is how a view is initialised.
        let this: Retained<Cube> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.setTranslatesAutoresizingMaskIntoConstraints(false);
        ui::width(&this, SIZE);
        ui::height(&this, SIZE);
        this.setToolTip(Some(&ui::ns(&tr("Click a side to look from there, drag to turn"))));
        this.setAccessibilityLabel(Some(&ui::ns(&tr("View cube"))));
        this.setAccessibilityElement(true);
        // SAFETY: the name is a constant.
        this.setAccessibilityRole(Some(unsafe { NSAccessibilityImageRole }));
        this.setAccessibilityHelp(Some(&ui::ns(&tr("The View menu has all sides, too"))));
        this
    }

    pub fn on_event(&self, f: impl Fn(Event) + 'static) {
        *self.ivars().handler.borrow_mut() = Some(Box::new(f));
    }

    pub fn show(&self, c: &Camera) {
        let m = turning(c);
        if self.ivars().turned.replace(m) != m {
            self.setNeedsDisplay(true);
        }
    }

    fn tell(&self, e: Event) {
        if let Some(f) = &*self.ivars().handler.borrow() {
            f(e);
        }
    }

    fn mark(&self, side: Option<usize>) {
        if self.ivars().under_mouse.replace(side) != side {
            self.setNeedsDisplay(true);
        }
    }

    fn from_middle(&self, p: NSPoint) -> [f64; 2] {
        let s = self.bounds().size;
        [p.x - s.width / 2.0, p.y - s.height / 2.0]
    }

    fn side(&self, e: &NSEvent) -> Option<usize> {
        let at = self.from_middle(self.convertPoint_fromView(e.locationInWindow(), None));
        side_at(&self.ivars().turned.get(), at)
    }

    fn draw(&self) {
        let m = self.ivars().turned.get();
        let visible: [bool; 6] = std::array::from_fn(|i| faces_viewer(&m, i));
        let axes = |front: bool| {
            for (i, axis) in AXES.iter().enumerate().filter(|a| a.1 .2.iter().any(|s| visible[*s]) == front) {
                self.draw_axis(&m, axis, [NSColor::systemRedColor, NSColor::systemGreenColor, NSColor::systemBlueColor][i]());
            }
        };
        axes(false);
        for i in (0..6).filter(|i| visible[*i]) {
            self.draw_side(&m, i);
        }
        axes(true);
    }

    fn draw_axis(&self, m: &Matrix4, (name, along, _): &(&str, Vector, [usize; 2]), color: Retained<NSColor>) {
        let point = |t: f64| {
            let p = seen(m, [0, 1, 2].map(|i| if along[i] > 0.0 { t } else { -1.0 }));
            NSPoint::new(SIZE / 2.0 + p[0] * HALF, SIZE / 2.0 + p[2] * HALF)
        };
        color.set();
        let line = NSBezierPath::bezierPath();
        line.setLineWidth(1.5);
        line.moveToPoint(point(-1.0));
        line.lineToPoint(point(1.3));
        line.stroke();
        let text = ui::styled(name, &ui::bolder(&NSFont::systemFontOfSize(10.0)), Some(&color), None);
        let (at, size) = (point(1.6), text.size());
        text.drawAtPoint(NSPoint::new(at.x - size.width / 2.0, at.y - size.height / 2.0));
    }

    fn draw_side(&self, m: &Matrix4, side: usize) {
        let Side(name, _, n, u, v) = SIDES[side];
        let [n, u, v] = [n, u, v].map(|a| seen(m, a));
        let t = NSAffineTransform::transform();
        t.setTransformStruct(NSAffineTransformStruct {
            m11: u[0],
            m12: u[2],
            m21: v[0],
            m22: v[2],
            tX: SIZE / 2.0 + n[0] * HALF,
            tY: SIZE / 2.0 + n[2] * HALF,
        });
        NSGraphicsContext::saveGraphicsState_class();
        // SAFETY: AppKit adds this method, which takes nothing.
        let _: () = unsafe { msg_send![&*t, concat] };
        let square = NSBezierPath::bezierPathWithRect(NSRect::new(
            NSPoint::new(-HALF, -HALF),
            NSSize::new(2.0 * HALF, 2.0 * HALF),
        ));
        // Light comes from above and a little from the left, as in the view.
        let light = (0.55 * n[2] - 0.25 * n[0] - 0.6 * n[1]).clamp(0.0, 1.0);
        look::cube(light, self.ivars().under_mouse.get() == Some(side)).setFill();
        square.fill();
        NSColor::grayColor().colorWithAlphaComponent(0.6).setStroke();
        square.setLineWidth(0.75);
        square.stroke();
        let text = ui::styled(&tr(name), &ui::bolder(&NSFont::systemFontOfSize(11.0)), Some(&look::ink()), None);
        let size = text.size();
        // Long names in other languages become smaller.
        let fit = ((2.0 * HALF - 4.0) / size.width).min(1.0);
        let smaller = NSAffineTransform::transform();
        smaller.scaleBy(fit);
        // SAFETY: as above.
        let _: () = unsafe { msg_send![&*smaller, concat] };
        text.drawAtPoint(NSPoint::new(-size.width / 2.0, -size.height / 2.0));
        NSGraphicsContext::restoreGraphicsState_class();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turned(rot: Vector) -> Matrix4 {
        turning(&Camera { object_rot: rot, ..Camera::default() })
    }

    #[test]
    fn finds_the_side_that_is_seen() {
        // The same angles as those of the commands.
        let views = [
            ("Front", [0.0, 0.0, 0.0]), ("Back", [0.0, 0.0, 180.0]), ("Right", [0.0, 0.0, 270.0]),
            ("Left", [0.0, 0.0, 90.0]), ("Top", [90.0, 0.0, 0.0]), ("Bottom", [270.0, 0.0, 0.0]),
        ];
        for (name, rot) in views {
            let m = turned(rot);
            assert_eq!((0..6).filter(|i| faces_viewer(&m, *i)).count(), 1, "{name}");
            assert_eq!(side_at(&m, [3.0, -4.0]).map(|i| SIDES[i].0), Some(name));
            assert_eq!(side_at(&m, [HALF + 1.0, 0.0]), None);
        }
    }

    #[test]
    fn three_sides_from_a_corner() {
        let m = turned([35.0, 0.0, -25.0]);
        let names = |at| side_at(&m, at).map(|i| SIDES[i].0);
        assert_eq!(names([0.0, HALF]), Some("Top"));
        assert_eq!(names([8.0, -10.0]), Some("Front"));
        assert_eq!((0..6).filter(|i| faces_viewer(&m, *i)).count(), 3);
        assert_eq!(names([0.0, 2.5 * HALF]), None);
    }
}
