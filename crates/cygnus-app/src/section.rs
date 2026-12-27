//! Controls to look inside a design: which way it is cut, and where.

use crate::i18n::tr;
use crate::{float, look, menus, ui};
use objc2::rc::Retained;
use objc2_app_kit::*;
use cygnus_render::Cut;
use std::cell::Cell;
use std::rc::Rc;

/// Which part stays, so that the usual view looks at the cut.
pub const UPPER: [bool; 3] = [false, true, false];

pub struct Section {
    /// Floats above the tools.
    pub view: Retained<NSVisualEffectView>,
    axes: Retained<NSSegmentedControl>,
    slider: Retained<NSSlider>,
    place: Retained<NSTextField>,
    cut: Rc<Cell<Cut>>,
    /// The corners of the design.
    corners: Cell<Option<[[f64; 3]; 2]>>,
}

/// The middle of the design along an axis.
pub fn middle([min, max]: [[f64; 3]; 2], axis: usize) -> f64 {
    (min[axis] + max[axis]) / 2.0
}

impl Section {
    /// `change` runs whenever the cut moves, `close` when it is not wanted any more.
    pub fn new(change: impl Fn() + Clone + 'static, close: impl Fn() + 'static) -> Rc<Section> {
        Rc::new_cyclic(|me: &std::rc::Weak<Section>| {
            let call = |f: fn(&Section)| {
                let (me, change) = (me.clone(), change.clone());
                move || {
                    if let Some(s) = me.upgrade() {
                        f(&s);
                        change();
                    }
                }
            };
            let axes = NSSegmentedControl::new(ui::mtm());
            axes.setSegmentCount(3);
            for (i, name) in ["X", "Y", "Z"].iter().enumerate() {
                axes.setLabel_forSegment(&ui::ns(name), i as isize);
                axes.setToolTip_forSegment(Some(&ui::ns(&tr("Cut across %1").replace("%1", name))), i as isize);
            }
            axes.setAccessibilityLabel(Some(&ui::ns(&tr("Direction of the cut"))));
            ui::on(&axes, call(|s| {
                let axis = s.axes.selectedSegment().clamp(0, 2) as usize;
                let at = s.corners.get().map_or(0.0, |c| middle(c, axis));
                s.cut.set(Cut { axis, at, upper: UPPER[axis] });
                s.show();
            }));
            let slider = NSSlider::new(ui::mtm());
            slider.setContinuous(true);
            slider.setAccessibilityLabel(Some(&ui::ns(&tr("Position of the cut"))));
            // It gives way first when the view is narrow.
            let wide = slider.widthAnchor().constraintEqualToConstant(170.0);
            wide.setPriority(200.0);
            wide.setActive(true);
            slider.widthAnchor().constraintGreaterThanOrEqualToConstant(30.0).setActive(true);
            ui::on(&slider, call(|s| {
                s.cut.set(Cut { at: s.slider.doubleValue(), ..s.cut.get() });
                s.show();
            }));
            let place = ui::label("");
            place.setFont(Some(&ui::interface_font(0.0, false)));
            place.setAlignment(NSTextAlignment::Right);
            ui::width(&place, 68.0);
            let flip = menus::icon_button("flip", "Show the other half", call(|s| {
                let c = s.cut.get();
                s.cut.set(Cut { upper: !c.upper, ..c });
            }));
            let close = menus::icon_button("close", "Close", close);
            for b in [&flip, &close] {
                look::mark(b, false);
                b.setContentTintColor(Some(&look::ink()));
            }
            let row = ui::row(&[&axes, &slider, &place, &flip, &close]);
            row.setSpacing(8.0);
            ui::inset(&row, 6.0);
            let view = float::surface();
            ui::fill(&view, &row);
            view.setHidden(true);
            let cut = Rc::new(Cell::new(Cut { axis: 1, at: 0.0, upper: true }));
            Section { view, axes, slider, place, cut, corners: Cell::new(None) }
        })
    }

    pub fn is_open(&self) -> bool {
        !self.view.isHidden()
    }

    pub fn open(&self, open: bool) {
        self.view.setHidden(!open);
        // The next one begins in the middle again.
        if let Some(c) = self.corners.get().filter(|_| open) {
            let axis = self.cut.get().axis;
            self.cut.set(Cut { axis, at: middle(c, axis), upper: UPPER[axis] });
            self.show();
        }
    }

    /// Goes on with the cut of another design, or without one.
    pub fn resume(&self, cut: Option<Cut>) {
        self.view.setHidden(cut.is_none());
        if let Some(c) = cut {
            self.cut.set(c);
            self.show();
        }
    }

    /// The design may have another size now. The cut stays where it is if it can.
    pub fn set_corners(&self, corners: Option<[[f64; 3]; 2]>) {
        self.corners.set(corners);
        if let Some([min, max]) = corners {
            let c = self.cut.get();
            self.cut.set(Cut { at: c.at.clamp(min[c.axis], max[c.axis]), ..c });
        }
        self.show();
    }

    /// What to take away, if anything.
    pub fn cut(&self) -> Option<Cut> {
        (self.is_open() && self.corners.get().is_some()).then(|| self.cut.get())
    }

    fn show(&self) {
        let c = self.cut.get();
        self.axes.setSelectedSegment(c.axis as isize);
        if let Some([min, max]) = self.corners.get() {
            self.slider.setMinValue(min[c.axis]);
            self.slider.setMaxValue(max[c.axis]);
        }
        self.slider.setDoubleValue(c.at);
        self.place.setStringValue(&ui::ns(&format!("{} mm", ui::shown((c.at * 10.0).round() / 10.0))));
    }
}

/// Whether a point is still there. What lies in the cut itself is.
pub fn is_kept(cut: Option<Cut>, p: [f64; 3]) -> bool {
    cut.is_none_or(|c| if c.upper { p[c.axis] >= c.at - 1e-9 } else { p[c.axis] <= c.at + 1e-9 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_half_is_kept() {
        let cut = Some(Cut { axis: 1, at: 2.0, upper: true });
        assert!(is_kept(cut, [0.0, 2.0, 0.0]) && is_kept(cut, [0.0, 3.0, 0.0]) && !is_kept(cut, [0.0, 1.0, 9.0]));
        assert!(is_kept(None, [0.0; 3]));
        assert_eq!(middle([[0.0, -2.0, 1.0], [4.0, 6.0, 2.0]], 1), 2.0);
    }
}
