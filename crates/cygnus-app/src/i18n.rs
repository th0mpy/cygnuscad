//! Translations, read from the same `.po` files the original uses.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

thread_local!(static WORDS: RefCell<HashMap<String, String>> = RefCell::default());

/// Menu entries mark a letter with `&` and may end in three dots.
fn key(text: &str) -> String {
    text.replace('&', "").replace('…', "...").trim_end_matches(':').to_string()
}

fn unquoted(line: &str) -> String {
    let inner = line.trim().strip_prefix('"').and_then(|l| l.strip_suffix('"')).unwrap_or("");
    let mut out = String::new();
    let mut chars = inner.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(c) => out.push(c),
                None => {}
            },
            c => out.push(c),
        }
    }
    out
}

fn parse(text: &str) -> HashMap<String, String> {
    let mut words = HashMap::new();
    let (mut id, mut translation) = (String::new(), String::new());
    let mut fuzzy = false;
    // 0: something else, 1: the original, 2: the translation
    let mut part = 0;
    for line in text.lines().chain(["msgid \"\""]) {
        if let Some(rest) = line.strip_prefix("msgid ") {
            if !id.is_empty() && !translation.is_empty() && !fuzzy {
                words.insert(key(&id), translation.replace('&', "").trim_end_matches(':').to_string());
            }
            fuzzy &= part == 0;
            (id, translation, part) = (unquoted(rest), String::new(), 1);
        } else if let Some(rest) = line.strip_prefix("msgstr ").or_else(|| line.strip_prefix("msgstr[0] ")) {
            (translation, part) = (unquoted(rest), 2);
        } else if line.starts_with('"') {
            match part {
                1 => id += &unquoted(line),
                2 => translation += &unquoted(line),
                _ => {}
            }
        } else if part != 1 || !line.starts_with("msgid_plural") {
            if part == 2 {
                if !id.is_empty() && !translation.is_empty() && !fuzzy {
                    words.insert(key(&id), translation.replace('&', "").trim_end_matches(':').to_string());
                }
                id.clear();
                fuzzy = false;
            }
            fuzzy |= line.starts_with("#,") && line.contains("fuzzy");
            part = 0;
        } else {
            part = 0;
        }
    }
    words
}

/// Uses the first language there is a translation for, if it is not English.
pub fn load(folder: &Path, languages: &[String]) {
    for language in languages {
        let full = language.replace('-', "_");
        let short = full.split('_').next().unwrap_or("");
        if short == "en" {
            break;
        }
        // Chinese is named by script on a Mac.
        let full = match full.as_str() {
            l if l.starts_with("zh_Hant") => "zh_TW",
            l if l.starts_with("zh") => "zh_CN",
            l if l.starts_with("pt") => "pt_BR",
            l => l,
        };
        let text = [full, short].iter().find_map(|l| std::fs::read_to_string(folder.join(format!("{l}.po"))).ok());
        if let Some(text) = text {
            WORDS.with(|w| *w.borrow_mut() = parse(&text));
            break;
        }
    }
}

/// Clearer words for what the original says in English. The program uses the
/// old ones everywhere, as translations and settings are found by them.
const CLEARER: [(&str, &str); 34] = [
    ("3D Print", "Send to 3D Printer..."),
    ("Add new preset", "Save as a New Set..."),
    ("Always show Print Service dialog", "Always ask how to print"),
    ("Bring window to front after automatic reload", "Bring the window to the front after an automatic reload"),
    ("Check Validity", "Check for Printing Problems"),
    ("Check the parameter range for builtin modules", "Warn when a value is out of range for a built-in module"),
    ("Clear console before Preview/Render", "Clear the console before each preview or render"),
    ("Color List", "Colors"),
    ("Copy viewport distance", "Copy Camera Distance"),
    ("Copy viewport fov", "Copy Camera Field of View"),
    ("Copy viewport image", "Copy Picture of the View"),
    ("Copy viewport rotation", "Copy Camera Rotation"),
    ("Copy viewport translation", "Copy Camera Position"),
    ("Ctrl/Cmd-Mouse-wheel zooms text", "Zoom the text with ⌘ and the scroll wheel"),
    ("Dump Pictures", "Save each frame as a picture"),
    ("Enable docking helper widgets in different places", "Let panels move to other places"),
    ("Enable undocking of helper widgets to separate windows", "Let panels become windows of their own"),
    ("Enable user interface localization (requires restart of OpenSCAD)", "Use the language of this Mac (after a restart of OpenSCAD)"),
    ("Customizer", "Parameters"),
    ("Error-Log", "Problems"),
    ("Font List", "Fonts"),
    ("Hide 3D View toolbar", "Hide Tools in the 3D View"),
    ("Hide Editor toolbar", "Hide Title Bar Buttons"),
    ("Insert template", "Insert Template"),
    ("Jump to next error", "Go to Next Problem"),
    ("Library info", "Library Info"),
    ("Number Scroll Via Mouse Wheel", "Change numbers with the scroll wheel"),
    ("Remove current preset", "Delete This Set"),
    ("Show parameters of usermodule calls in trace", "Show the values given to your own modules in traces"),
    ("Toolbar Export 2D", "Usual format for flat designs"),
    ("Toolbar Export 3D", "Usual format for solids"),
    ("Viewport-Control", "Camera"),
    ("Warn when there is a parameter mismatch in user module calls", "Warn when your own modules are called with wrong parameters"),
    ("mouse centric zoom", "Zoom towards the mouse"),
];

/// What the original calls something that has a clearer name here.
pub fn original(clear: &str) -> Option<String> {
    CLEARER.iter().find(|c| c.1 == clear).map(|c| c.0.into())
}

/// The text in the user's language, or in clear English.
pub fn tr(text: &str) -> String {
    let colon = text.ends_with(':');
    WORDS.with(|w| match w.borrow().get(&key(text)) {
        Some(t) if colon => format!("{t}:"),
        Some(t) => t.clone(),
        None => {
            let clearer = CLEARER.iter().find(|c| c.0 == text.trim_end_matches(':'));
            let colon = if colon { ":" } else { "" };
            clearer.map_or_else(|| text.to_string(), |c| format!("{}{colon}", c.1))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_all_languages() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../locale");
        let mut languages = 0;
        for f in std::fs::read_dir(folder).unwrap().flatten().filter(|f| f.path().extension().is_some_and(|e| e == "po")) {
            let words = parse(&std::fs::read_to_string(f.path()).unwrap());
            assert!(words.len() > 100, "{:?}: {}", f.path(), words.len());
            languages += 1;
        }
        assert_eq!(languages, 17);
    }

    #[test]
    fn clearer_words_replace_something() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let files = std::fs::read_dir(folder).unwrap().flatten().map(|f| f.path()).filter(|f| f.is_file() && !f.ends_with("i18n.rs"));
        let program: String = files.map(|f| std::fs::read_to_string(f).unwrap()).collect();
        for (old, _) in CLEARER {
            assert!(program.contains(&format!("\"{old}\"")), "{old}");
        }
        assert_eq!(tr("Error-Log:"), "Problems:");
        assert_eq!(tr("Save"), "Save");
    }

    #[test]
    fn entries() {
        let words = parse(
            "msgid \"\"\nmsgstr \"head\\n\"\n\n#: a\nmsgid \"&New File\"\nmsgstr \"&Neue Datei\"\n\n\
             #, fuzzy\nmsgid \"old\"\nmsgstr \"alt\"\n\nmsgid \"\"\n\"two \"\n\"parts\"\nmsgstr \"zwei \"\n\"Teile\"\n",
        );
        assert_eq!(words.get("New File").map(String::as_str), Some("Neue Datei"));
        assert_eq!(words.get("two parts").map(String::as_str), Some("zwei Teile"));
        assert_eq!(words.len(), 2);
    }
}
