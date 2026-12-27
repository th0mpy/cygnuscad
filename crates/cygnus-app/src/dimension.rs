//! The size of a design as thin lines along it, for as long as it matters.

use crate::{look, ui};
use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly};
use objc2_app_kit::*;
use objc2_foundation::*;
use cygnus_core::camera::Camera;
use cygnus_render::{place_of, viewer};
use std::cell::{Cell, RefCell};

type V3 = [f64; 3];

/// How far the lines are from the design, in points.
const AWAY: f64 = 26.0;

/// A line beside the design, and the two that lead to it, in points from the lower left.
#[derive(Clone, Debug, PartialEq)]
struct Line {
    ends: [[f64; 2]; 2],
    corners: [[f64; 2]; 2],
    length: f64,
}

/// One line for each direction in which the design is long enough to be seen.
/// They are on the sides towards the viewer, so that nothing is in front of them.
fn lines([min, max]: [V3; 2], camera: &Camera, ratio: f64) -> Vec<Line> {
    let from = viewer(camera);
    let near = |i: usize| if from[i] > (min[i] + max[i]) / 2.0 { max[i] } else { min[i] };
    let far = |i: usize| min[i] + max[i] - near(i);
    // The lower edges, unless it is seen from below.
    let z = far(2);
    let edges = [
        ([min[0], near(1), z], [max[0], near(1), z], 1, near(1)),
        ([near(0), min[1], z], [near(0), max[1], z], 0, near(0)),
        ([far(0), near(1), min[2]], [far(0), near(1), max[2]], 0, far(0)),
    ];
    let point = |p: V3| place_of(camera, p).map(|[x, y]| [x / ratio, (camera.height as f64 - y) / ratio]);
    let middle = [0, 1, 2].map(|i| (min[i] + max[i]) / 2.0);
    let mut out = Vec::new();
    for (axis, (a, b, side, at)) in edges.into_iter().enumerate() {
        let length = max[axis] - min[axis];
        if !(length > 0.0) {
            continue;
        }
        let mut step = [0.0; 3];
        step[side] = if at > middle[side] { 1.0 } else { -1.0 };
        let (Some(p), Some(q)) = (point(a), point(b)) else { continue };
        let long = (q[0] - p[0]).hypot(q[1] - p[1]);
        if long < 30.0 {
            continue;
        }
        // As far away on the screen for every size, but along the design.
        let unit = camera.distance / 100.0;
        let Some(moved) = point([0, 1, 2].map(|i| (a[i] + b[i]) / 2.0 + step[i] * unit)) else { continue };
        let Some(start) = point([0, 1, 2].map(|i| (a[i] + b[i]) / 2.0)) else { continue };
        let by = [moved[0] - start[0], moved[1] - start[1]];
        let across = (by[0] * (q[1] - p[1]) - by[1] * (q[0] - p[0])).abs() / long;
        // Seen along the way out there would be no room for it.
        if across < 0.05 {
            continue;
        }
        let scale = (AWAY / across).min(4.0 * AWAY / by[0].hypot(by[1]).max(1e-9));
        let shift = |p: [f64; 2]| [p[0] + by[0] * scale, p[1] + by[1] * scale];
        out.push(Line { ends: [shift(p), shift(q)], corners: [p, q], length });
    }
    out
}

pub struct State {
    lines: RefCell<Vec<Line>>,
    /// The size may be smaller.
    rough: Cell<bool>,
    fading: RefCell<Option<Retained<NSTimer>>>,
}

define_class!(
    /// Lies over the view and takes no part in anything.
    #[unsafe(super(NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADDimensions"]
    #[ivars = State]
    pub struct Dimensions;

    unsafe impl NSObjectProtocol for Dimensions {}

    impl Dimensions {
        #[unsafe(method(drawRect:))]
        fn draw_rect(&self, _: NSRect) {
            self.draw();
        }

        #[unsafe(method_id(hitTest:))]
        fn hit_test(&self, _: NSPoint) -> Option<Retained<NSView>> {
            None
        }

        /// The size is in the state label as well.
        #[unsafe(method(isAccessibilityElement))]
        fn is_accessible(&self) -> bool {
            false
        }
    }
);

impl Dimensions {
    pub fn new() -> Retained<Dimensions> {
        let state = State { lines: RefCell::default(), rough: Cell::new(false), fading: RefCell::default() };
        let this = Dimensions::alloc(ui::mtm()).set_ivars(state);
        // SAFETY: this is how a view is initialised.
        let this: Retained<Dimensions> = unsafe { msg_send![super(this), initWithFrame: NSRect::ZERO] };
        this.setHidden(true);
        this
    }

    pub fn is_shown(&self) -> bool {
        !self.isHidden()
    }

    /// Shows the size as the camera sees it, or nothing without a design.
    pub fn show(&self, corners: Option<[V3; 2]>, rough: bool, camera: &Camera, ratio: f64) {
        self.stop_fading();
        self.setAlphaValue(1.0);
        self.setHidden(corners.is_none());
        self.place(corners, rough, camera, ratio);
    }

    /// The camera moved.
    pub fn place(&self, corners: Option<[V3; 2]>, rough: bool, camera: &Camera, ratio: f64) {
        self.ivars().rough.set(rough);
        *self.ivars().lines.borrow_mut() = corners.map_or(Vec::new(), |c| lines(c, camera, ratio));
        self.setNeedsDisplay(true);
    }

    fn stop_fading(&self) {
        if let Some(t) = self.ivars().fading.take() {
            t.invalidate();
        }
    }

    /// Goes away after some seconds, slowly.
    pub fn fade(&self, seconds: f64) {
        self.stop_fading();
        if self.isHidden() {
            return;
        }
        let weak = objc2::rc::Weak::new(self);
        let start = std::time::Instant::now();
        let slow = if NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion() { 0.01 } else { 0.4 };
        let timer = ui::timer(1.0 / 30.0, true, move || {
            let Some(v) = weak.load() else { return };
            let left = 1.0 - (start.elapsed().as_secs_f64() - seconds) / slow;
            v.setAlphaValue(left.clamp(0.0, 1.0));
            if left <= 0.0 {
                v.stop_fading();
                v.setHidden(true);
            }
        });
        *self.ivars().fading.borrow_mut() = Some(timer);
    }

    fn draw(&self) {
        let ink = look::ink();
        let font = ui::interface_font(0.0, true);
        for l in self.ivars().lines.borrow().iter() {
            let at = |p: [f64; 2]| NSPoint::new(p[0], p[1]);
            let path = NSBezierPath::bezierPath();
            path.setLineWidth(1.0);
            for i in 0..2 {
                path.moveToPoint(at(l.corners[i]));
                // A little beyond the line, as in drawings.
                let [c, e] = [l.corners[i], l.ends[i]];
                path.lineToPoint(at([c[0] + (e[0] - c[0]) * 1.2, c[1] + (e[1] - c[1]) * 1.2]));
            }
            ink.colorWithAlphaComponent(0.35).set();
            path.stroke();
            let path = NSBezierPath::bezierPath();
            path.setLineWidth(1.0);
            path.moveToPoint(at(l.ends[0]));
            path.lineToPoint(at(l.ends[1]));
            let d = [l.ends[1][0] - l.ends[0][0], l.ends[1][1] - l.ends[0][1]];
            let n = d[0].hypot(d[1]).max(1e-9);
            // Slanted strokes where it ends.
            let slant = [(d[0] - d[1]) / n * 4.0, (d[1] + d[0]) / n * 4.0];
            for e in l.ends {
                path.moveToPoint(at([e[0] - slant[0], e[1] - slant[1]]));
                path.lineToPoint(at([e[0] + slant[0], e[1] + slant[1]]));
            }
            ink.set();
            path.stroke();
            let value = ui::shown((l.length * 100.0).round() / 100.0);
            let text = ui::styled(&if self.ivars().rough.get() { format!("≤ {value}") } else { value }, &font, Some(&ink), None);
            let size = text.size();
            let middle = [(l.ends[0][0] + l.ends[1][0]) / 2.0, (l.ends[0][1] + l.ends[1][1]) / 2.0];
            // The number stays in the view, even if its line does not.
            let room = self.bounds().size;
            let within = |at: f64, half: f64, room: f64| at.clamp(half + 8.0, (room - half - 8.0).max(half + 8.0)) - half;
            let corner = NSPoint::new(
                within(middle[0], size.width / 2.0, room.width),
                within(middle[1], size.height / 2.0, room.height),
            );
            let around = NSRect::new(NSPoint::new(corner.x - 5.0, corner.y - 1.0), NSSize::new(size.width + 10.0, size.height + 2.0));
            look::panel().set();
            NSBezierPath::bezierPathWithRoundedRect_xRadius_yRadius(around, 5.0, 5.0).fill();
            text.drawAtPoint(corner);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_for_each_direction() {
        let camera = Camera { width: 800, height: 600, ..Camera::default() };
        let corners = [[-10.0; 3], [10.0, 10.0, 5.0]];
        let l = lines(corners, &camera, 2.0);
        assert_eq!(l.iter().map(|l| l.length).collect::<Vec<_>>(), [20.0, 20.0, 15.0]);
        // Below the design, on the side of the viewer.
        assert!(l[0].ends[0][1] < l[0].corners[0][1] && l[0].ends[1][1] < l[0].corners[1][1]);
        assert!(l.iter().flat_map(|l| l.ends).all(|[x, y]| (0.0..400.0).contains(&x) && (0.0..300.0).contains(&y)));
        // Seen from above there is no height.
        let mut top = camera.clone();
        top.set_rotation([0.0; 3]);
        assert_eq!(lines(corners, &top, 2.0).len(), 2);
        assert!(lines([[1.0; 3]; 2], &camera, 2.0).is_empty());
    }
}
