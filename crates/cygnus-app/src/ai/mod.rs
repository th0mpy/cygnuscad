//! Talks to a language model on a server that understands the format of OpenAI,
//! such as Ollama on the same computer. The profiles are in the same file as
//! those of the original.

use crate::print::{Call, Stream};
use crate::resources;
use cygnus_core::json::{self, Json};
pub use cygnus_core::json::{object, string, text};
use std::sync::{Arc, Mutex};

const PROMPT: &str = include_str!("prompt.txt");
const REFERENCE: &str = include_str!("reference.txt");
const INTERACTIVE: &str = include_str!("interactive.txt");
const AUTONOMOUS: &str = include_str!("autonomous.txt");
const TOOLS: &str = include_str!("tools.json");
/// What new profiles tell the model.
pub const DEFAULT: &str = include_str!("default.txt");
pub const FIRST_PROMPT: &str = "Create a sphere with radius 10 and detail level $fn=50.";
pub const FIRST_PROFILE: &str = "Ollama Local";

/// Parameters that are for the program and not for the server.
const OWN: [&str; 7] = [
    "system_prompt", "default_prompt", "context_limit", "payload_limit", "auto_attach_viewport", "max_auto_turns", "tools",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub kind: String,
    pub base64: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub arguments: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Message {
    pub role: String,
    pub content: String,
    /// Which call this answers.
    pub answers: String,
    pub calls: Vec<ToolCall>,
    pub pictures: Vec<Picture>,
}

impl Message {
    pub fn new(role: &str, content: &str) -> Message {
        Message { role: role.into(), content: content.into(), ..Message::default() }
    }
}

pub fn number(v: i64) -> Json {
    Json::Number(v as f64, v.to_string())
}

fn field(j: &Json, key: &str) -> String {
    string(j.get(key)).unwrap_or_default()
}

/// Changes a field or adds it.
pub fn put(j: &mut Json, key: &str, value: Json) {
    if !matches!(j, Json::Object(_)) {
        *j = Json::Object(Vec::new());
    }
    if let Json::Object(o) = j {
        match o.iter_mut().find(|(k, _)| **k == *key.as_bytes()) {
            Some(e) => e.1 = value,
            None => o.push((key.as_bytes().into(), value)),
        }
    }
}

pub fn remove(j: &mut Json, key: &str) {
    if let Json::Object(o) = j {
        o.retain(|(k, _)| **k != *key.as_bytes());
    }
}

fn items(j: Option<&Json>) -> &[Json] {
    match j {
        Some(Json::Array(a)) => a,
        _ => &[],
    }
}

fn to_text(j: &Json, indent: usize) -> Vec<u8> {
    let mut out = Vec::new();
    j.write(&mut out, indent);
    out
}

// Profiles

fn settings_path() -> String {
    format!("{}/ai_settings.json", resources::user_folder())
}

fn new_params(model: &str) -> Json {
    object(vec![
        ("model", text(model)),
        ("temperature", Json::Number(0.7, "0.7".into())),
        ("max_tokens", number(2048)),
        ("system_prompt", text(DEFAULT)),
        ("default_prompt", text(FIRST_PROMPT)),
        ("context_limit", number(10)),
        ("payload_limit", number(50000)),
        ("auto_attach_viewport", Json::Bool(false)),
        ("max_auto_turns", number(5)),
    ])
}

pub fn new_profile(endpoint: &str, model: &str) -> Json {
    object(vec![("endpoint", text(endpoint)), ("apiKey", text("")), ("params", new_params(model))])
}

fn first_settings() -> Json {
    let profile = new_profile("http://localhost:11434/v1", "deepseek-coder");
    object(vec![("activeProfile", text(FIRST_PROFILE)), ("profiles", object(vec![(FIRST_PROFILE, profile)]))])
}

/// All profiles. There is always one.
pub fn load() -> Json {
    let stored = std::fs::read(settings_path()).ok().and_then(|t| json::parse(&t).ok());
    stored.filter(|j| !names(j).is_empty()).unwrap_or_else(first_settings)
}

/// Only the user can read the file, as it has the keys in it.
pub fn save(settings: &Json) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    std::fs::create_dir_all(resources::user_folder())?;
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(settings_path())?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(&to_text(settings, 4))
}

pub fn names(settings: &Json) -> Vec<String> {
    match settings.get("profiles") {
        Some(Json::Object(o)) => o.iter().map(|(k, _)| String::from_utf8_lossy(k).into_owned()).collect(),
        _ => Vec::new(),
    }
}

/// The name of the profile in use.
pub fn active(settings: &Json) -> String {
    let names = names(settings);
    let name = field(settings, "activeProfile");
    if names.contains(&name) { name } else { names.first().cloned().unwrap_or_default() }
}

pub struct Profile {
    endpoint: String,
    key: String,
    params: Json,
}

impl Profile {
    pub fn load() -> Profile {
        let settings = load();
        Profile::of(settings.get("profiles").and_then(|p| p.get(&active(&settings))).unwrap_or(&Json::Null))
    }

    fn of(j: &Json) -> Profile {
        let params = j.get("params").cloned().unwrap_or(Json::Object(Vec::new()));
        Profile { endpoint: field(j, "endpoint"), key: field(j, "apiKey"), params }
    }

    fn whole(&self, key: &str, otherwise: usize) -> usize {
        match self.params.get(key) {
            Some(Json::Number(v, _)) if *v >= 0.0 => *v as usize,
            _ => otherwise,
        }
    }

    pub fn first_prompt(&self) -> String {
        string(self.params.get("default_prompt")).filter(|p| !p.is_empty()).unwrap_or_else(|| FIRST_PROMPT.into())
    }

    pub fn payload_limit(&self) -> usize {
        self.whole("payload_limit", 50000)
    }

    pub fn attaches_view(&self) -> bool {
        self.params.get("auto_attach_viewport") == Some(&Json::Bool(true))
    }

    /// How often the model is asked for one prompt. For review it is once with tools and once after.
    pub fn turns(&self, autonomous: bool) -> usize {
        let turns = self.whole("max_auto_turns", 5).max(1);
        if autonomous { turns } else { turns.min(2) }
    }

    fn address(&self) -> Result<String, String> {
        if self.endpoint.is_empty() {
            return Err("API endpoint is empty. Please configure a valid API URL in Preferences -> AI tab.".into());
        }
        if !self.endpoint.starts_with("http://") && !self.endpoint.starts_with("https://") {
            return Err(format!("Invalid API endpoint: '{}'. Must start with 'http://' or 'https://'", self.endpoint));
        }
        if ["/chat/completions", "/generate", "/api/chat"].iter().any(|p| self.endpoint.contains(p)) {
            return Ok(self.endpoint.clone());
        }
        Ok(format!("{}/chat/completions", self.endpoint.trim_end_matches('/')))
    }

    fn body(&self, history: &[Message], autonomous: bool) -> Json {
        let mut system = string(self.params.get("system_prompt")).unwrap_or_else(|| PROMPT.into());
        system += if autonomous { AUTONOMOUS } else { INTERACTIVE };
        system += REFERENCE;
        // Only the last few questions with all that followed.
        let questions: Vec<usize> = (0..history.len()).filter(|i| history[*i].role == "user").collect();
        let limit = self.whole("context_limit", 10).max(1);
        let from = if questions.len() > limit { questions[questions.len() - limit] } else { 0 };
        let mut messages = vec![message(&Message::new("system", &system))];
        messages.extend(history[from..].iter().map(message));
        let tools = json::parse(TOOLS.as_bytes()).unwrap_or(Json::Null);
        let mut body = object(vec![
            ("model", self.params.get("model").cloned().unwrap_or(text(""))),
            ("stream", Json::Bool(true)),
            ("messages", Json::Array(messages)),
            ("tools", tools),
            ("tool_choice", text("auto")),
        ]);
        if let Json::Object(o) = &self.params {
            for (k, v) in o {
                let k = String::from_utf8_lossy(k);
                if !OWN.contains(&&*k) && !["model", "stream", "messages"].contains(&&*k) {
                    put(&mut body, &k, v.clone());
                }
            }
        }
        body
    }

    /// Asks the model. What it says arrives in `events` while it is still answering.
    pub fn ask(&self, history: &[Message], autonomous: bool, events: Arc<Mutex<Vec<Event>>>) -> Result<Stream, String> {
        let body = to_text(&self.body(history, autonomous), 0);
        let mut call = Call::new(&self.address()?);
        (call.json, call.bearer, call.seconds) = (Some(body), self.key.clone(), 1800);
        let mut answer = Answer::default();
        call.stream(move |part| {
            let new = match part {
                Ok(Some(data)) => answer.feed(data).into_iter().map(Event::Text).collect(),
                Ok(None) => {
                    let mut all: Vec<Event> = answer.feed(b"\n").into_iter().map(Event::Text).collect();
                    all.push(Event::Done(std::mem::take(&mut answer.calls)));
                    all
                }
                Err(e) => vec![Event::Failed(e)],
            };
            events.lock().unwrap_or_else(|e| e.into_inner()).extend(new);
        })
    }
}

#[derive(Debug, PartialEq)]
pub enum Event {
    Text(String),
    Done(Vec<ToolCall>),
    Failed(String),
}

fn call(c: &ToolCall) -> Json {
    let function = object(vec![("name", text(&c.name)), ("arguments", text(&c.arguments))]);
    object(vec![("id", text(&c.id)), ("type", text("function")), ("function", function)])
}

fn message(m: &Message) -> Json {
    let mut j = object(vec![("role", text(&m.role))]);
    let content = if !m.pictures.is_empty() {
        let words = (!m.content.is_empty()).then(|| object(vec![("type", text("text")), ("text", text(&m.content))]));
        let pictures = m.pictures.iter().map(|p| {
            let url = object(vec![("url", text(&format!("data:{};base64,{}", p.kind, p.base64)))]);
            object(vec![("type", text("image_url")), ("image_url", url)])
        });
        Json::Array(words.into_iter().chain(pictures).collect())
    } else if m.content.is_empty() && !m.calls.is_empty() {
        Json::Null
    } else {
        text(&m.content)
    };
    put(&mut j, "content", content);
    if m.role == "tool" {
        put(&mut j, "tool_call_id", text(&m.answers));
    }
    if !m.calls.is_empty() {
        put(&mut j, "tool_calls", Json::Array(m.calls.iter().map(call).collect()));
    }
    j
}

fn read_call(j: &Json) -> ToolCall {
    let f = j.get("function").unwrap_or(&Json::Null);
    let arguments = match f.get("arguments") {
        Some(Json::String(s)) => String::from_utf8_lossy(s).into_owned(),
        Some(other) => String::from_utf8_lossy(&to_text(other, 0)).into_owned(),
        None => String::new(),
    };
    ToolCall { id: field(j, "id"), name: field(f, "name"), arguments }
}

/// Puts together what comes in pieces.
#[derive(Default)]
struct Answer {
    rest: Vec<u8>,
    calls: Vec<ToolCall>,
}

impl Answer {
    /// The text in all lines that are complete now.
    fn feed(&mut self, data: &[u8]) -> Vec<String> {
        self.rest.extend_from_slice(data);
        let mut out = Vec::new();
        while let Some(end) = self.rest.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = self.rest.drain(..=end).collect();
            self.line(&line, &mut out);
        }
        out
    }

    fn line(&mut self, line: &[u8], out: &mut Vec<String>) {
        let line = line.strip_prefix(b"data:").unwrap_or(line).trim_ascii();
        // Comments and the mark at the end are not JSON.
        let Ok(j) = json::parse(line) else { return };
        let mut say = |j: &Json, keys: &[&str]| {
            let new: Vec<String> = keys.iter().filter_map(|k| string(j.get(k))).filter(|t| !t.is_empty()).collect();
            let any = !new.is_empty();
            out.extend(new);
            any
        };
        if let Some(delta) = items(j.get("choices")).first().and_then(|c| c.get("delta")) {
            say(delta, &["content", "reasoning_content"]);
            for c in items(delta.get("tool_calls")) {
                let at = match c.get("index") {
                    Some(Json::Number(v, _)) if (0.0..64.0).contains(v) => *v as usize,
                    _ => 0,
                };
                if self.calls.len() <= at {
                    self.calls.resize(at + 1, ToolCall::default());
                }
                let new = read_call(c);
                let old = &mut self.calls[at];
                if !new.id.is_empty() {
                    old.id = new.id;
                }
                if !new.name.is_empty() {
                    old.name = new.name;
                }
                old.arguments += &new.arguments;
            }
        } else if let Some(m) = j.get("message") {
            // Ollama has its own format too.
            say(m, &["content", "thinking"]);
            self.calls.extend(items(m.get("tool_calls")).iter().map(read_call));
        } else {
            say(&j, &["response", "thinking"]);
        }
    }
}

/// Says what may help. The numbers are those of `curl`.
pub fn explain(error: &str) -> String {
    let tip = |t: &str| format!("Error: {error}\n\nTroubleshooting Tip: {t}");
    if error.contains("(7)") {
        tip("Connection refused. Please check if your local model server (such as Ollama or LM Studio) is running and listening on the configured port.")
    } else if error.contains("(6)") {
        tip("Host unreachable. Please check your internet connection and verify that the API endpoint URL in Preferences is correct.")
    } else if error.contains("(28)") {
        tip("The request timed out. The server might be busy or offline. Please try again.")
    } else if error.starts_with("HTTP status 401") {
        tip("Unauthorized. Please check if your API Key is entered correctly in Preferences -> AI tab.")
    } else if error.starts_with("HTTP status 404") {
        tip("Not Found. Please check if the endpoint URL and model name are configured correctly in Preferences.")
    } else {
        format!("Error: {error}")
    }
}

/// The first block of code in an answer.
pub fn code_block(answer: &str) -> Option<&str> {
    let start = answer.find("```")?;
    let from = start + answer[start..].find('\n')? + 1;
    let end = from + answer[from..].find("```")?;
    Some(&answer[from..end]).filter(|c| !c.is_empty())
}

pub fn base64(data: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let bits = (0..3).fold(0u32, |b, i| b << 8 | u32::from(c.get(i).copied().unwrap_or(0)));
        for i in 0..4 {
            out.push(if i <= c.len() { SIGNS[(bits >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

// Files

/// The conversation for a file, as the original writes it.
pub fn export(history: &[Message], when: &str) -> Vec<u8> {
    let all = history.iter().map(|m| {
        let calls = Json::Array(m.calls.iter().map(call).collect());
        // There the calls are text in the text.
        let calls = if m.calls.is_empty() { Vec::new() } else { to_text(&calls, 0) };
        let mut j = object(vec![
            ("role", text(&m.role)),
            ("content", text(&m.content)),
            ("tool_call_id", text(&m.answers)),
            ("tool_calls", Json::string(&calls)),
        ]);
        if !m.pictures.is_empty() {
            let pictures = m.pictures.iter();
            let pictures = pictures.map(|p| object(vec![("mime_type", text(&p.kind)), ("base64_data", text(&p.base64))]));
            put(&mut j, "images", Json::Array(pictures.collect()));
        }
        j
    });
    let file = object(vec![
        ("version", number(1)),
        ("application", text("OpenSCAD")),
        ("exported_at", text(when)),
        ("history", Json::Array(all.collect())),
    ]);
    to_text(&file, 2)
}

/// The conversation in a file, and how many entries could not be used.
pub fn import(file: &[u8]) -> Result<(Vec<Message>, usize), String> {
    let j = json::parse(file).map_err(|e| format!("Failed to parse JSON file: {e}"))?;
    let Some(Json::Array(all)) = j.get("history") else {
        return Err("Selected file does not contain a valid chat history array.".into());
    };
    let read = |m: &Json| -> Message {
        let calls = json::parse(field(m, "tool_calls").as_bytes()).ok();
        let picture = |p: &Json| Picture {
            kind: string(p.get("mime_type")).unwrap_or_else(|| "image/png".into()),
            base64: field(p, "base64_data"),
        };
        Message {
            role: field(m, "role"),
            content: field(m, "content"),
            answers: field(m, "tool_call_id"),
            calls: items(calls.as_ref()).iter().map(read_call).collect(),
            pictures: items(m.get("images")).iter().map(picture).filter(|p| !p.base64.is_empty()).collect(),
        }
    };
    let good: Vec<Message> = all.iter().map(read).filter(|m| !m.role.is_empty()).collect();
    let bad = all.len() - good.len();
    Ok((good, bad))
}

pub fn markdown(history: &[Message]) -> String {
    let mut out = String::new();
    for m in history {
        match m.role.as_str() {
            "user" => out += &format!("**User**:\n{}\n\n", m.content),
            "assistant" => {
                if !m.content.is_empty() {
                    out += &format!("**AI**:\n{}\n\n", m.content);
                }
                m.calls.iter().for_each(|c| out += &format!("*[Executed Tool: {}]*\n\n", c.name));
            }
            _ => {}
        }
    }
    out
}

/// A line of both texts, of the old one alone, or of the new one alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change<'a> {
    Same(&'a str),
    Old(&'a str),
    New(&'a str),
}

pub fn compare<'a>(old: &'a str, new: &'a str) -> Vec<Change<'a>> {
    let (a, b): (Vec<&str>, Vec<&str>) = (old.lines().collect(), new.lines().collect());
    let front = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let back = a[front..].iter().rev().zip(b[front..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (x, y) = (&a[front..a.len() - back], &b[front..b.len() - back]);
    let mut out: Vec<Change> = a[..front].iter().map(|l| Change::Same(l)).collect();
    if x.len() * y.len() > 4_000_000 {
        out.extend(x.iter().map(|l| Change::Old(l)));
        out.extend(y.iter().map(|l| Change::New(l)));
    } else {
        // How many lines are common to what follows each pair of places.
        let width = y.len() + 1;
        let mut common = vec![0u32; (x.len() + 1) * width];
        for i in (0..x.len()).rev() {
            for j in (0..y.len()).rev() {
                common[i * width + j] = if x[i] == y[j] {
                    common[(i + 1) * width + j + 1] + 1
                } else {
                    common[(i + 1) * width + j].max(common[i * width + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < x.len() || j < y.len() {
            if i < x.len() && j < y.len() && x[i] == y[j] {
                out.push(Change::Same(x[i]));
                (i, j) = (i + 1, j + 1);
            } else if i < x.len() && (j == y.len() || common[(i + 1) * width + j] >= common[i * width + j + 1]) {
                out.push(Change::Old(x[i]));
                i += 1;
            } else {
                out.push(Change::New(y[j]));
                j += 1;
            }
        }
    }
    out.extend(a[a.len() - back..].iter().map(|l| Change::Same(l)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn puts_answers_together() {
        let mut a = Answer::default();
        let mut said = a.feed(b": hello\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"Hel");
        said.extend(a.feed(b"lo\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\" you\",\"role\":null}}]}\r\n"));
        said.extend(a.feed(br#"data: {"choices":[{"delta":{"content":null,"tool_calls":[{"index":0,"id":"c1","type":"function","function":{"name":"set_editor_code","arguments":"{\"co"}}]}}]}
data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"de\":\"cube();\"}"}}]}}]}
data: {"choices":[]}
data: [DONE]
"#));
        assert_eq!(said.concat(), "Hello you");
        let call = ToolCall { id: "c1".into(), name: "set_editor_code".into(), arguments: r#"{"code":"cube();"}"#.into() };
        assert_eq!(a.calls, [call]);
        // Ollama's own format.
        let mut a = Answer::default();
        let said = a.feed(b"{\"message\":{\"content\":\"Hi\",\"tool_calls\":[{\"function\":{\"name\":\"x\",\"arguments\":{\"a\":1}}}]}}\n");
        assert_eq!((said.concat().as_str(), a.calls[0].arguments.as_str()), ("Hi", r#"{"a":1}"#));
        assert_eq!(Answer::default().feed(b"{\"response\":\"Yes\"}\n"), ["Yes"]);
    }

    #[test]
    fn asks_for_the_right_things() {
        let mut p = Profile::of(&new_profile("http://localhost:11434/v1/", "m"));
        assert_eq!(p.address().unwrap(), "http://localhost:11434/v1/chat/completions");
        put(&mut p.params, "context_limit", number(1));
        let mut history = vec![Message::new("user", "one"), Message::new("assistant", "a"), Message::new("user", "two")];
        history[2].pictures.push(Picture { kind: "image/png".into(), base64: "AA==".into() });
        let body = p.body(&history, true);
        let messages = items(body.get("messages"));
        assert_eq!(messages.len(), 2);
        assert_eq!(items(messages[1].get("content")).len(), 2);
        assert_eq!(items(body.get("tools")).len(), 5);
        assert!(body.get("temperature").is_some() && body.get("system_prompt").is_none() && body.get("max_auto_turns").is_none());
        assert!(field(&messages[0], "content").contains("AUTONOMOUS"));
        assert_eq!((p.turns(true), p.turns(false)), (5, 2));
        p.endpoint = "ftp://x".into();
        assert!(p.address().is_err());
    }

    #[test]
    fn conversations_survive_a_file() {
        let mut a = Message::new("assistant", "");
        a.calls.push(ToolCall { id: "1".into(), name: "trigger_preview".into(), arguments: "{}".into() });
        let mut t = Message::new("tool", "Success \"quoted\"\n");
        t.answers = "1".into();
        let mut u = Message::new("user", "Look");
        u.pictures.push(Picture { kind: "image/png".into(), base64: "AA==".into() });
        let history = vec![u, a, t];
        let file = export(&history, "2026-01-01T00:00:00");
        assert_eq!(import(&file).unwrap(), (history, 0));
        assert_eq!(import(b"{\"history\":[1,{\"role\":\"user\"}]}").unwrap().1, 1);
        assert!(import(b"[]").is_err() && import(b"{").is_err());
    }

    #[test]
    fn compares_lines() {
        use Change::*;
        assert_eq!(compare("a\nb\nc", "a\nx\nc\nd"), [Same("a"), Old("b"), New("x"), Same("c"), New("d")]);
        assert_eq!(compare("", "a"), [New("a")]);
        assert_eq!(compare("a\na", "a"), [Same("a"), Old("a")]);
        assert_eq!(code_block("So:\n```openscad\ncube();\n```\nDone"), Some("cube();\n"));
        assert_eq!(code_block("no ``` end"), None);
    }

    #[test]
    fn encodes() {
        for (data, text) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foob", "Zm9vYg==")] {
            assert_eq!(base64(data.as_bytes()), text);
        }
    }
}
