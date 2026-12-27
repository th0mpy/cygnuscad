//! 3D mice and gamepads.

use crate::menus::{self, Command};
use crate::navigate;
use crate::view3d::View3d;
use crate::{settings, ui, window};
use objc2::rc::Retained;
use objc2_foundation::NSTimer;
use objc2_game_controller::{GCController, GCDevice};
use cygnus_core::camera::Camera;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const AXES: usize = 9;
pub const BUTTONS: usize = 24;

/// What the axes can do, with the names of the settings.
pub const MOVES: [&str; 14] = [
    "translationX", "translationY", "translationZ", "translationXVPRel", "translationYVPRel", "translationZVPRel",
    "rotateX", "rotateY", "rotateZ", "rotateXVPRel", "rotateYVPRel", "rotateZVPRel", "zoom", "zoom2",
];

/// Devices by 3Dconnexion: maker, product and name.
const MICE: [(u16, u16, &str); 18] = [
    (0x046d, 0xc603, "Spacemouse Plus XT"),
    (0x046d, 0xc605, "CADman"),
    (0x046d, 0xc606, "Spacemouse Classic"),
    (0x046d, 0xc621, "Spaceball 5000"),
    (0x046d, 0xc623, "Space Traveller 3D Mouse"),
    (0x046d, 0xc625, "Space Pilot 3D Mouse"),
    (0x046d, 0xc626, "Space Navigator 3D Mouse"),
    (0x046d, 0xc627, "Space Explorer 3D Mouse"),
    (0x046d, 0xc628, "Space Navigator for Notebooks"),
    (0x046d, 0xc629, "SpacePilot Pro 3D Mouse"),
    (0x046d, 0xc62b, "Space Mouse Pro"),
    (0x256f, 0xc62e, "Space Mouse Wireless (cabled)"),
    (0x256f, 0xc62f, "Space Mouse Wireless"),
    (0x256f, 0xc631, "Space Mouse Pro Wireless (cabled)"),
    (0x256f, 0xc632, "Space Mouse Pro Wireless"),
    (0x256f, 0xc635, "Space Mouse Compact"),
    (0x256f, 0xc63a, "Space Mouse Wireless BT"),
    (0x256f, 0xc652, "Universal Receiver"),
];

/// The position of everything on a device.
#[derive(Clone, Debug, PartialEq)]
struct Position {
    axes: [f64; AXES],
    /// One bit for each button.
    buttons: u32,
}

const REST: Position = Position { axes: [0.0; AXES], buttons: 0 };

/// Takes over what a message of a 3D mouse says.
fn decode(message: &[u8], p: &mut Position) {
    let word = |i: usize| i16::from_le_bytes([message[i], message[i + 1]]);
    let axis = |i: usize| f64::from(word(i)) / 350.0;
    match (message.first(), message.len()) {
        (Some(kind @ (1 | 2)), 7) => {
            let first = if *kind == 1 { 0 } else { 3 };
            (0..3).for_each(|i| p.axes[first + i] = axis(2 * i + 1));
        }
        (Some(1), 13) => (0..6).for_each(|i| p.axes[i] = axis(2 * i + 1)),
        (Some(3), 3..) => p.buttons = u32::from(word(1) as u16),
        _ => {}
    }
}

#[derive(Default)]
struct Shared {
    /// The name of the device while it is connected.
    name: Option<String>,
    position: Option<Position>,
    /// Buttons that went down since the last look, so that no short press is lost.
    pressed: u32,
}

/// Listens to a 3D mouse until told to stop. Looks for one every few seconds.
fn listen(shared: &Mutex<Shared>, stop: &AtomicBool) {
    let lock = || shared.lock().unwrap_or_else(|e| e.into_inner());
    let mut api = None;
    while !stop.load(Ordering::Relaxed) {
        match &mut api {
            None => api = hidapi::HidApi::new().ok(),
            Some(a) => _ = a.refresh_devices(),
        }
        let found = api.iter().flat_map(|a| a.device_list().map(move |d| (a, d))).find_map(|(a, d)| {
            let mouse = MICE.iter().find(|m| (m.0, m.1) == (d.vendor_id(), d.product_id()))?;
            Some((d.open_device(a).ok()?, mouse.2))
        });
        if let Some((device, name)) = found {
            lock().name = Some(format!("3Dconnexion {name}"));
            let mut position = REST;
            let mut buffer = [0; 64];
            while !stop.load(Ordering::Relaxed) {
                let Ok(length) = device.read_timeout(&mut buffer, 300) else { break };
                let before = position.buttons;
                decode(&buffer[..length], &mut position);
                let mut s = lock();
                s.pressed |= position.buttons & !before;
                s.position = Some(position.clone());
            }
            *lock() = Shared::default();
        }
        for _ in 0..20 {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    }
}

struct Mouse {
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
}

impl Mouse {
    fn start() -> Mouse {
        let m = Mouse { shared: Arc::default(), stop: Arc::default() };
        let (shared, stop) = (m.shared.clone(), m.stop.clone());
        std::thread::spawn(move || listen(&shared, &stop));
        m
    }
}

impl Drop for Mouse {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The first gamepad, with the numbers for its parts that the original uses.
fn gamepad() -> Option<(String, Position)> {
    // SAFETY: the system fills in the values on the main thread, where this runs.
    unsafe {
        let _ = ui::mtm();
        let controllers = GCController::controllers();
        let (c, pad) = controllers.iter().find_map(|c| c.extendedGamepad().map(|p| (c, p)))?;
        let name = c.vendorName().map_or_else(|| "Gamepad".into(), |n| n.to_string());
        let (left, right) = (pad.leftThumbstick(), pad.rightThumbstick());
        let mut axes = [0.0; AXES];
        // There down is positive, here up.
        let values = [
            left.xAxis().value(), -left.yAxis().value(), right.xAxis().value(), -right.yAxis().value(),
            pad.leftTrigger().value(), pad.rightTrigger().value(),
        ];
        axes.iter_mut().zip(values).for_each(|(a, v)| *a = f64::from(v));
        let cross = pad.dpad();
        let on = |b: Option<Retained<objc2_game_controller::GCControllerButtonInput>>| b.is_some_and(|b| b.isPressed());
        let buttons = [
            pad.buttonA().isPressed(), pad.buttonB().isPressed(), pad.buttonX().isPressed(), pad.buttonY().isPressed(),
            pad.leftShoulder().isPressed(), pad.rightShoulder().isPressed(),
            on(pad.buttonOptions()), pad.buttonMenu().isPressed(),
            on(pad.leftThumbstickButton()), on(pad.rightThumbstickButton()), false,
            cross.up().isPressed(), cross.down().isPressed(), cross.left().isPressed(), cross.right().isPressed(),
            on(pad.buttonHome()),
        ];
        let buttons = buttons.iter().enumerate().fold(0, |all, (i, b)| all | u32::from(*b) << i);
        Some((name, Position { axes, buttons }))
    }
}

/// How the axes move the camera.
struct Mapping {
    trim: [f64; AXES],
    dead: [f64; AXES],
    /// An axis from 1, negative if it is turned around, 0 for none.
    moves: [i32; MOVES.len()],
    /// Translation, rotation, both relative to the view, and zoom.
    gain: [f64; 5],
}

/// Fine near the middle and fast at the end.
fn scale(v: f64) -> f64 {
    v.signum() * ((4.0 * v.abs()).exp() - 1.0) / 5.0
}

/// Setting names of the speeds, in the order of `Mapping::gain`.
pub const GAINS: [&str; 5] = ["translationGain", "translationVPRelGain", "rotateGain", "rotateVPRelGain", "zoomGain"];

impl Mapping {
    fn stored() -> Mapping {
        let number = |key: String| settings::number(&format!("input/{key}"));
        Mapping {
            trim: std::array::from_fn(|i| number(format!("axisTrim{i}"))),
            dead: std::array::from_fn(|i| number(format!("axisDeadzone{i}"))),
            moves: MOVES.map(|m| settings::text(&format!("input/{m}")).parse().unwrap_or(0)),
            gain: GAINS.map(|g| number(g.into())),
        }
    }

    fn amount(&self, which: usize, axes: &[f64; AXES]) -> f64 {
        let axis = self.moves[which];
        let i = axis.unsigned_abs() as usize;
        if !(1..=AXES).contains(&i) {
            return 0.0;
        }
        // Some devices go beyond 1, where the speed would grow without a limit.
        let v = (axes[i - 1] + self.trim[i - 1]).clamp(-1.5, 1.5);
        if v.abs() < self.dead[i - 1] { 0.0 } else { scale(v) * f64::from(axis.signum()) }
    }

    /// False if nothing moves.
    fn apply(&self, axes: &[f64; AXES], c: &mut Camera) -> bool {
        let group = |first: usize, gain: f64| {
            let by = [0, 1, 2].map(|i| self.amount(first + i, axes) * gain);
            by.iter().any(|v| v.abs() > 0.01).then_some(by)
        };
        let before = c.clone();
        if let Some(by) = group(0, self.gain[0]) {
            let far = 0.001 * c.distance;
            // The original leaves the distance out for y, which makes that axis much faster.
            (0..3).for_each(|i| c.object_trans[i] += far * by[i]);
        }
        if let Some(by) = group(3, self.gain[1]) {
            navigate::pan(c, by);
        }
        if let Some(by) = group(6, self.gain[2]) {
            navigate::turn(c, by);
        }
        if let Some(by) = group(9, self.gain[3]) {
            navigate::turn_seen(c, by);
        }
        let zoom = (self.amount(12, axes) + self.amount(13, axes)) * self.gain[4];
        if zoom.abs() > 0.01 {
            navigate::zoom(c, zoom);
        }
        (before.object_trans, before.object_rot, before.distance) != (c.object_trans, c.object_rot, c.distance)
    }
}

/// Everything a button can do: the name that is stored and the one that is shown.
pub fn actions() -> Vec<(String, String)> {
    let mut all = vec![(String::new(), crate::i18n::tr("None")), ("TogglePerspective".into(), crate::i18n::tr("Toggle Perspective"))];
    all.extend(menus::commands().map(|(c, title)| (format!("{c:?}"), title)));
    all.extend(crate::panels::STEPS.iter().map(|(name, title)| {
        (format!("animate::{name}"), format!("{} → {}", crate::i18n::tr("animation"), crate::i18n::tr(title)))
    }));
    all
}

fn act(name: &str) {
    let Some(w) = window::current() else { return };
    if name == "TogglePerspective" {
        let flat = window::state(Command::Orthogonal).1;
        window::perform(if flat { Command::Perspective } else { Command::Orthogonal });
    } else if let Some(step) = name.strip_prefix("animate::") {
        w.step_animation(step);
    } else if let Some((c, _)) = menus::commands().find(|c| format!("{:?}", c.0) == name) {
        if window::state(c).0 {
            window::perform(c);
        }
    }
}

thread_local! {
    static MOUSE: RefCell<Option<Mouse>> = const { RefCell::new(None) };
    static TIMER: RefCell<Option<Retained<NSTimer>>> = const { RefCell::new(None) };
    static NOW: RefCell<Position> = const { RefCell::new(REST) };
    static PAD_BUTTONS: Cell<u32> = const { Cell::new(0) };
    static MAPPING: RefCell<Option<Mapping>> = const { RefCell::new(None) };
}

/// Starts and stops listening as the settings say.
pub fn configure() {
    MAPPING.set(Some(Mapping::stored()));
    let (mouse, pad) = (settings::flag("input/enableDriverHIDAPI"), settings::flag("input/enableDriverQGAMEPAD"));
    MOUSE.with(|m| {
        let mut m = m.borrow_mut();
        if m.is_some() != mouse {
            *m = mouse.then(Mouse::start);
        }
    });
    TIMER.with(|t| {
        let mut t = t.borrow_mut();
        if t.is_some() != (mouse || pad) {
            if let Some(old) = t.take() {
                old.invalidate();
            }
            *t = (mouse || pad).then(|| ui::timer(0.03, true, look));
        }
    });
    if !mouse && !pad {
        NOW.set(REST);
    }
}

/// Looks at the devices and does what they ask for.
fn look() {
    let (mut position, mut pressed) = (None, 0);
    MOUSE.with(|m| {
        if let Some(m) = &*m.borrow() {
            let mut s = m.shared.lock().unwrap_or_else(|e| e.into_inner());
            position = s.position.clone();
            pressed = std::mem::take(&mut s.pressed);
        }
    });
    if position.is_none() && settings::flag("input/enableDriverQGAMEPAD") {
        position = gamepad().map(|g| g.1);
        let now = position.as_ref().map_or(0, |p| p.buttons);
        pressed |= now & !PAD_BUTTONS.replace(now);
    }
    let position = position.unwrap_or(REST);
    NOW.set(position.clone());
    // Devices are for the window in front, and only while the program is.
    if !objc2_app_kit::NSApplication::sharedApplication(ui::mtm()).isActive() {
        return;
    }
    if let Some(w) = window::current() {
        let view: &View3d = w.view();
        let mut c = view.camera();
        if MAPPING.with(|m| m.borrow().as_ref().is_some_and(|m| m.apply(&position.axes, &mut c))) {
            view.change(|old| *old = c);
        }
    }
    for i in (0..BUTTONS).filter(|i| pressed >> i & 1 != 0) {
        let name = settings::text(&format!("input/button{i}"));
        if !name.is_empty() {
            act(&name);
        }
    }
}

/// The axes with their trim, and the buttons that are down.
pub fn now() -> ([f64; AXES], u32) {
    let p = NOW.with(|n| n.borrow().clone());
    (std::array::from_fn(|i| p.axes[i] + settings::number(&format!("input/axisTrim{i}"))), p.buttons)
}

/// Makes the current position of the axes the middle, or forgets that.
pub fn trim(set: bool) {
    let axes = NOW.with(|n| n.borrow().axes);
    for (i, v) in axes.iter().enumerate() {
        settings::set(&format!("input/axisTrim{i}"), &ui::shown(if set { -v } else { 0.0 }));
    }
    configure();
}

/// What is switched on, and which device is connected.
pub fn drivers() -> String {
    let mut all = Vec::new();
    MOUSE.with(|m| {
        if let Some(m) = &*m.borrow() {
            let s = m.shared.lock().unwrap_or_else(|e| e.into_inner());
            all.push(format!("HIDAPI: {}", s.name.as_deref().unwrap_or("not connected")));
        }
    });
    if settings::flag("input/enableDriverQGAMEPAD") {
        all.push(format!("Gamepad: {}", gamepad().map_or("not connected".into(), |g| g.0)));
    }
    if all.is_empty() { "none".into() } else { all.join(", ") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn understands_messages() {
        let mut p = REST;
        // 350 and -350 in the two bytes of an axis.
        decode(&[1, 0x5e, 0x01, 0xa2, 0xfe, 0, 0], &mut p);
        decode(&[2, 0, 0, 0, 0, 0x5e, 0x01], &mut p);
        assert_eq!(p.axes[..6], [1.0, -1.0, 0.0, 0.0, 0.0, 1.0]);
        decode(&[3, 0b10, 0b1], &mut p);
        assert_eq!(p.buttons, 0b1_0000_0010);
        // The middle is a position like any other.
        decode(&[1; 13].map(|_| 0), &mut p);
        assert_eq!(p.axes[0], 1.0);
        decode(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], &mut p);
        assert_eq!(p.axes, [0.0; AXES]);
        for wrong in [&[][..], &[1], &[3, 1], &[1, 2, 3], &[9; 7]] {
            decode(wrong, &mut p);
        }
    }

    fn mapping() -> Mapping {
        // The settings as they are at first.
        let moves = MOVES.map(|m| settings::default(&format!("input/{m}")).parse().unwrap_or(0));
        Mapping { trim: [0.0; AXES], dead: [0.1; AXES], moves, gain: [1.0; 5] }
    }

    #[test]
    fn moves_the_camera() {
        let m = mapping();
        assert_eq!(m.moves[..3], [1, -2, -3]);
        assert_eq!(m.moves[6..9], [4, -5, -6]);
        let mut c = Camera::default();
        let start = c.clone();
        assert!(!m.apply(&[0.09; AXES], &mut c));
        assert_eq!((c.object_trans, c.object_rot), (start.object_trans, start.object_rot));
        let mut axes = [0.0; AXES];
        (axes[1], axes[3]) = (1.0, 0.5);
        assert!(m.apply(&axes, &mut c));
        assert!(c.object_trans[1] < start.object_trans[1] && c.object_trans[0] == start.object_trans[0]);
        assert!(c.object_rot[0] > start.object_rot[0] && c.object_rot[2] == start.object_rot[2]);
        // The same as in the original.
        assert!((scale(1.0) - 10.72).abs() < 0.001 && (scale(-1.0) + 10.72).abs() < 0.001);
    }

    #[test]
    fn trim_moves_the_middle() {
        let mut m = mapping();
        m.trim[0] = -0.4;
        let mut axes = [0.0; AXES];
        axes[0] = 0.4;
        assert_eq!(m.amount(0, &axes), 0.0);
        axes[0] = 0.0;
        assert!(m.amount(0, &axes) < 0.0);
    }
}
