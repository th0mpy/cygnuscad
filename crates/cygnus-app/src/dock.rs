//! Panels around the 3D view that can be moved, hidden, or put into windows.

use crate::i18n::tr;
use crate::menus::{self, PANELS};
use crate::{look, settings, ui};
use objc2::rc::Retained;
use objc2::{define_class, msg_send, DefinedClass, MainThreadOnly, Message};
use objc2_app_kit::*;
use objc2_foundation::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Left,
    Right,
    Bottom,
    Top,
    Window,
}

const PLACES: [(Place, &str, &str); 5] = [
    (Place::Left, "left", "Left"),
    (Place::Right, "right", "Right"),
    (Place::Bottom, "bottom", "Bottom"),
    (Place::Top, "top", "Top"),
    (Place::Window, "window", "Separate Window"),
];

struct Panel {
    view: Retained<NSView>,
    place: Cell<Place>,
    shown: Cell<bool>,
    window: RefCell<Option<Retained<NSPanel>>>,
}

/// What a panel does in the area it goes to.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot {
    /// Joins the row of names of a group, in front of another panel or at the end.
    /// Without a group it is that of the first panel there.
    Tabs { group: Option<usize>, before: Option<usize> },
    /// Gets a part of the area for itself, before or after a group.
    Beside { group: usize, after: bool },
}

/// Where a panel would go if it were let go now.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drop {
    place: Place,
    spot: Spot,
    /// In the view of the dock, from the lower left.
    frame: [f64; 4],
}

type Rect = [f64; 4];

fn inside(r: Rect, [x, y]: [f64; 2]) -> bool {
    x >= r[0] && x < r[0] + r[2] && y >= r[1] && y < r[1] + r[3]
}

/// The side for a point: that of the area it is over, else that of the nearest edge if it is close.
/// `all` and `middle` are the whole dock and the part between left and right.
fn target(at: [f64; 2], all: Rect, middle: Rect, areas: [Option<Rect>; 4], sizes: [f64; 4]) -> Option<(Place, Rect)> {
    if !inside(all, at) {
        return None;
    }
    let sides = [Place::Left, Place::Right, Place::Bottom, Place::Top];
    if let Some(i) = areas.iter().position(|a| a.is_some_and(|a| inside(a, at))) {
        return Some((sides[i], areas[i]?));
    }
    let [x, y, w, h] = middle;
    let (u, v) = ((at[0] - x) / w, (at[1] - y) / h);
    let near = [u, 1.0 - u, v, 1.0 - v];
    let i = (0..4).filter(|i| areas[*i].is_none()).min_by(|a, b| near[*a].total_cmp(&near[*b]))?;
    if near[i] > 0.25 {
        return None;
    }
    let (across, up) = (sizes[i].min(w / 2.0), sizes[i].min(h / 2.0));
    Some((sides[i], match i {
        0 => [x, y, across, h],
        1 => [x + w - across, y, across, h],
        2 => [x, y, w, up],
        _ => [x, y + h - up, w, up],
    }))
}

/// The half of a group that a panel would take at a point near one of its ends.
/// In a column these are above and below, in a row left and right.
fn half(at: [f64; 2], [x, y, w, h]: Rect, column: bool) -> Option<(bool, Rect)> {
    let along = if column { 1.0 - (at[1] - y) / h } else { (at[0] - x) / w };
    let after = match along {
        a if a < 0.25 => false,
        a if a > 0.75 => true,
        _ => return None,
    };
    Some((after, match (column, after) {
        (true, false) => [x, y + h / 2.0, w, h / 2.0],
        (true, true) => [x, y, w, h / 2.0],
        (false, false) => [x, y, w / 2.0, h],
        (false, true) => [x + w / 2.0, y, w / 2.0, h],
    }))
}

/// Puts a panel into the order of all panels, and tells its group. `homes` are
/// the place and the group of each panel. Panels of one group end up in a row.
fn insert(order: &[usize], homes: &[(Place, usize)], panel: usize, place: Place, spot: Spot) -> (Vec<usize>, usize) {
    let mut new: Vec<usize> = Vec::new();
    for i in order {
        let same = order.iter().filter(|j| homes[**j] == homes[*i] && **j != panel);
        for j in same {
            if !new.contains(j) {
                new.push(*j);
            }
        }
    }
    let used = |g: usize| (0..homes.len()).any(|i| i != panel && homes[i].1 == g);
    let unused = (0..homes.len()).find(|g| !used(*g)).unwrap_or(0);
    let of = |g: usize| move |i: &usize| homes[*i] == (place, g);
    let (at, group) = match spot {
        Spot::Beside { group, after } => {
            let at = if after { new.iter().rposition(of(group)).map(|i| i + 1) } else { new.iter().position(of(group)) };
            (at, unused)
        }
        Spot::Tabs { group, before } => {
            let group = group.or_else(|| new.iter().find(|i| homes[**i].0 == place).map(|i| homes[*i].1)).unwrap_or(unused);
            let before = before.and_then(|b| new.iter().position(|i| *i == b));
            (before.or_else(|| new.iter().rposition(of(group)).map(|i| i + 1)), group)
        }
    };
    new.insert(at.unwrap_or(new.len()), panel);
    (new, group)
}

struct Tab {
    dock: Weak<Dock>,
    panel: usize,
}

define_class!(
    /// The name of a panel. A click shows it, dragging moves it.
    #[unsafe(super(NSButton, NSControl, NSView, NSResponder, NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "SCADPanelTab"]
    #[ivars = Tab]
    struct TabButton;

    unsafe impl NSObjectProtocol for TabButton {}

    impl TabButton {
        #[unsafe(method(mouseDown:))]
        fn mouse_down(&self, e: &NSEvent) {
            let (Some(window), Some(dock)) = (self.window(), self.ivars().dock.upgrade()) else { return };
            let panel = self.ivars().panel;
            let start = e.locationInWindow();
            let mut dragging = false;
            let wanted = NSEventMask::LeftMouseDragged | NSEventMask::LeftMouseUp | NSEventMask::KeyDown;
            while let Some(e) = window.nextEventMatchingMask(wanted) {
                if e.r#type() == NSEventType::KeyDown {
                    // Escape leaves everything as it is.
                    if e.keyCode() == 53 {
                        dock.mark(None);
                        return;
                    }
                    continue;
                }
                let at = e.locationInWindow();
                dragging |= (at.x - start.x).hypot(at.y - start.y) > 5.0;
                let drop = dock.drop_at(panel, at);
                if e.r#type() == NSEventType::LeftMouseDragged {
                    if dragging {
                        dock.mark(drop);
                    }
                    continue;
                }
                dock.mark(None);
                let screen = window.convertPointToScreen(at);
                // This button goes away when the panels are arranged.
                ui::later(move || match drop {
                    _ if !dragging => dock.show(panel, true),
                    Some(d) => dock.put(panel, d),
                    None => dock.detach(panel, screen),
                });
                return;
            }
        }
    }
);

/// Panels that share a place: their names, and the chosen one below.
struct Group {
    id: usize,
    view: Retained<NSView>,
    header: Retained<NSStackView>,
    content: Retained<NSView>,
}

/// One side of the window with one or more groups, in a column or in a row.
struct Area {
    view: Retained<NSSplitView>,
    groups: RefCell<Vec<Group>>,
    /// The chosen panel of each group.
    front: Cell<[Option<usize>; PANELS.len()]>,
    /// The part each group has along the area; one is average.
    shares: Cell<[f64; PANELS.len()]>,
}

pub struct Dock {
    me: Weak<Dock>,
    pub view: Retained<NSSplitView>,
    middle: Retained<NSSplitView>,
    /// Left, right, bottom and top.
    sizes: Cell<[f64; 4]>,
    areas: [Area; 4],
    panels: Vec<Panel>,
    /// From left to right.
    order: RefCell<Vec<usize>>,
    /// Panels on the same side with the same number are behind each other.
    groups: Cell<[usize; PANELS.len()]>,
    /// Whether panels can be moved, put into windows, and hold a chat, as the menus know it.
    allowed: Cell<[bool; 3]>,
    /// The sides that the user has closed, with all their panels.
    closed: Cell<[bool; 4]>,
    /// Left and right are closed for as long as the window is too narrow.
    narrow: Cell<[bool; 2]>,
    /// The side that was asked for last stays open the longest.
    wanted: Cell<Option<usize>>,
    /// A panel that has opened by itself, and closes by itself.
    guest: Cell<Option<usize>>,
    /// Shows where a panel would go.
    mark: Retained<NSBox>,
    /// Runs while a window with a panel is moved.
    watch: RefCell<Option<Retained<NSTimer>>>,
    /// A button of its own beside the name of a panel.
    buttons: RefCell<Vec<(usize, Retained<NSButton>)>>,
    /// Wants to know when other panels may have become visible.
    arranged: RefCell<Option<Rc<dyn Fn()>>>,
}

/// The least room for the 3D view before a side is closed.
const MIDDLE: f64 = 360.0;

/// Which of left and right have to be closed, given how wide the open ones are.
fn squeeze(all: f64, sides: [Option<f64>; 2], wanted: Option<usize>) -> [bool; 2] {
    let mut closed = [false; 2];
    let fits = |closed: [bool; 2]| {
        let used: f64 = (0..2).filter(|i| !closed[*i]).filter_map(|i| sides[i]).sum();
        used + MIDDLE <= all
    };
    // The parameters go first, then the code.
    for i in if wanted == Some(1) { [0, 1] } else { [1, 0] } {
        if !fits(closed) && sides[i].is_some() && wanted != Some(i) {
            closed[i] = true;
        }
    }
    closed
}

/// The panel for the language model is an experiment that has to be switched on.
pub const CHAT: usize = 8;
const EDITOR: usize = 0;
const CUSTOMIZER: usize = 2;

pub fn chat_allowed() -> bool {
    settings::list("features").iter().any(|f| f == "ai-features")
}

fn allowed() -> [bool; 3] {
    let [a, b] = ["advanced/reorderWindows", "advanced/undockableWindows"].map(settings::flag);
    [a, b, chat_allowed()]
}

fn split(vertical: bool) -> Retained<NSSplitView> {
    let s = NSSplitView::new(ui::mtm());
    s.setVertical(vertical);
    s.setDividerStyle(NSSplitViewDividerStyle::Thin);
    s
}

/// `column` puts groups above each other.
fn area(column: bool, shares: [f64; PANELS.len()]) -> Area {
    let view = split(!column);
    Area { view, groups: RefCell::default(), front: Cell::default(), shares: Cell::new(shares) }
}

fn group(id: usize, column: bool) -> Group {
    let header = ui::row(&[]);
    header.setSpacing(4.0);
    header.setEdgeInsets(NSEdgeInsets { top: 8.0, left: 8.0, bottom: 4.0, right: 8.0 });
    header.setClippingResistancePriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
    let content = NSView::new(ui::mtm());
    let all = ui::column(&[&header, &content]);
    all.setSpacing(0.0);
    ui::stretch(&all, &[&header, &content]);
    header.setContentHuggingPriority_forOrientation(900.0, NSLayoutConstraintOrientation::Vertical);
    content.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Vertical);
    let view = NSView::new(ui::mtm());
    ui::fill(&view, &look::glass());
    ui::fill(&view, &all);
    // Not so strong that it makes the window larger.
    let least = if column {
        view.heightAnchor().constraintGreaterThanOrEqualToConstant(80.0)
    } else {
        view.widthAnchor().constraintGreaterThanOrEqualToConstant(140.0)
    };
    least.setPriority(480.0);
    least.setActive(true);
    Group { id, view, header, content }
}

impl Dock {
    /// `panels` in the order of their names.
    pub fn new(center: &NSView, panels: Vec<Retained<NSView>>) -> Rc<Dock> {
        let mut shares = [[1.0; PANELS.len()]; 4];
        let stored = settings::list("panel/shares");
        shares.iter_mut().flatten().zip(stored).for_each(|(s, t)| *s = t.parse().unwrap_or(*s));
        let mut groups = [0; PANELS.len()];
        let stored = settings::list("panel/groups");
        groups.iter_mut().zip(stored).for_each(|(g, t)| *g = t.parse().unwrap_or(0).min(PANELS.len() - 1));
        let areas = [0, 1, 2, 3].map(|i| area(i < 2, shares[i]));
        let middle = split(false);
        middle.addArrangedSubview(&areas[3].view);
        middle.addArrangedSubview(center);
        middle.addArrangedSubview(&areas[2].view);
        let view = split(true);
        view.addArrangedSubview(&areas[0].view);
        view.addArrangedSubview(&middle);
        view.addArrangedSubview(&areas[1].view);
        for (v, w) in [(&*areas[0].view, 160.0), (&*areas[1].view, 160.0), (&*middle, 200.0)] {
            v.widthAnchor().constraintGreaterThanOrEqualToConstant(w).setActive(true);
        }
        for (v, h) in [(&**areas[2].view, 60.0), (&**areas[3].view, 60.0), (center, 100.0)] {
            v.heightAnchor().constraintGreaterThanOrEqualToConstant(h).setActive(true);
        }
        // The 3D view takes what is left when the window changes.
        view.setHoldingPriority_forSubviewAtIndex(260.0, 0);
        view.setHoldingPriority_forSubviewAtIndex(240.0, 1);
        view.setHoldingPriority_forSubviewAtIndex(260.0, 2);
        middle.setHoldingPriority_forSubviewAtIndex(260.0, 0);
        middle.setHoldingPriority_forSubviewAtIndex(240.0, 1);
        middle.setHoldingPriority_forSubviewAtIndex(260.0, 2);

        let panels = panels.into_iter().zip(PANELS).map(|(view, name)| {
            let stored = settings::text(&format!("panel/{name}"));
            let place = PLACES.iter().find(|p| p.1 == stored.trim_start_matches('-'));
            Panel {
                view,
                place: Cell::new(place.map_or(Place::Bottom, |p| p.0)),
                shown: Cell::new(!stored.starts_with('-')),
                window: RefCell::default(),
            }
        });
        let panels = panels.collect();
        // Left, right, bottom and top. Half of a usual window is left for the view.
        let mut sizes = [380.0, 256.0, 200.0, 200.0];
        let stored = settings::list("panel/sizes");
        sizes.iter_mut().zip(stored).for_each(|(s, t)| *s = t.parse().unwrap_or(*s));
        let sizes = Cell::new(sizes);
        let mut order: Vec<usize> = Vec::new();
        for i in settings::list("panel/order").iter().filter_map(|s| s.parse().ok()).chain(0..PANELS.len()) {
            if i < PANELS.len() && !order.contains(&i) {
                order.push(i);
            }
        }
        let mark = NSBox::new(ui::mtm());
        mark.setBoxType(NSBoxType::Custom);
        mark.setTitlePosition(NSTitlePosition::NoTitle);
        mark.setBorderWidth(2.0);
        mark.setBorderColor(&NSColor::controlAccentColor());
        mark.setFillColor(&NSColor::controlAccentColor().colorWithAlphaComponent(0.25));
        let mut closed = [false; 4];
        for i in settings::list("panel/closed").iter().filter_map(|s| s.parse::<usize>().ok()).filter(|i| *i < 4) {
            closed[i] = true;
        }
        let dock = Rc::new_cyclic(|me| Dock {
            me: me.clone(),
            view,
            middle,
            areas,
            panels,
            sizes,
            order: RefCell::new(order),
            groups: Cell::new(groups),
            allowed: Cell::new(allowed()),
            closed: Cell::new(closed),
            narrow: Cell::default(),
            wanted: Cell::new(None),
            guest: Cell::new(None),
            mark,
            watch: RefCell::default(),
            buttons: RefCell::default(),
            arranged: RefCell::default(),
        });
        dock.arrange();
        dock.view.setPostsFrameChangedNotifications(true);
        let me = Rc::downgrade(&dock);
        // SAFETY: the name is a constant.
        ui::observe(&dock.view, unsafe { NSViewFrameDidChangeNotification }, objc2::sel!(frameDidChange:), move || {
            let me = me.clone();
            // Not while the views are being laid out.
            ui::later(move || {
                if let Some(d) = me.upgrade() {
                    d.make_room();
                }
            });
        });
        dock
    }

    /// Whether any panel belongs to a side now.
    fn has_panels(&self, side: usize) -> bool {
        let here = |p: &Panel| self.area(p.place.get()).is_some_and(|a| std::ptr::eq(a, &self.areas[side]));
        self.panels.iter().enumerate().any(|(i, p)| here(p) && self.is_shown(i))
    }

    fn is_open(&self, side: usize) -> bool {
        self.has_panels(side) && !self.closed.get()[side] && !(side < 2 && self.narrow.get()[side])
    }

    fn squeezed(&self, all: f64, stored: bool) -> [bool; 2] {
        let sizes = self.sizes.get();
        let wide = |i: usize| {
            let v = &self.areas[i].view;
            let size = if stored || v.isHidden() { sizes[i] } else { v.frame().size.width };
            (self.has_panels(i) && !self.closed.get()[i]).then_some(size)
        };
        squeeze(all, [wide(0), wide(1)], self.wanted.get())
    }

    /// Before the first layout, which would make a narrow window wider.
    pub fn start(&self, width: f64) {
        self.narrow.set(self.squeezed(width, true));
        self.arrange();
    }

    /// Closes sides in a narrow window and opens them again in a wide one.
    fn make_room(&self) {
        let all = self.view.frame().size.width;
        if all < 1.0 {
            return;
        }
        let new = self.squeezed(all, false);
        if new == [false; 2] {
            self.wanted.set(None);
        }
        if self.narrow.get() == new {
            return;
        }
        self.remember();
        self.narrow.set(new);
        self.arrange();
        self.restore();
    }

    /// Opens or closes a side with all that is in it. False if there is nothing to open.
    pub fn toggle_side(&self, side: usize) -> bool {
        let open = self.is_open(side);
        if !open && !self.has_panels(side) {
            return false;
        }
        self.close_side(side, open);
        true
    }

    fn close_side(&self, side: usize, on: bool) {
        let mut closed = self.closed.get();
        closed[side] = on;
        self.remember();
        if self.closed.replace(closed) != closed {
            let all: Vec<String> = (0..4).filter(|i| closed[*i]).map(|i| i.to_string()).collect();
            settings::set("panel/closed", &all.join("\n"));
        }
        if side < 2 {
            self.wanted.set((!on).then_some(side));
        }
        self.refresh();
    }

    pub fn is_side_open(&self, side: usize) -> bool {
        self.is_open(side)
    }

    fn refresh(&self) {
        let all = self.view.frame().size.width;
        if all >= 1.0 {
            // What opens now has no size yet but the one it had before.
            self.narrow.set(self.squeezed(all, true));
        }
        self.arrange();
        self.restore();
    }

    /// Opens a panel by itself when it has something to show, and closes it
    /// again. What the user has opened or closed stays that way.
    pub fn offer(&self, panel: usize, on: bool) {
        let p = &self.panels[panel];
        let guest = self.guest.get() == Some(panel);
        if on && !p.shown.get() && p.place.get() != Place::Window && settings::flag("customizer/autoOpen") {
            self.guest.set(Some(panel));
        } else if !on && guest {
            self.guest.set(None);
        } else {
            return;
        }
        self.remember();
        p.shown.set(on);
        self.refresh();
    }

    /// Remembers how wide or high the areas are that can be seen.
    pub fn remember(&self) {
        if self.view.frame().size.width < 1.0 {
            return;
        }
        let mut sizes = self.sizes.get();
        for (i, a) in self.areas.iter().enumerate().filter(|a| !a.1.view.isHidden()) {
            let size = a.view.frame().size;
            sizes[i] = if i >= 2 { size.height } else { size.width };
        }
        self.sizes.set(sizes);
        settings::set("panel/sizes", &sizes.map(ui::shown).join("\n"));
        for (i, a) in self.areas.iter().enumerate().filter(|a| !a.1.view.isHidden()) {
            let groups = a.groups.borrow();
            let long = |g: &Group| {
                let size = g.view.frame().size;
                if i < 2 { size.height } else { size.width }
            };
            let all: f64 = groups.iter().map(long).sum();
            if groups.len() > 1 && all > 1.0 {
                let mut shares = a.shares.get();
                groups.iter().for_each(|g| shares[g.id] = long(g) / all * groups.len() as f64);
                a.shares.set(shares);
            }
        }
        let shares: Vec<String> = self.areas.iter().flat_map(|a| a.shares.get()).map(|s| format!("{s:.3}")).collect();
        settings::set("panel/shares", &shares.join("\n"));
    }

    /// Gives the areas the sizes they had. Needs a window of the right size.
    pub fn restore(&self) {
        self.view.layoutSubtreeIfNeeded();
        let all = self.view.frame().size;
        if all.width < 1.0 {
            return;
        }
        let [left, right, bottom, top] = self.sizes.get();
        if !self.areas[1].view.isHidden() {
            self.view.setPosition_ofDividerAtIndex(all.width - right - self.view.dividerThickness(), 1);
        }
        if !self.areas[0].view.isHidden() {
            self.view.setPosition_ofDividerAtIndex(left, 0);
        }
        if !self.areas[2].view.isHidden() {
            self.middle.setPosition_ofDividerAtIndex(all.height - bottom - self.middle.dividerThickness(), 1);
        }
        if !self.areas[3].view.isHidden() {
            self.middle.setPosition_ofDividerAtIndex(top, 0);
        }
        self.view.layoutSubtreeIfNeeded();
        for (i, a) in self.areas.iter().enumerate().filter(|a| !a.1.view.isHidden()) {
            let groups = a.groups.borrow();
            let size = a.view.frame().size;
            let divider = a.view.dividerThickness();
            let room = if i < 2 { size.height } else { size.width } - divider * groups.len().saturating_sub(1) as f64;
            let shares = a.shares.get();
            let all: f64 = groups.iter().map(|g| shares[g.id]).sum();
            let mut at = 0.0;
            for (n, g) in groups.iter().enumerate().take(groups.len().saturating_sub(1)) {
                at += room * shares[g.id] / all;
                a.view.setPosition_ofDividerAtIndex(at + divider * n as f64, n as isize);
            }
        }
    }

    fn area(&self, place: Place) -> Option<&Area> {
        match place {
            Place::Left => Some(&self.areas[0]),
            Place::Right => Some(&self.areas[1]),
            Place::Bottom => Some(&self.areas[2]),
            Place::Top => Some(&self.areas[3]),
            Place::Window => None,
        }
    }

    pub fn is_shown(&self, panel: usize) -> bool {
        self.panels[panel].shown.get() && (panel != CHAT || chat_allowed())
    }

    /// Whether it is really on the screen, not behind another one.
    pub fn is_visible(&self, panel: usize) -> bool {
        self.panels[panel].view.window().is_some()
    }

    pub fn has_focus(&self, panel: usize) -> bool {
        let view = &self.panels[panel].view;
        let first = view.window().and_then(|w| w.firstResponder()).and_then(|r| r.downcast::<NSView>().ok());
        first.is_some_and(|f| f.isDescendantOf(view))
    }

    /// Gives the keyboard to the first control of a panel that takes it.
    pub fn focus(&self, panel: usize) {
        fn first(v: &NSView) -> Option<Retained<NSView>> {
            if v.acceptsFirstResponder() && !v.isHidden() {
                return Some(v.retain());
            }
            v.subviews().iter().find_map(|s| first(&s))
        }
        let view = &self.panels[panel].view;
        if let (Some(w), Some(v)) = (view.window(), first(view)) {
            w.makeKeyAndOrderFront(None);
            w.makeFirstResponder(Some(&v));
        }
    }

    pub fn show(&self, panel: usize, on: bool) {
        let p = &self.panels[panel];
        // A click on the name of one that opened by itself changes nothing else.
        if self.guest.get() == Some(panel) && !on || on && !p.shown.get() {
            self.guest.set(self.guest.get().filter(|g| *g != panel));
            if panel == CUSTOMIZER {
                settings::set_flag("customizer/autoOpen", on);
            }
        }
        p.shown.set(on);
        if let Some(i) = self.areas.iter().position(|a| self.area(p.place.get()).is_some_and(|b| std::ptr::eq(a, b))) {
            if on {
                let mut front = self.areas[i].front.get();
                front[self.groups.get()[panel]] = Some(panel);
                self.areas[i].front.set(front);
                self.store(panel);
                return self.close_side(i, false);
            }
        }
        self.store(panel);
        self.remember();
        self.refresh();
    }

    fn store(&self, panel: usize) {
        let p = &self.panels[panel];
        let place = PLACES.iter().find(|x| x.0 == p.place.get()).map_or("", |x| x.1);
        let hidden = if p.shown.get() && self.guest.get() != Some(panel) { "" } else { "-" };
        settings::set(&format!("panel/{}", PANELS[panel]), &format!("{hidden}{place}"));
    }

    fn move_to(&self, panel: usize, place: Place, spot: Spot) {
        let mut groups = self.groups.get();
        let homes: Vec<(Place, usize)> = self.panels.iter().zip(groups).map(|(p, g)| (p.place.get(), g)).collect();
        let (order, group) = insert(&self.order.borrow(), &homes, panel, place, spot);
        // Before anything changes, as it reads the sizes of what is there.
        self.remember();
        if let (Spot::Beside { group: beside, .. }, Some(a)) = (spot, self.area(place)) {
            let mut shares = a.shares.get();
            shares[beside] /= 2.0;
            shares[group] = shares[beside];
            a.shares.set(shares);
        }
        groups[panel] = group;
        self.groups.set(groups);
        let list = |l: &[usize]| l.iter().map(usize::to_string).collect::<Vec<_>>().join("\n");
        settings::set("panel/order", &list(&order));
        settings::set("panel/groups", &list(&groups));
        *self.order.borrow_mut() = order;
        self.panels[panel].place.set(place);
        // What `show` remembers must not be the sizes from before.
        self.arrange();
        self.restore();
        self.show(panel, true);
    }

    /// The groups of a side that can be seen, each with its panels.
    fn visible_groups(&self, place: Place) -> Vec<(usize, Vec<usize>)> {
        let groups = self.groups.get();
        let mut found: Vec<(usize, Vec<usize>)> = Vec::new();
        for i in self.order.borrow().iter().copied() {
            if self.panels[i].place.get() == place && self.is_shown(i) {
                match found.iter_mut().find(|g| g.0 == groups[i]) {
                    Some(g) => g.1.push(i),
                    None => found.push((groups[i], vec![i])),
                }
            }
        }
        found
    }

    /// Where a panel goes that is let go at a point of the window.
    fn drop_at(&self, panel: usize, at: NSPoint) -> Option<Drop> {
        if !settings::flag("advanced/reorderWindows") {
            return None;
        }
        let rect = |v: &NSView| {
            let r = v.convertRect_toView(v.bounds(), None);
            [r.origin.x, r.origin.y, r.size.width, r.size.height]
        };
        let areas = self.areas.each_ref().map(|a| (!a.view.isHidden()).then(|| rect(&a.view)));
        let point = [at.x, at.y];
        let (place, frame) = target(point, rect(&self.view), rect(&self.middle), areas, self.sizes.get())?;
        let area = self.area(place)?;
        let groups = area.groups.borrow();
        let Some(g) = groups.iter().find(|g| !area.view.isHidden() && inside(rect(&g.view), point)) else {
            return Some(Drop { place, spot: Spot::Tabs { group: None, before: None }, frame });
        };
        let frame = rect(&g.view);
        let column = matches!(place, Place::Left | Place::Right);
        let below = g.header.isHidden() || point[1] < rect(&g.header)[1];
        // A panel has no other side of itself.
        let alone = self.visible_groups(place).iter().any(|v| v.0 == g.id && v.1 == [panel]);
        if let Some((after, frame)) = half(point, frame, column).filter(|_| below && !alone) {
            return Some(Drop { place, spot: Spot::Beside { group: g.id, after }, frame });
        }
        let names = g.header.arrangedSubviews();
        let names = names.iter().filter_map(|v| v.downcast::<TabButton>().ok());
        // Over the names it goes between them, and further down behind them.
        let before = names.filter(|b| point[1] >= rect(b)[1] - 4.0).find(|b| {
            let r = rect(b);
            point[0] < r[0] + r[2] / 2.0
        });
        let before = before.map(|b| b.ivars().panel);
        Some(Drop { place, spot: Spot::Tabs { group: Some(g.id), before }, frame })
    }

    fn mark(&self, drop: Option<Drop>) {
        self.mark.removeFromSuperview();
        let content = self.view.window().and_then(|w| w.contentView());
        if let (Some(d), Some(content)) = (drop, content) {
            let [x, y, w, h] = d.frame;
            let r = NSRect::new(NSPoint::new(x, y), NSSize::new(w, h));
            self.mark.setFrame(content.convertRect_fromView(r, None));
            content.addSubview(&self.mark);
        }
    }

    fn put(&self, panel: usize, d: Drop) {
        if matches!(d.spot, Spot::Tabs { before: Some(b), .. } if b == panel) {
            return self.show(panel, true);
        }
        self.move_to(panel, d.place, d.spot);
    }

    /// Puts a panel into its own window if that is allowed.
    fn detach(&self, panel: usize, at: NSPoint) {
        if settings::flag("advanced/undockableWindows") {
            self.move_to(panel, Place::Window, Spot::Tabs { group: None, before: None });
            if let Some(w) = &*self.panels[panel].window.borrow() {
                w.setFrameTopLeftPoint(NSPoint::new(at.x - 40.0, at.y + 10.0));
            }
        }
    }

    /// While a window with a panel is dragged over the main window it can be docked.
    fn window_moved(&self, panel: usize) {
        if self.watch.borrow().is_some() || NSEvent::pressedMouseButtons() & 1 == 0 {
            return;
        }
        let me = self.me.clone();
        let last = Cell::new(None);
        *self.watch.borrow_mut() = Some(ui::timer(0.05, true, move || {
            let Some(d) = me.upgrade() else { return };
            if NSEvent::pressedMouseButtons() & 1 != 0 {
                // The command key keeps it a window.
                let free = NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Command);
                let at = d.view.window().map(|w| w.convertPointFromScreen(NSEvent::mouseLocation()));
                last.set(at.filter(|_| !free).and_then(|at| d.drop_at(panel, at)));
                return d.mark(last.get());
            }
            d.mark(None);
            if let Some(t) = d.watch.take() {
                t.invalidate();
            }
            if let Some(drop) = last.get() {
                d.put(panel, drop);
            }
        }));
    }

    /// Follows the settings that say how panels can be moved.
    pub fn apply_settings(&self) {
        let new = allowed();
        if self.allowed.replace(new) == new {
            return;
        }
        if !settings::flag("advanced/undockableWindows") {
            for (i, p) in self.panels.iter().enumerate().filter(|p| p.1.place.get() == Place::Window) {
                p.place.set(Place::Bottom);
                self.store(i);
            }
        }
        self.remember();
        self.arrange();
        self.restore();
    }

    /// Where a panel can go.
    pub fn options(&self, panel: usize) -> Retained<NSMenu> {
        let m = ui::menu("");
        for (place, _, title) in PLACES {
            let dock = self.me.clone();
            let i = ui::menu_item(&tr(title), "", NSEventModifierFlags::empty());
            ui::on_item(&i, move || {
                if let Some(d) = dock.upgrade() {
                    d.move_to(panel, place, Spot::Tabs { group: None, before: None });
                }
            });
            let allowed = if place == Place::Window { "advanced/undockableWindows" } else { "advanced/reorderWindows" };
            if !settings::flag(allowed) {
                // SAFETY: without an action the entry is grey.
                unsafe { i.setAction(None) };
            }
            if self.panels[panel].place.get() == place {
                i.setState(NSControlStateValueOn);
            }
            m.addItem(&i);
        }
        m.addItem(&NSMenuItem::separatorItem(ui::mtm()));
        // The same as dragging, for those who don't.
        let (place, group) = (self.panels[panel].place.get(), self.groups.get()[panel]);
        let groups = if self.is_shown(panel) { self.visible_groups(place) } else { Vec::new() };
        let mine = groups.iter().position(|g| g.0 == group);
        let shared = mine.is_some_and(|i| groups[i].1.len() > 1);
        let other = mine.filter(|_| groups.len() > 1).map(|i| groups[if i > 0 { i - 1 } else { 1 }].0);
        let may = settings::flag("advanced/reorderWindows") && place != Place::Window;
        let column = matches!(place, Place::Left | Place::Right);
        let title = if column { "Show Below the Others" } else { "Show Beside the Others" };
        let dock = self.me.clone();
        ui::add_item(&m, &tr(title), may && shared, move || {
            if let Some(d) = dock.upgrade() {
                d.move_to(panel, place, Spot::Beside { group, after: true });
            }
        });
        let dock = self.me.clone();
        ui::add_item(&m, &tr("Join the Tabs Next to It"), may && other.is_some(), move || {
            if let Some(d) = dock.upgrade() {
                d.move_to(panel, place, Spot::Tabs { group: other, before: None });
            }
        });
        m.addItem(&NSMenuItem::separatorItem(ui::mtm()));
        let dock = self.me.clone();
        ui::add_item(&m, &tr("Close"), true, move || {
            if let Some(d) = dock.upgrade() {
                d.show(panel, false);
            }
        });
        m
    }

    /// Puts all panels where they belong.
    fn arrange(&self) {
        for (i, p) in self.panels.iter().enumerate() {
            if p.place.get() == Place::Window && self.is_shown(i) {
                self.open_window(i);
            } else if let Some(w) = p.window.take() {
                w.orderOut(None);
                w.setContentView(None);
            }
        }
        for (side, place) in [Place::Left, Place::Right, Place::Bottom, Place::Top].into_iter().enumerate() {
            let area = &self.areas[side];
            let open = self.is_open(side);
            area.view.setHidden(!open);
            let wanted = if open { self.visible_groups(place) } else { Vec::new() };
            self.set_groups(side, &wanted);
            for (g, (_, here)) in area.groups.borrow().iter().zip(wanted) {
                self.fill_group(area, g, here);
            }
        }
        if let Some(f) = self.arranged.borrow().clone() {
            ui::later(move || f());
        }
    }

    /// Makes and removes groups of a side. Those that stay in order are not touched.
    fn set_groups(&self, side: usize, wanted: &[(usize, Vec<usize>)]) {
        let area = &self.areas[side];
        let mut groups = area.groups.borrow_mut();
        if groups.iter().map(|g| g.id).eq(wanted.iter().map(|w| w.0)) {
            return;
        }
        groups.retain(|g| {
            let stays = wanted.iter().any(|w| w.0 == g.id);
            if !stays {
                g.view.removeFromSuperview();
            }
            stays
        });
        for (n, (id, _)) in wanted.iter().enumerate() {
            match groups.iter().position(|g| g.id == *id) {
                Some(at) if at == n => {}
                Some(at) => {
                    let g = groups.remove(at);
                    g.view.removeFromSuperview();
                    area.view.insertArrangedSubview_atIndex(&g.view, n as isize);
                    groups.insert(n, g);
                }
                None => {
                    let g = group(*id, side < 2);
                    area.view.insertArrangedSubview_atIndex(&g.view, n as isize);
                    groups.insert(n, g);
                }
            }
        }
    }

    fn fill_group(&self, area: &Area, g: &Group, here: Vec<usize>) {
        let mut fronts = area.front.get();
        let Some(front) = fronts[g.id].filter(|f| here.contains(f)).or(here.first().copied()) else { return };
        fronts[g.id] = Some(front);
        area.front.set(fronts);
        for v in g.header.arrangedSubviews().iter() {
            v.removeFromSuperview();
        }
        // One that stays keeps the keyboard.
        let mut there = false;
        for v in g.content.subviews().iter() {
            if *self.panels[front].view == *v {
                there = true;
            } else {
                v.removeFromSuperview();
            }
        }
        // The code needs no heading, as the title bar has its name and its button.
        g.header.setHidden(here == [EDITOR]);
        for i in here {
            let tab = TabButton::alloc(ui::mtm()).set_ivars(Tab { dock: self.me.clone(), panel: i });
            // SAFETY: this is how a view is initialised.
            let b: Retained<TabButton> = unsafe { msg_send![super(tab), init] };
            b.setTitle(&ui::ns(&tr(PANELS[i])));
            // For the keyboard and for screen readers.
            let dock = self.me.clone();
            ui::on(&b, move || {
                let dock = dock.clone();
                ui::later(move || {
                    if let Some(d) = dock.upgrade() {
                        d.show(i, true);
                    }
                });
            });
            b.setBezelStyle(NSBezelStyle::Toolbar);
            b.setControlSize(NSControlSize::Small);
            b.setShowsBorderOnlyWhileMouseInside(true);
            b.setFont(Some(&ui::interface_font(-2.0, i == front)));
            b.setContentTintColor(Some(&look::name(i == front)));
            // SAFETY: the menu is kept by the button.
            unsafe { b.setMenu(Some(&self.options(i))) };
            b.setToolTip(Some(&ui::ns(&tr("Drag to move this panel, right-click for more"))));
            g.header.addArrangedSubview(&b);
        }
        g.header.addArrangedSubview(&ui::spacer());
        let dock = self.me.clone();
        if let Some((_, b)) = self.buttons.borrow().iter().find(|b| b.0 == front) {
            g.header.addArrangedSubview(b);
        }
        let close = menus::icon_button("close", "Close", move || {
            if let Some(d) = dock.upgrade() {
                d.show(front, false);
            }
        });
        g.header.addArrangedSubview(&close);
        if !there {
            ui::fill(&g.content, &self.panels[front].view);
        }
    }

    /// Gives a panel a button that stands beside its name.
    pub fn set_button(&self, panel: usize, button: &Retained<NSButton>) {
        self.buttons.borrow_mut().push((panel, button.clone()));
        self.arrange();
    }

    pub fn on_arranged(&self, f: impl Fn() + 'static) {
        *self.arranged.borrow_mut() = Some(Rc::new(f));
    }

    fn open_window(&self, i: usize) {
        let p = &self.panels[i];
        if let Some(w) = &*p.window.borrow() {
            return w.orderFront(None);
        }
        let style = NSWindowStyleMask::Titled
            | NSWindowStyleMask::Closable
            | NSWindowStyleMask::Resizable
            | NSWindowStyleMask::UtilityWindow;
        let frame = NSRect::new(NSPoint::new(200.0, 200.0), NSSize::new(420.0, 400.0));
        let w = NSPanel::initWithContentRect_styleMask_backing_defer(
            NSPanel::alloc(ui::mtm()),
            frame,
            style,
            NSBackingStoreType::Buffered,
            false,
        );
        // SAFETY: it is released with the last reference, not when closed.
        unsafe { w.setReleasedWhenClosed(false) };
        w.setTitle(&ui::ns(&tr(PANELS[i])));
        w.setBackgroundColor(Some(&look::panel()));
        w.setFrameAutosaveName(&ui::ns(&format!("Panel{}", PANELS[i])));
        let holder = NSView::new(ui::mtm());
        let close = self.me.clone();
        p.view.removeFromSuperview();
        match self.buttons.borrow().iter().find(|b| b.0 == i) {
            Some((_, b)) => {
                let first = ui::row(&[&ui::spacer(), b]);
                first.setEdgeInsets(NSEdgeInsets { top: 4.0, left: 8.0, bottom: 0.0, right: 8.0 });
                let all = ui::column(&[&first, &p.view]);
                all.setSpacing(0.0);
                ui::stretch(&all, &[&first, &p.view]);
                ui::fill(&holder, &all);
            }
            None => ui::fill(&holder, &p.view),
        }
        w.setContentView(Some(&holder));
        // The title bar has no room for a menu, so the content offers it.
        // SAFETY: the menu is kept by the view.
        unsafe { holder.setMenu(Some(&self.options(i))) };
        // SAFETY: the name is a constant.
        ui::observe(&w, unsafe { NSWindowWillCloseNotification }, objc2::sel!(windowWillClose:), move || {
            // Not while the window is still closing.
            let close = close.clone();
            ui::later(move || {
                if let Some(d) = close.upgrade().filter(|d| d.panels[i].window.borrow().is_some()) {
                    // Docked again, it stays easy to find.
                    d.show(i, false);
                }
            });
        });
        let moved = self.me.clone();
        // SAFETY: the name is a constant.
        ui::observe(&w, unsafe { NSWindowDidMoveNotification }, objc2::sel!(windowDidMove:), move || {
            if let Some(d) = moved.upgrade() {
                d.window_moved(i);
            }
        });
        w.orderFront(None);
        *p.window.borrow_mut() = Some(w);
    }

    pub fn close_windows(&self) {
        for p in &self.panels {
            if let Some(w) = p.window.take() {
                w.orderOut(None);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn narrow_windows() {
        let both = [Some(350.0), Some(250.0)];
        assert_eq!(squeeze(1000.0, both, None), [false, false]);
        assert_eq!(squeeze(900.0, both, None), [false, true]);
        assert_eq!(squeeze(600.0, both, None), [true, true]);
        // What was asked for stays.
        assert_eq!(squeeze(900.0, both, Some(1)), [true, false]);
        assert_eq!(squeeze(500.0, both, Some(0)), [false, true]);
        assert_eq!(squeeze(600.0, [None, Some(250.0)], None), [false, true]);
        assert_eq!(squeeze(500.0, [None, None], None), [false, false]);
    }

    #[test]
    fn finds_the_half() {
        let frame = [100.0, 0.0, 200.0, 400.0];
        assert_eq!(half([150.0, 390.0], frame, true), Some((false, [100.0, 200.0, 200.0, 200.0])));
        assert_eq!(half([150.0, 10.0], frame, true), Some((true, [100.0, 0.0, 200.0, 200.0])));
        assert_eq!(half([110.0, 200.0], frame, true), None);
        assert_eq!(half([110.0, 200.0], frame, false), Some((false, [100.0, 0.0, 100.0, 400.0])));
        assert_eq!(half([290.0, 200.0], frame, false), Some((true, [200.0, 0.0, 100.0, 400.0])));
    }

    #[test]
    fn moves_panels_between_groups() {
        use Place::{Bottom, Left, Right};
        // Two at the bottom, two on the right, one on the left.
        let homes = [(Left, 0), (Bottom, 0), (Right, 0), (Bottom, 0), (Right, 0)];
        let order = [0, 1, 2, 3, 4];
        let tabs = |group, before| Spot::Tabs { group, before };
        let beside = |group, after| Spot::Beside { group, after };
        // The groups are put in a row, and the new one gets a free number.
        assert_eq!(insert(&order, &homes, 3, Bottom, beside(0, true)), (vec![0, 1, 3, 2, 4], 1));
        assert_eq!(insert(&order, &homes, 3, Bottom, beside(0, false)), (vec![0, 3, 1, 2, 4], 1));
        assert_eq!(insert(&order, &homes, 1, Right, tabs(Some(0), Some(4))), (vec![0, 3, 2, 1, 4], 0));
        assert_eq!(insert(&order, &homes, 1, Right, tabs(None, None)), (vec![0, 3, 2, 4, 1], 0));
        // A side without panels.
        let (order, group) = insert(&order, &homes, 1, Place::Top, tabs(None, None));
        assert_eq!((order.len(), group), (5, 1));
    }

    #[test]
    fn finds_the_side() {
        let all = [0.0, 0.0, 1000.0, 800.0];
        let sizes = [300.0, 300.0, 200.0, 200.0];
        // The editor is on the left and the rest is free.
        let areas = [Some([0.0, 0.0, 300.0, 800.0]), None, None, None];
        let middle = [300.0, 0.0, 700.0, 800.0];
        let side = |at| target(at, all, middle, areas, sizes).map(|t| t.0);
        assert_eq!(side([10.0, 400.0]), Some(Place::Left));
        assert_eq!(side([310.0, 400.0]), None);
        assert_eq!(side([990.0, 400.0]), Some(Place::Right));
        assert_eq!(side([600.0, 20.0]), Some(Place::Bottom));
        assert_eq!(side([600.0, 790.0]), Some(Place::Top));
        assert_eq!(side([650.0, 400.0]), None);
        assert_eq!(side([-5.0, 400.0]), None);
        let (_, frame) = target([600.0, 790.0], all, middle, areas, sizes).unwrap();
        assert_eq!(frame, [300.0, 600.0, 700.0, 200.0]);
    }
}
