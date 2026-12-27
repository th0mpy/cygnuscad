//! Lets assistants such as Claude see the design in front. The command line program speaks with
//! them, and hands on what they ask through a socket that only this user can open.
//!
//! Nobody gets in unless the setting is on and the user has agreed.

use crate::engine::{Control, Field};
use crate::i18n::tr;
use crate::menus::Command;
use crate::window::{self, Window};
use crate::{about, ai, notes, section, settings, ui};
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2_app_kit::*;
use objc2_foundation::NSBundle;
use cygnus_core::diag::Group;
use cygnus_core::fileutils;
use cygnus_core::json::{self, object, string, text, Json};
use cygnus_render::Cut;
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex, MutexGuard};

const KEY: &str = "assistant/enabled";
/// More connections than this at once are turned away.
const MOST: usize = 8;
/// The longest request, in bytes.
const LONGEST: u64 = 4 << 20;
/// The most code in one answer, in bytes. The rest can be asked for by its lines.
const MOST_CODE: usize = 100_000;
const MOST_MESSAGES: usize = 100;
/// After this many refusals nobody else gets to ask, so that no program can wear the user out.
const MOST_REFUSED: usize = 3;
const PICTURE: [u32; 2] = [1024, 768];

/// The open connections, with their numbers.
type Streams = Arc<Mutex<Vec<(u64, UnixStream)>>>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Listens until it is dropped, which also ends all connections.
struct Door {
    path: PathBuf,
    open: Arc<AtomicBool>,
    streams: Streams,
}

impl Door {
    fn open(path: PathBuf) -> std::io::Result<Door> {
        let folder = path.parent().unwrap_or(&path);
        std::fs::DirBuilder::new().recursive(true).mode(0o700).create(folder)?;
        // It may be there from before.
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
        if UnixStream::connect(&path).is_ok() {
            return Err(std::io::Error::other(tr("Another copy of this program is listening already.")));
        }
        // Nobody listens there any more.
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        let listener = UnixListener::bind(&path)?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
        let door = Door { path, open: Arc::new(AtomicBool::new(true)), streams: Streams::default() };
        let (open, streams) = (door.open.clone(), door.streams.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if !open.load(Ordering::SeqCst) {
                    return;
                }
                match stream {
                    Ok(s) => welcome(s, &streams),
                    // Such as when too many files are open.
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(200)),
                }
            }
        });
        Ok(door)
    }
}

impl Drop for Door {
    fn drop(&mut self) {
        self.open.store(false, Ordering::SeqCst);
        // Wakes the thread, so that it sees that this is over.
        let _ = UnixStream::connect(&self.path);
        let _ = std::fs::remove_file(&self.path);
        for (_, s) in lock(&self.streams).iter() {
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
    }
}

/// Gives a connection a thread of its own.
fn welcome(stream: UnixStream, streams: &Streams) {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let Ok(copy) = stream.try_clone() else { return };
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let mut all = lock(streams);
    if all.len() >= MOST {
        return;
    }
    all.push((id, copy));
    let streams = streams.clone();
    std::thread::spawn(move || {
        listen(id, stream);
        lock(&streams).retain(|s| s.0 != id);
        DispatchQueue::main().exec_async(move || ui::later(move || left(id)));
    });
}

/// Answers one request after the other, each with a line.
fn listen(id: u64, stream: UnixStream) {
    let mut stream = BufReader::new(stream);
    loop {
        let mut request = Vec::new();
        let read = stream.by_ref().take(LONGEST).read_until(b'\n', &mut request);
        if read.is_err() || !request.ends_with(b"\n") {
            return;
        }
        let (send, answer) = channel();
        // From a timer, since a dialog may wait inside of it.
        DispatchQueue::main().exec_async(move || {
            ui::later(move || {
                // It may have been given up meanwhile.
                let _ = send.send(serve(id, &request));
            })
        });
        let Ok(answer) = answer.recv() else { return };
        if stream.get_mut().write_all(&answer).is_err() {
            return;
        }
    }
}

#[derive(Default)]
struct State {
    door: Option<Door>,
    /// The connections that were let in, and under which names.
    guests: Vec<(u64, String)>,
    /// What the user has said to each name since the program was started.
    allowed: Vec<String>,
    refused: Vec<String>,
    asking: bool,
    failed: bool,
}

thread_local!(static STATE: RefCell<State> = RefCell::default());

fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn identifier() -> String {
    NSBundle::mainBundle().bundleIdentifier().map_or("app.cygnuscad.CygnusCAD".into(), |i| i.to_string())
}

/// Starts or stops to listen, as the setting says.
pub fn configure() {
    let wanted = settings::flag(KEY);
    if !wanted {
        // Switched off and on again, everybody has to ask anew.
        let old = with(std::mem::take);
        if old.door.is_some() {
            drop(old);
            window::assistants_changed();
        }
        return;
    }
    if with(|s| s.door.is_some()) {
        return;
    }
    match Door::open(fileutils::assistant_socket(&identifier())) {
        Ok(d) => with(|s| (s.door, s.failed) = (Some(d), false)),
        Err(e) => {
            // It is tried again with every change of a setting, but said once.
            if !with(|s| std::mem::replace(&mut s.failed, true)) {
                let what = format!("{} {e}", tr("Assistants cannot connect:"));
                window::current().iter().for_each(|w| w.log(Group::UiWarning, &what));
            }
        }
    }
}

/// Who is connected, each name once.
pub fn names() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    with(|s| s.guests.iter().for_each(|g| if !out.contains(&g.1) { out.push(g.1.clone()) }));
    out
}

fn left(id: u64) {
    let gone = with(|s| {
        let before = s.guests.len();
        s.guests.retain(|g| g.0 != id);
        s.guests.len() != before
    });
    if gone {
        window::assistants_changed();
    }
}

/// Ends the connections under a name. It does not get in again until the user says so.
fn send_away(name: &str) {
    with(|s| {
        s.allowed.retain(|n| n != name);
        if !s.refused.iter().any(|n| n == name) {
            s.refused.push(name.into());
        }
        let gone: Vec<u64> = s.guests.iter().filter(|g| g.1 == name).map(|g| g.0).collect();
        s.guests.retain(|g| g.1 != name);
        if let Some(d) = &s.door {
            for (_, stream) in lock(&d.streams).iter().filter(|c| gone.contains(&c.0)) {
                let _ = stream.shutdown(std::net::Shutdown::Both);
            }
        }
    });
    window::assistants_changed();
}

/// For the sign in the title bar.
pub fn menu() -> Retained<NSMenu> {
    let menu = ui::menu("");
    ui::add_item(&menu, &tr("Can see the design in front, but not change it"), false, || {});
    menu.addItem(&NSMenuItem::separatorItem(ui::mtm()));
    for name in names() {
        let title = tr("Disconnect %1").replace("%1", &name);
        ui::add_item(&menu, &title, true, move || send_away(&name));
    }
    menu
}

/// What makes Claude Code know this program.
pub fn command() -> String {
    let program = std::env::current_exe().ok().and_then(|p| Some(p.parent()?.join("cygnus-cli")));
    let program = program.unwrap_or_default().to_string_lossy().replace('\'', r"'\''");
    format!("claude mcp add {} -- '{program}' mcp", about::NAME.to_lowercase().replace(' ', "-"))
}

/// A name as it can be shown: short, and without signs that could make it look like another text.
fn clean(name: &str) -> String {
    let kept: String = name.chars().filter(|c| c.is_alphanumeric() || " -_.+()".contains(*c)).take(40).collect();
    let kept = kept.trim();
    if kept.is_empty() { tr("An assistant") } else { kept.into() }
}

/// Lets a connection in, if need be after asking the user.
fn admit(id: u64, name: &str) -> Result<(), String> {
    let known = with(|s| {
        if s.door.is_none() {
            return Some(Err("The user has switched this connection off.".into()));
        }
        if s.refused.iter().any(|n| n == name) || s.refused.len() >= MOST_REFUSED {
            return Some(Err("The user does not want you to see the design. Do not try again unless the user asks you to. They can let you in again by switching the setting for assistants off and on.".into()));
        }
        if s.allowed.iter().any(|n| n == name) {
            return Some(Ok(()));
        }
        None
    });
    match known {
        Some(Ok(())) => {}
        Some(e) => return e,
        None => {
            // A question on top of another dialog would only confuse.
            if with(|s| s.asking) || NSApplication::sharedApplication(ui::mtm()).modalWindow().is_some() {
                return Err(format!("The user has to answer a question in {} first. Try again after that.", about::NAME));
            }
            with(|s| s.asking = true);
            let agreed = ask(name);
            with(|s| s.asking = false);
            if !agreed {
                send_away(name);
                return Err("The user does not want you to see the design.".into());
            }
            // It may have been switched off while the question was open.
            if with(|s| s.door.is_none()) {
                return Err("The user has switched this connection off.".into());
            }
            with(|s| s.allowed.push(name.into()));
        }
    }
    let new = with(|s| {
        let there = s.door.as_ref().is_some_and(|d| lock(&d.streams).iter().any(|c| c.0 == id));
        let guest = (id, name.to_string());
        let new = there && !s.guests.contains(&guest);
        if new {
            s.guests.push(guest);
        }
        new
    });
    if new {
        window::assistants_changed();
    }
    Ok(())
}

fn ask(name: &str) -> bool {
    let app = NSApplication::sharedApplication(ui::mtm());
    app.requestUserAttention(NSRequestUserAttentionType::InformationalRequest);
    let title = tr("Let “%1” see your design?").replace("%1", name);
    let body = tr("A program on this Mac wants to read the design in front, its messages and pictures of it. That includes designs you bring to the front later. It cannot change anything.\n\n“%1” is what the program calls itself. Only agree if you have just asked an assistant to look at your design.\n\nWhat it reads may be sent to the company that runs the assistant. Your answer counts until you quit, or until you disconnect it in the title bar.").replace("%1", name);
    // The return key refuses, in case somebody is typing.
    ui::ask(&title, &body, &["Don’t Allow", "Allow"], false) == 1
}

// What can be asked

fn number(v: f64) -> Json {
    // Without the noise of single precision.
    Json::number((v * 1e4).round() / 1e4)
}

fn whole(v: usize) -> Json {
    ai::number(v as i64)
}

fn said(what: &str) -> Json {
    object(vec![("type", text("text")), ("text", text(what))])
}

fn as_text(j: &Json) -> Json {
    let mut out = Vec::new();
    j.write(&mut out, 1);
    said(&String::from_utf8_lossy(&out))
}

/// Answers a request with a line.
fn serve(id: u64, request: &[u8]) -> Vec<u8> {
    let request = json::parse(request).unwrap_or(Json::Null);
    let name = clean(&string(request.get("name")).unwrap_or_default());
    let result = admit(id, &name).and_then(|()| {
        let w = window::current().ok_or("No design is open. Ask the user to open one.")?;
        let arguments = request.get("arguments").unwrap_or(&Json::Null);
        match string(request.get("tool")).unwrap_or_default().as_str() {
            "get_design" => design(&w, arguments),
            "get_parameters" => Ok(vec![as_text(&parameters(&w))]),
            "get_result" => Ok(vec![as_text(&result(&w))]),
            "get_picture" => picture(&w, arguments),
            other => Err(format!("{} does not know the tool '{other}'.", about::NAME)),
        }
    });
    let (content, failed) = match result {
        Ok(c) => (c, false),
        Err(e) => (vec![said(&e)], true),
    };
    let mut out = Vec::new();
    object(vec![("content", Json::Array(content)), ("isError", Json::Bool(failed))]).write(&mut out, 0);
    out.push(b'\n');
    out
}

fn line_number(j: Option<&Json>) -> Option<usize> {
    match j {
        Some(Json::Number(v, _)) if *v >= 1.0 => Some(*v as usize),
        _ => None,
    }
}

/// The lines from `first` to `last`, counted from 1, as far as there is room for them, and the
/// number of the last one that is there.
fn part(code: &str, first: usize, last: usize, room: usize) -> (String, usize) {
    let (mut out, mut end) = (String::new(), first - 1);
    for (i, l) in code.lines().enumerate().skip(first - 1).take_while(|l| l.0 < last) {
        // One long line is cut rather than left out.
        if !out.is_empty() && out.len() + l.len() > room {
            break;
        }
        let mut fits = l.len().min(room);
        while !l.is_char_boundary(fits) {
            fits -= 1;
        }
        out += &l[..fits];
        out.push('\n');
        end = i + 1;
    }
    (out, end)
}

fn design(w: &Window, arguments: &Json) -> Result<Vec<Json>, String> {
    let d = w.doc();
    let code = d.code.contents();
    let lines = code.lines().count();
    let first = line_number(arguments.get("first_line")).unwrap_or(1);
    let last = line_number(arguments.get("last_line")).unwrap_or(usize::MAX);
    if first > last || first > lines.max(1) {
        return Err(format!("There are no such lines. The design has {lines}."));
    }
    let (shown, end) = part(&code, first, last, MOST_CODE);
    let about = object(vec![
        ("name", text(&d.name())),
        ("lines", whole(lines)),
        ("first_line", whole(first)),
        ("last_line", whole(end)),
        ("unsaved_changes", Json::Bool(d.is_modified())),
    ]);
    Ok(vec![as_text(&about), said(&shown)])
}

fn parameter(f: &Field, value: &str) -> Json {
    let mut out = vec![("name", text(&f.name)), ("value", text(value))];
    if !f.description.is_empty() {
        out.push(("description", text(&f.description)));
    }
    if !f.group.is_empty() {
        out.push(("group", text(&f.group)));
    }
    match &f.control {
        Control::Check => out.push(("kind", text("true or false"))),
        Control::Text { longest } => {
            out.push(("kind", text("text")));
            out.extend(longest.map(|l| ("longest", whole(l))));
        }
        Control::Numbers { min, max, step, vector } => {
            out.push(("kind", text(if *vector { "several numbers" } else { "number" })));
            out.extend([("min", min), ("max", max), ("step", step)].into_iter().filter_map(|(k, v)| Some((k, number((*v)?)))));
        }
        Control::Choice(all) => {
            out.push(("kind", text("choice")));
            let choices = all.iter().map(|(label, value, _)| object(vec![("label", text(label)), ("value", text(value))]));
            out.push(("choices", Json::Array(choices.collect())));
        }
    }
    object(out)
}

fn parameters(w: &Window) -> Json {
    let d = w.doc();
    let p = d.parameters.borrow();
    let chosen = p.values().unwrap_or_default();
    let value = |f: &Field| chosen.iter().find(|v| v.0 == f.name).map_or(f.default.clone(), |v| v.1.clone());
    let all = p.fields.iter().map(|f| parameter(f, &value(f))).collect();
    let mut out = vec![("parameters", Json::Array(all))];
    if let Some(set) = p.current.and_then(|c| p.sets.get(c)) {
        out.push(("note", text(&format!("The values are from the saved set '{}', not from the code.", set.0))));
    }
    object(out)
}

fn three(v: [f64; 3], flat: bool) -> Json {
    Json::Array(v[..if flat { 2 } else { 3 }].iter().map(|v| number(*v)).collect())
}

fn result(w: &Window) -> Json {
    let d = w.doc();
    let shown = d.shown.now();
    let mut out = vec![
        ("state", text(match (&shown, w.is_running()) {
            (_, true) => "running now, ask again in a moment",
            (None, _) => "not run yet",
            (Some(_), _) if w.is_up_to_date() => "up to date with the code",
            _ => "older than the code, which has changed since",
        })),
    ];
    if let Some(s) = &shown {
        match s.extent {
            Some(e) => {
                out.push(("size_in_mm", three(e.size, e.flat)));
                if !e.exact {
                    out.push(("size_note", text("This is the most it can be. A render tells the exact size.")));
                }
                if let Some([min, max]) = w.view().corners() {
                    out.push(("lowest_corner", three(min, e.flat)));
                    out.push(("highest_corner", three(max, e.flat)));
                }
            }
            None => out.push(("size_note", text("There is nothing to see."))),
        }
        out.extend(s.seconds.map(|s| ("seconds", number(s))));
    }
    match w.messages() {
        Some(all) => {
            let kind = |g: Group| if notes::is_error(g) { "error" } else if notes::is_warning(g) { "warning" } else { "echo" };
            let shown = all.iter().take(MOST_MESSAGES).map(|l| {
                let mut m = vec![("kind", text(kind(l.group))), ("text", text(&l.message))];
                if l.line > 0 {
                    m.push(("line", whole(l.line)));
                }
                // Only the name, as the folders are nobody's business.
                if !l.file.is_empty() && l.file != d.path() {
                    m.push(("file", text(&fileutils::file_name(&l.file))));
                }
                object(m)
            });
            out.push(("messages", Json::Array(shown.collect())));
            if all.len() > MOST_MESSAGES {
                out.push(("messages_left_out", whole(all.len() - MOST_MESSAGES)));
            }
        }
        None => out.push(("messages_note", text("Another design ran last, so there are no messages of this one."))),
    }
    object(out)
}

/// Where to cut a design open.
fn cut(asked: &Json, corners: [[f64; 3]; 2]) -> Result<Cut, String> {
    let axis = match string(asked.get("axis")).as_deref() {
        Some("x") => 0,
        Some("y") => 1,
        Some("z") => 2,
        _ => return Err("The axis of a section has to be x, y or z.".into()),
    };
    let [min, max] = corners.map(|c| c[axis]);
    let at = match asked.get("at") {
        Some(Json::Number(v, _)) if (min..=max).contains(v) => *v,
        None | Some(Json::Null) => section::middle(corners, axis),
        _ => return Err(format!("The section has to be between {} and {}.", ui::shown(min), ui::shown(max))),
    };
    let upper = match string(asked.get("keep")).as_deref() {
        Some("upper") => true,
        Some("lower") => false,
        _ => section::UPPER[axis],
    };
    Ok(Cut { axis, at, upper })
}

fn picture(w: &Window, arguments: &Json) -> Result<Vec<Json>, String> {
    use Command as C;
    let from = string(arguments.get("from")).unwrap_or("diagonal".into());
    let side = match from.as_str() {
        "current" => None,
        "diagonal" => window::side(C::Diagonal),
        "front" => window::side(C::Front),
        "back" => window::side(C::Back),
        "left" => window::side(C::Left),
        "right" => window::side(C::Right),
        "top" => window::side(C::Top),
        "bottom" => window::side(C::Bottom),
        _ => return Err(format!("There is no side called '{from}'.")),
    };
    let corners = w.view().corners().ok_or("There is nothing to see. Use get_result to find out why.")?;
    let open = match arguments.get("section") {
        None | Some(Json::Null) => w.cut().filter(|_| side.is_none()),
        Some(_) if !w.can_cut() => return Err("A flat design has no inside.".into()),
        Some(s) => Some(cut(s, corners)?),
    };
    let image = w.view().picture_from(side, open, PICTURE)?;
    let png = image.to_png().map_err(|e| e.to_string())?;
    let mut about = format!("{}, seen from: {from}.", w.doc().name());
    if let Some(c) = open {
        about += &format!(" Cut open across {} at {} mm.", ["x", "y", "z"][c.axis], ui::shown(c.at));
    }
    if w.is_running() || !w.is_up_to_date() {
        about += " The code has changed since this was made.";
    }
    let image = object(vec![("type", text("image")), ("data", text(&ai::base64(&png))), ("mimeType", text("image/png"))]);
    Ok(vec![said(&about), image])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_made_harmless() {
        assert_eq!(clean("claude-ai"), "claude-ai");
        assert_eq!(clean("  \u{202e}Evil”\n\nAllow? "), "EvilAllow");
        assert_eq!(clean("\u{200b}\t"), "An assistant");
        assert_eq!(clean(&"x".repeat(500)).len(), 40);
    }

    #[test]
    fn long_designs_come_in_parts() {
        let code = "a\nbb\nccc\ndddd";
        assert_eq!(part(code, 1, usize::MAX, 100), ("a\nbb\nccc\ndddd\n".into(), 4));
        assert_eq!(part(code, 2, 3, 100), ("bb\nccc\n".into(), 3));
        assert_eq!(part(code, 1, 4, 5), ("a\nbb\n".into(), 2));
        // Not in the middle of a letter.
        assert_eq!(part("äöü", 1, 1, 3), ("ä\n".into(), 1));
        assert_eq!(part("", 1, 1, 3), (String::new(), 0));
    }

    #[test]
    fn sections_stay_inside() {
        let corners = [[0.0, -2.0, 1.0], [4.0, 6.0, 2.0]];
        let c = |j: &str| cut(&json::parse(j.as_bytes()).unwrap(), corners);
        assert_eq!(c(r#"{"axis":"y"}"#).unwrap(), Cut { axis: 1, at: 2.0, upper: true });
        assert_eq!(c(r#"{"axis":"x","at":3,"keep":"upper"}"#).unwrap(), Cut { axis: 0, at: 3.0, upper: true });
        assert!(c(r#"{"axis":"x","at":9}"#).is_err() && c(r#"{"axis":"w"}"#).is_err());
    }

    #[test]
    fn who_was_sent_away_stays_out() {
        let folder = std::env::temp_dir().join(format!("away-{}", std::process::id()));
        assert!(admit(1, "Early").unwrap_err().contains("switched"));
        let door = Door::open(folder.join("ai/link")).unwrap();
        let (mine, other) = UnixStream::pair().unwrap();
        lock(&door.streams).push((7, mine));
        with(|s| {
            s.door = Some(door);
            s.allowed.push("Claude".into());
        });
        admit(7, "Claude").unwrap();
        assert_eq!(names(), ["Claude"]);
        send_away("Claude");
        assert!(names().is_empty());
        // Its connection is over, and a new one does not help.
        assert_eq!((&other).read(&mut [0; 1]).unwrap(), 0);
        assert!(admit(8, "Claude").unwrap_err().contains("does not want"));
        // After several refusals nobody new gets to ask either.
        (0..MOST_REFUSED).for_each(|i| send_away(&format!("Pest {i}")));
        assert!(admit(9, "Unknown").is_err());
        with(std::mem::take);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn only_this_user_can_open_the_door() {
        let folder = std::env::temp_dir().join(format!("door-{}", std::process::id()));
        let path = folder.join("ai/link");
        let door = Door::open(path.clone()).unwrap();
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&path), mode(path.parent().unwrap())), (0o600, 0o700));
        // A second copy does not take it over.
        assert!(Door::open(path.clone()).is_err());
        let mut s = UnixStream::connect(&path).unwrap();
        while lock(&door.streams).len() < 1 {
            std::thread::yield_now();
        }
        drop(door);
        assert!(!path.exists() && UnixStream::connect(&path).is_err());
        assert_eq!(s.read(&mut [0; 1]).unwrap(), 0);
        // One that was left behind is no obstacle.
        drop(UnixListener::bind(&path).unwrap());
        drop(Door::open(path).unwrap());
        std::fs::remove_dir_all(folder).unwrap();
    }
}
