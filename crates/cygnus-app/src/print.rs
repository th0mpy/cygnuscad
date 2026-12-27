//! Sends the design to OctoPrint, another program or a print service.

use crate::bound::{self, Names};
use crate::i18n::tr;
use crate::window::{self, Window};
use crate::{dialogs, settings, ui};
use cygnus_core::diag::Group;
use cygnus_core::format::Format;
use cygnus_core::json::{self, Json};
use std::io::{Read, Write};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

pub const FORMATS: Names = &[
    ("asciistl", "STL (ascii)"), ("binstl", "STL (binary)"), ("obj", "OBJ"), ("off", "OFF"),
    ("wrl", "WRL"), ("3mf", "3MF"), ("pov", "POV"),
];

pub const ACTIONS: Names = &[
    ("upload", "Upload only"),
    ("slice", "Upload & Slice"),
    ("select", "Upload, Slice & Select for printing"),
    ("print", "Upload, Slice & Start printing"),
];

/// Words that stand for something when another program is started.
pub const WORDS: [&str; 5] = ["[file]", "[dir]", "[extension]", "[source]", "[sourcedir]"];

const SERVICES: &str = "https://app.openscad.org/print-service.json";

/// A request to a server. Runs the `curl` of the system, which knows about
/// proxies and certificates.
#[derive(Clone, Default)]
pub struct Call {
    pub url: String,
    pub key: String,
    /// Another way to show who is asking.
    pub bearer: String,
    /// Sent as it is, so what is asked becomes a POST.
    pub json: Option<Vec<u8>>,
    /// A file to upload, and its name there.
    pub file: Option<(String, String)>,
    pub seconds: u32,
    certificates: String,
    trusting: bool,
}

impl Call {
    pub fn new(url: &str) -> Call {
        Call {
            url: url.into(),
            seconds: 30,
            certificates: settings::text("network/caCertPath"),
            trusting: settings::flag("network/tlsSkipVerify"),
            ..Call::default()
        }
    }

    /// The options for `curl`, so that the key is not seen in the list of processes.
    fn config(&self) -> Result<Vec<u8>, String> {
        let quote = |s: &str| -> Result<String, String> {
            if s.contains(['\n', '\r', '\0']) {
                return Err("The address or the name has a line break in it.".into());
            }
            Ok(s.replace('\\', "\\\\").replace('"', "\\\""))
        };
        let mut c = format!("url = \"{}\"\nmax-time = {}\nproto = \"=http,https\"\n", quote(&self.url)?, self.seconds);
        if !self.key.is_empty() {
            c += &format!("header = \"X-Api-Key: {}\"\n", quote(&self.key)?);
        }
        if !self.bearer.is_empty() {
            c += &format!("header = \"Authorization: Bearer {}\"\n", quote(&self.bearer)?);
        }
        if !self.certificates.is_empty() {
            c += &format!("cacert = \"{}\"\n", quote(&self.certificates)?);
        }
        if self.trusting {
            c += "insecure\n";
        }
        if let Some((path, name)) = &self.file {
            let form = format!("file=@\"{}\";filename=\"{}\"", quote(path)?, quote(name)?);
            c += &format!("form = \"{}\"\n", quote(&form)?);
        } else {
            c += "header = \"Content-Type: application/json\"\n";
        }
        if let Some(json) = &self.json {
            // Everything after the options would be read as options, so it is quoted too.
            c += &format!("data-raw = \"{}\"\n", quote(&String::from_utf8_lossy(json))?);
        }
        Ok(c.into_bytes())
    }

    /// The status, the place of a new thing, and the answer.
    pub fn run(&self) -> Result<(u16, String, Json), String> {
        let (status, place, answer) = self.send(&[])?;
        Ok((status, place, json::parse(&answer).unwrap_or(Json::Null)))
    }

    /// The content of a file on a server, also if it has moved.
    pub fn fetch(&self) -> Result<Vec<u8>, String> {
        self.send(&["--location", "--fail"]).map(|r| r.2)
    }

    fn send(&self, options: &[&str]) -> Result<(u16, String, Vec<u8>), String> {
        let config = self.config()?;
        let mut child = Command::new("/usr/bin/curl")
            .args(["-q", "--silent", "--show-error", "--config", "-", "--dump-header", "/dev/stderr"])
            .args(options)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        if let Some(mut i) = child.stdin.take() {
            i.write_all(&config).map_err(|e| e.to_string())?;
        }
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let head = String::from_utf8_lossy(&out.stderr).into_owned();
        if !out.status.success() {
            let why = head.lines().rfind(|l| l.starts_with("curl:")).unwrap_or("no connection");
            return Err(why.into());
        }
        let (status, place) = read_head(&head);
        Ok((status, place, out.stdout))
    }

    /// Hands over the answer piece by piece, from another thread, and then `None`.
    pub fn stream(&self, mut each: impl FnMut(Result<Option<&[u8]>, String>) + Send + 'static) -> Result<Stream, String> {
        let config = self.config()?;
        let mut child = Command::new("/usr/bin/curl")
            .args(["-q", "--silent", "--show-error", "--no-buffer", "--connect-timeout", "15"])
            // The head comes first, in front of the answer.
            .args(["--suppress-connect-headers", "--config", "-", "--dump-header", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| e.to_string())?;
        let (input, output, errors) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let child = Arc::new(Mutex::new(child));
        let stream = Stream { child: child.clone() };
        std::thread::spawn(move || {
            if let Some(mut i) = input {
                // If it ends early, it says why.
                let _ = i.write_all(&config);
            }
            let mut status = None;
            let mut start = Vec::new();
            let mut buffer = [0; 16384];
            let mut output = output;
            while let Some(n) = output.as_mut().and_then(|o| o.read(&mut buffer).ok()).filter(|n| *n > 0) {
                let mut data = &buffer[..n];
                if status.is_none() {
                    start.extend_from_slice(data);
                    // More than one if the server first says that it goes on.
                    while let Some(end) = start.windows(4).position(|w| w == b"\r\n\r\n") {
                        let head: Vec<u8> = start.drain(..end + 4).collect();
                        let s = read_head(&String::from_utf8_lossy(&head)).0;
                        if s >= 200 {
                            status = Some(s);
                            break;
                        }
                    }
                    if status.is_none() {
                        continue;
                    }
                    data = &[];
                }
                if status.is_some_and(|s| s < 300) {
                    if !start.is_empty() {
                        each(Ok(Some(&start)));
                        start.clear();
                    }
                    if !data.is_empty() {
                        each(Ok(Some(data)));
                    }
                } else {
                    start.extend_from_slice(data);
                }
            }
            let mut said = String::new();
            if let Some(mut e) = errors {
                let _ = e.read_to_string(&mut said);
            }
            let good = child.lock().unwrap_or_else(|e| e.into_inner()).wait().is_ok_and(|s| s.success());
            each(match status {
                Some(s) if s >= 300 => Err(format!("HTTP status {s}: {}", String::from_utf8_lossy(&start).trim())),
                Some(_) if good => Ok(None),
                _ => Err(said.lines().rfind(|l| l.starts_with("curl:")).unwrap_or("no connection").into()),
            });
        });
        Ok(stream)
    }

    /// Only the answer, if the status is one of these.
    fn expect(&self, good: &[u16]) -> Result<(String, Json), String> {
        let (status, place, answer) = self.run()?;
        if good.contains(&status) {
            Ok((place, answer))
        } else {
            Err(format!("The server at {} answered with status {status}.", self.url))
        }
    }
}

/// A connection that ends when this goes away.
pub struct Stream {
    child: Arc<Mutex<Child>>,
}

impl Drop for Stream {
    fn drop(&mut self) {
        // While the other thread waits for the end, there is nothing left to stop.
        if let Ok(mut c) = self.child.try_lock() {
            let _ = c.kill();
        }
    }
}

/// The last status and place in the head of an answer.
fn read_head(head: &str) -> (u16, String) {
    let status = head.lines().filter(|l| l.starts_with("HTTP/")).filter_map(|l| l.split(' ').nth(1)?.parse().ok()).next_back();
    let place = head.lines().filter_map(|l| {
        let (name, value) = l.split_once(':')?;
        name.eq_ignore_ascii_case("location").then(|| value.trim().to_string())
    });
    (status.unwrap_or(0), place.last().unwrap_or_default())
}

fn string(j: &Json, key: &str) -> String {
    match j.get(key) {
        Some(Json::String(s)) => String::from_utf8_lossy(s).into_owned(),
        Some(Json::Number(_, s)) => s.clone(),
        _ => String::new(),
    }
}

fn object(fields: &[(&str, Json)]) -> Vec<u8> {
    let mut out = Vec::new();
    Json::Object(fields.iter().map(|(k, v)| (k.as_bytes().into(), v.clone())).collect()).write(&mut out, 0);
    out
}

/// Talks to an OctoPrint server.
#[derive(Clone)]
pub struct OctoPrint {
    base: Call,
}

impl OctoPrint {
    pub fn new() -> Result<OctoPrint, String> {
        let url = settings::text("printing/octoPrintUrl").trim().trim_end_matches('/').to_string();
        if url.is_empty() {
            return Err("OctoPrint URL not configured.".into());
        }
        Ok(OctoPrint { base: Call { key: settings::text("printing/octoPrintApiKey"), ..Call::new(&url) } })
    }

    fn at(&self, place: &str) -> Call {
        Call { url: format!("{}{place}", self.base.url), ..self.base.clone() }
    }

    pub fn version(&self) -> Result<String, String> {
        let (_, v) = self.at("/version").expect(&[200])?;
        Ok(format!("API {}, Server {}", string(&v, "api"), string(&v, "server")))
    }

    /// Slicing engines and their profiles, each with key and name.
    #[allow(clippy::type_complexity)]
    pub fn slicers(&self) -> Result<Vec<([String; 2], Vec<[String; 2]>)>, String> {
        let (_, all) = self.at("/slicing").expect(&[200])?;
        let entries = |j: &Json| match j {
            Json::Object(o) => o.iter().map(|(k, v)| (String::from_utf8_lossy(k).into_owned(), v.clone())).collect(),
            _ => Vec::new(),
        };
        Ok(entries(&all)
            .into_iter()
            .map(|(key, s)| {
                let profiles = s.get("profiles").map(entries).unwrap_or_default();
                let profiles = profiles.into_iter().map(|(k, p)| [k, string(&p, "displayName")]).collect();
                ([key, string(&s, "displayName")], profiles)
            })
            .collect())
    }

    /// Asks for a key, which somebody has to allow at the printer's page.
    pub fn request_key(&self) -> Result<String, String> {
        let ask = Call {
            url: format!("{}/../plugin/appkeys/request", self.base.url),
            json: Some(object(&[("app", Json::string(crate::about::NAME.as_bytes()))])),
            key: String::new(),
            ..self.base.clone()
        };
        let (_, answer) = ask.expect(&[201])?;
        let token = string(&answer, "app_token");
        if token.is_empty() || !token.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            return Err("The server did not start the request for a key.".into());
        }
        let poll = Call { json: None, url: format!("{}/{token}", ask.url), ..ask };
        for _ in 0..120 {
            match poll.run()? {
                (200, _, a) => return Ok(string(&a, "api_key")),
                (202, ..) => std::thread::sleep(std::time::Duration::from_secs(1)),
                _ => return Err("The API key request was denied or timed out.".into()),
            }
        }
        Err("The API key request was denied or timed out.".into())
    }

    fn send(&self, path: &str, name: &str, action: &str, slicer: &str, profile: &str) -> Result<Vec<String>, String> {
        let upload = Call { file: Some((path.into(), name.into())), seconds: 180, ..self.at("/files/local") };
        let (place, _) = upload.expect(&[200, 201])?;
        let mut log = vec![format!("Uploaded successfully to {place}")];
        if action != "upload" {
            // The key only goes to the server it is for.
            let host = |u: &str| u.split('/').take(3).collect::<Vec<_>>().join("/");
            if host(&place) != host(&self.base.url) {
                return Err(format!("The server names a file at another address: {place}"));
            }
            let word = |on: bool| Json::string(if on { b"true" } else { b"false" });
            let json = object(&[
                ("command", Json::string(b"slice")),
                ("slicer", Json::string(slicer.as_bytes())),
                ("profile", Json::string(profile.as_bytes())),
                ("select", word(action != "slice")),
                ("print", word(action == "print")),
            ]);
            Call { url: place, json: Some(json), ..self.base.clone() }.expect(&[200, 202])?;
            log.push("Slice command successfully executed.".into());
        }
        Ok(log)
    }
}

/// A company that prints designs.
#[derive(Clone)]
struct Service {
    name: String,
    url: String,
    limit: u64,
}

fn services() -> Result<Vec<Service>, String> {
    let (_, all) = Call::new(SERVICES).expect(&[200])?;
    let Json::Object(all) = all else { return Ok(Vec::new()) };
    let read = |j: &Json| Service {
        name: string(j, "displayName"),
        url: string(j, "apiUrl"),
        limit: string(j, "fileSizeLimitMB").parse().unwrap_or(0),
    };
    Ok(all.iter().map(|e| read(&e.1)).filter(|s| !s.name.is_empty() && !s.url.is_empty() && s.limit > 0).collect())
}

impl Service {
    /// Uploads a file. The answer is the page to go on with.
    fn send(&self, path: &str, name: &str) -> Result<String, String> {
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        let coded = base64(&data);
        if coded.len() as u64 > self.limit << 20 {
            return Err(format!("Exported design exceeds the service upload limit of ({} MB).", self.limit));
        }
        let json = object(&[("fileName", Json::string(name.as_bytes())), ("file", Json::string(coded.as_bytes()))]);
        let (_, a) = Call { json: Some(json), seconds: 180, ..Call::new_here(&self.url) }.expect(&[200, 201])?;
        let page = a.get("data").map(|d| string(d, "cartUrl")).unwrap_or_default();
        if !page.starts_with("https://") {
            return Err("Could not get data.cartUrl field from response.".into());
        }
        Ok(page)
    }
}

impl Call {
    /// Without settings, which are only read on the main thread.
    fn new_here(url: &str) -> Call {
        Call { url: url.into(), seconds: 30, ..Call::default() }
    }
}

fn base64(data: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let v = part.iter().enumerate().fold(0u32, |v, (i, b)| v | (*b as u32) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= part.len() { SIGNS[(v >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

fn say(group: Group, text: &str) {
    if let Some(w) = window::current() {
        w.log(group, text);
    }
}

/// Asks where to print, unless that is settled, and goes ahead.
pub fn start(w: &Window) {
    let mut kind = settings::text("printing/printService");
    if kind == "NONE" || settings::flag("printing/always-show-dialog") {
        let choices = ui::column(&[
            &dialogs::print_page("PrintInitDialog.html"),
            &ui::row(&[&ui::label("File format"), &bound::choice("printing/printServiceFileFormat", FORMATS)]),
            &bound::flag("printing/always-show-dialog", "Always show dialog"),
        ]);
        let remote = settings::flag("printing/enableRemotePrintServices");
        let mut buttons = vec!["OctoPrint", "Run local Application"];
        if remote {
            buttons.push("Print Service");
        }
        buttons.push("Cancel");
        kind = match ui::dialog("3D Print", &choices, &buttons) {
            0 => "OCTOPRINT",
            1 => "LOCALSLICER",
            2 if remote => "PRINT_SERVICE",
            _ => return,
        }
        .into();
        let format = settings::text("printing/printServiceFileFormat");
        match kind.as_str() {
            "OCTOPRINT" => settings::set("printing/octoPrintFileFormat", &format),
            "LOCALSLICER" => settings::set("printing/localAppFileFormat", &format),
            _ => {}
        }
        settings::set("printing/printService", &kind);
    }
    let format = match kind.as_str() {
        "OCTOPRINT" => settings::text("printing/octoPrintFileFormat"),
        "LOCALSLICER" => settings::text("printing/localAppFileFormat"),
        _ => settings::text("printing/printServiceFileFormat"),
    };
    let format = Format::by_name(&format).unwrap_or(Format::AsciiStl);
    if kind == "LOCALSLICER" && settings::text("printing/localAppExecutable").trim().is_empty() {
        return w.log(Group::Error, "No application configured, check Preferences -> 3D Print -> Local Application");
    }
    let extension = match format {
        Format::AsciiStl | Format::BinaryStl => "stl",
        Format::Obj => "obj",
        Format::Off => "off",
        Format::Wrl => "wrl",
        Format::ThreeMf => "3mf",
        _ => "pov",
    };
    let source = w.doc().path();
    let base = w.doc().name();
    let mut folder = std::env::temp_dir();
    let wanted = settings::text("printing/localAppTempDir");
    if kind == "LOCALSLICER" && !wanted.is_empty() {
        if std::path::Path::new(&wanted).is_dir() {
            folder = wanted.into();
        } else {
            w.log(Group::Warning, &format!("Configured temporary directory does not exist: '{wanted}'"));
        }
    }
    let name = format!("{base}.{extension}");
    let free = |i: &u32| folder.join(format!("{base}.{}-{i}.{extension}", std::process::id()));
    let path = (1u32..).map(|i| free(&i)).find(|p| !p.exists()).unwrap_or_default();
    w.export_for(format, path.to_string_lossy().into_owned(), move |path| {
        say(Group::None, &format!("Exported temporary file {path}"));
        match kind.as_str() {
            "OCTOPRINT" => octoprint(path, name),
            "LOCALSLICER" => local(path, &source),
            _ => service(path, name),
        }
    });
}

fn octoprint(path: &str, name: String) {
    let server = match OctoPrint::new() {
        Ok(s) => s,
        Err(e) => return say(Group::Error, &e),
    };
    let [action, slicer, profile] =
        ["octoPrintAction", "octoPrintSlicerEngine", "octoPrintSlicerProfile"].map(|k| settings::text(&format!("printing/{k}")));
    let path = path.to_string();
    ui::background(
        move || server.send(&path, &name, &action, &slicer, &profile),
        |r| match r {
            Ok(lines) => lines.iter().for_each(|l| say(Group::None, l)),
            Err(e) => say(Group::Error, &e),
        },
    );
}

/// What to pass to another program: files to open, and arguments.
fn arguments(list: &[String], path: &str, source: &str) -> (Vec<String>, Vec<String>) {
    let folder = |p: &str| p.rsplit_once('/').map_or(String::new(), |p| p.0.into());
    let (mut files, mut others) = (Vec::new(), Vec::new());
    for a in list {
        match a.as_str() {
            "[file]" => files.push(path.to_string()),
            "[dir]" => others.push(folder(path)),
            "[extension]" => others.push(path.rsplit('.').next().unwrap_or("").into()),
            "[source]" => others.push(source.into()),
            "[sourcedir]" => others.push(folder(source)),
            _ => others.push(a.clone()),
        }
    }
    (files, others)
}

fn local(path: &str, source: &str) {
    let app = settings::text("printing/localAppExecutable");
    let (files, others) = arguments(&settings::list("printing/localAppParameterList"), path, source);
    let mut c = Command::new("/usr/bin/open");
    c.args(files).arg("-a").arg(&app);
    if !others.is_empty() {
        c.arg("--args").args(others);
    }
    ui::background(
        move || c.output().map_err(|e| e.to_string()),
        move |r| {
            let error = match r {
                Ok(o) if o.status.success() => return,
                Ok(o) => String::from_utf8_lossy(&o.stderr).trim().to_string(),
                Err(e) => e,
            };
            say(Group::Error, &format!("Could not start local application '{app}': {error}"));
        },
    );
}

fn service(path: &str, name: String) {
    let path = path.to_string();
    ui::background(services, move |r| {
        let found = match r {
            Ok(s) if s.is_empty() => return say(Group::Error, "No print service is available."),
            Ok(s) => s,
            Err(e) => return say(Group::Error, &e),
        };
        let names: Vec<String> = found.iter().map(|s| s.name.clone()).collect();
        let pick = ui::choice(&names, 0, |_| {});
        let text = ui::note("The design will be uploaded to this service.");
        ui::width(&text, 320.0);
        if ui::dialog("3D Print", &ui::column(&[&text, &pick]), &["Upload", "Cancel"]) != 0 {
            return;
        }
        let chosen = found[pick.indexOfSelectedItem().max(0) as usize].clone();
        ui::background(move || chosen.send(&path, &name), |r| match r {
            Ok(page) => {
                say(Group::None, &format!("Upload finished, opening URL {page}."));
                ui::open_url(&page);
            }
            Err(e) => {
                say(Group::Error, &e);
                ui::ask(&tr("Upload Error"), &e, &["OK"], true);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_bytes() {
        let coded = ["", "f", "fo", "foo", "foob"].map(|t| base64(t.as_bytes()));
        assert_eq!(coded, ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
    }

    #[test]
    fn reads_the_last_head() {
        let head = "HTTP/1.1 100 Continue\r\n\r\nHTTP/1.1 201 Created\r\nLocation: http://pi/api/files/a.stl\r\n";
        assert_eq!(read_head(head), (201, "http://pi/api/files/a.stl".into()));
        assert_eq!(read_head(""), (0, String::new()));
    }

    #[test]
    fn options_cannot_be_smuggled_in() {
        let call = Call { url: "http://a/\"x".into(), key: "k".into(), ..Call::default() };
        let config = String::from_utf8(call.config().unwrap()).unwrap();
        assert!(config.starts_with("url = \"http://a/\\\"x\"\n"));
        assert!(Call { key: "k\noutput = /x".into(), ..Call::default() }.config().is_err());
    }

    #[test]
    fn fills_in_words() {
        let list = ["[file]", "-x", "[dir]", "[extension]", "[sourcedir]"].map(String::from);
        let (files, others) = arguments(&list, "/tmp/a.stl", "/home/b.scad");
        assert_eq!(files, ["/tmp/a.stl"]);
        assert_eq!(others, ["-x", "/tmp", "stl", "/home"]);
    }
}
