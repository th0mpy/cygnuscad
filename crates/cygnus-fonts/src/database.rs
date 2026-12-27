//! The installed fonts, and which of them fits a name best.

use crate::face::Face;
use crate::pattern::Pattern;
use harfrust::font::attribute::{Attributes, Style};
use harfrust::font::{Blob, Font};
use read_fonts::types::NameId;
use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

const DEFAULT: &str = "Liberation Sans:style=Regular";

#[cfg(target_os = "macos")]
const SYSTEM: &[&str] = &["/usr/X11/lib/X11/fonts", "/System/Library/Fonts", "/Library/Fonts"];
#[cfg(not(target_os = "macos"))]
const SYSTEM: &[&str] = &["/usr/share/fonts", "/usr/local/share/fonts"];

/// Fonts that take the place of others that are not installed.
const REPLACEMENTS: &[(&str, &[&str])] = &[
    ("Liberation Sans", &["sansserif", "sans", "arial", "helvetica", "arimo", "nimbussans"]),
    ("Liberation Serif", &["serif", "times", "timesnewroman", "tinos", "nimbusroman"]),
    ("Liberation Mono", &["monospace", "mono", "courier", "couriernew", "cousine", "nimbusmonops"]),
];

/// Folders within folders, at most.
const DEPTH: usize = 8;

/// One font in a file.
struct Record {
    path: PathBuf,
    index: u32,
    /// One of the named styles of a variable font.
    instance: Option<u32>,
    /// Its first family and style as written.
    title: [String; 2],
    /// In lower case, without spaces.
    families: Vec<String>,
    /// In lower case.
    styles: Vec<String>,
    weight: f64,
    slant: f64,
    width: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NotFound {
    /// The name could not be read.
    BadName,
    NoFont,
}

#[derive(Default)]
struct Database {
    bundled: Option<PathBuf>,
    /// Filled when a font is needed for the first time.
    records: Option<Vec<Record>>,
    registered: Vec<Record>,
    faces: HashMap<String, Result<Rc<Face>, NotFound>>,
}

thread_local! {
    static DATABASE: RefCell<Database> = RefCell::default();
}

/// Names the folder of the fonts that come with OpenSCAD.
pub fn set_bundled(folder: &Path) {
    DATABASE.with(|d| d.borrow_mut().bundled = Some(folder.into()));
}

/// Adds the fonts in a file. False if there are none.
pub fn register(path: &Path) -> bool {
    let path = path.canonicalize().unwrap_or(path.into());
    DATABASE.with(|d| {
        let mut d = d.borrow_mut();
        if d.registered.iter().any(|r| r.path == path) {
            return true;
        }
        let mut found = scan(&path);
        let any = !found.is_empty();
        d.registered.append(&mut found);
        d.faces.clear();
        any
    })
}

/// The best font for a name. An empty name gives the default font.
pub fn find(name: &str) -> Result<Rc<Face>, NotFound> {
    let name = if name.trim().is_empty() { DEFAULT } else { name.trim() };
    DATABASE.with(|d| {
        let mut d = d.borrow_mut();
        if let Some(known) = d.faces.get(name) {
            return known.clone();
        }
        let found = d.search(name);
        d.faces.insert(name.into(), found.clone());
        found
    })
}

/// One of the fonts that can be used.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    pub family: String,
    pub style: String,
    pub path: PathBuf,
}

/// All fonts, or only those that have every one of some characters.
pub fn list(characters: &str) -> Vec<Entry> {
    DATABASE.with(|d| {
        let mut d = d.borrow_mut();
        d.records();
        let has = |r: &&Record| {
            characters.is_empty()
                || r.open().is_some_and(|f| characters.chars().all(|c| f.charmap().map_unicode(c).is_some()))
        };
        let all = d.records.iter().flatten().chain(&d.registered).filter(has);
        let mut out: Vec<Entry> = all
            .map(|r| Entry { family: r.title[0].clone(), style: r.title[1].clone(), path: r.path.clone() })
            // Names with a dot are not meant to be seen.
            .filter(|e| !e.family.is_empty() && !e.family.starts_with('.'))
            .collect();
        out.sort();
        out.dedup();
        out
    })
}

fn simplified(name: &str) -> String {
    name.chars().filter(|c| *c != ' ').flat_map(char::to_lowercase).collect()
}

/// The font files of a folder, followed by those in the folders within.
fn files(folder: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let entries = std::fs::read_dir(folder).into_iter().flatten().flatten();
    let mut paths: Vec<PathBuf> = entries.map(|e| e.path()).collect();
    paths.sort();
    let is_font = |p: &PathBuf| {
        let extension = p.extension().unwrap_or_default().to_ascii_lowercase();
        ["ttf", "otf", "ttc", "otc"].iter().any(|e| extension == *e)
    };
    let (fonts, others): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(is_font);
    out.extend(fonts);
    if depth < DEPTH {
        others.iter().filter(|p| p.is_dir()).for_each(|p| files(p, depth + 1, out));
    }
}

fn open(path: &Path) -> Option<Blob> {
    let file = std::fs::File::open(path).ok()?;
    // SAFETY: font files are not changed while they are in use. Many of them
    // are far too large to be read just for their names.
    let map = unsafe { memmap2::Mmap::map(&file) }.ok()?;
    let data: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(map);
    Some(data.into())
}

/// Translates from the scale of OpenType to the one used in font names.
fn weight(open_type: f64) -> f64 {
    const POINTS: &[(f64, f64)] = &[
        (100.0, 0.0),
        (200.0, 40.0),
        (300.0, 50.0),
        (350.0, 55.0),
        (380.0, 75.0),
        (400.0, 80.0),
        (500.0, 100.0),
        (600.0, 180.0),
        (700.0, 200.0),
        (800.0, 205.0),
        (900.0, 210.0),
        (1000.0, 215.0),
    ];
    let w = open_type.clamp(100.0, 1000.0);
    let i = POINTS.iter().position(|p| w <= p.0).unwrap_or(0).max(1);
    let ((x0, y0), (x1, y1)) = (POINTS[i - 1], POINTS[i]);
    y0 + (w - x0) / (x1 - x0) * (y1 - y0)
}

fn scan(path: &Path) -> Vec<Record> {
    let Some(data) = open(path) else { return Vec::new() };
    let mut out = Vec::new();
    for index in 0.. {
        let Some(font) = Font::new(data.clone(), index) else { break };
        if font.outline_glyphs().is_empty() {
            continue;
        }
        let names = font.names();
        let all = |ids: &[NameId]| -> Vec<String> {
            let names = ids.iter().filter_map(|id| names.get(*id));
            names.flat_map(|n| n.iter().collect::<Vec<_>>()).map(|n| n.name().chars().collect()).collect()
        };
        let families = [NameId::WWS_FAMILY_NAME, NameId::TYPOGRAPHIC_FAMILY_NAME, NameId::FAMILY_NAME];
        let styles = [NameId::WWS_SUBFAMILY_NAME, NameId::TYPOGRAPHIC_SUBFAMILY_NAME, NameId::SUBFAMILY_NAME];
        let family = all(&families).into_iter().next().unwrap_or_default();
        let families: Vec<String> = all(&families).iter().map(|n| simplified(n)).collect();
        let mut add = |instance: Option<u32>, styles: Vec<String>, a: Attributes| {
            let title = [family.clone(), styles.first().cloned().unwrap_or_default()];
            let styles: Vec<String> = styles.iter().map(|s| s.to_lowercase()).collect();
            // Some fonts are slanted by name only.
            let named = |names: &[&str]| styles.iter().any(|s| names.iter().any(|n| s.contains(n)));
            let slant = match a.style {
                _ if named(&["italic", "kursiv"]) => 100.0,
                _ if named(&["oblique"]) => 110.0,
                Style::Normal => 0.0,
                _ => 100.0,
            };
            out.push(Record {
                path: path.into(),
                index,
                instance,
                title,
                families: families.clone(),
                styles,
                weight: weight(a.weight.value().into()),
                slant,
                width: a.width.percentage().into(),
            });
        };
        add(None, all(&styles), font.default_attributes());
        for (i, instance) in (0..).zip(font.named_instances().iter()) {
            let attributes = Attributes::from_named_instance(&font, i);
            add(Some(i), all(&[instance.subfamily_name()]), attributes);
        }
    }
    out
}

impl Database {
    fn records(&mut self) -> &[Record] {
        let bundled = &self.bundled;
        self.records.get_or_insert_with(|| {
            let home = std::env::var_os("HOME").map(PathBuf::from);
            let mut folders: Vec<PathBuf> = SYSTEM.iter().map(PathBuf::from).collect();
            if cfg!(target_os = "macos") {
                folders.extend(home.as_ref().map(|h| h.join("Library/Fonts")));
            }
            folders.extend(bundled.clone());
            folders.extend(home.map(|h| h.join(".fonts")));
            let given = std::env::var_os("OPENSCAD_FONT_PATH").unwrap_or_default();
            folders.extend(std::env::split_paths(&given).filter(|p| !p.as_os_str().is_empty()));
            let mut paths = Vec::new();
            folders.iter().for_each(|f| files(f, 0, &mut paths));
            // Several threads, as each file has to be opened.
            let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
            let size = paths.len().div_ceil(threads).max(1);
            std::thread::scope(|s| {
                let work = |part| s.spawn(move || <[PathBuf]>::iter(part).flat_map(|p| scan(p)).collect::<Vec<_>>());
                let running: Vec<_> = paths.chunks(size).map(work).collect();
                running.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
            })
        })
    }

    fn search(&mut self, name: &str) -> Result<Rc<Face>, NotFound> {
        let pattern = Pattern::parse(name).ok_or(NotFound::BadName)?;
        // Replacements come after everything that was asked for.
        let mut families: Vec<String> = pattern.families.iter().map(|f| simplified(f)).collect();
        for i in 0..families.len() {
            let known = |r: &&(&str, &[&str])| r.1.contains(&families[i].replace('-', "").as_str());
            if let Some((replacement, _)) = REPLACEMENTS.iter().find(known) {
                families.push(simplified(replacement));
            }
        }
        families.push(simplified("Liberation Sans"));
        let styles: Vec<String> = pattern.styles.iter().map(|s| s.to_lowercase()).collect();
        let distance = |wanted: &[f64], default: f64, x: f64| {
            let wanted = if wanted.is_empty() { &[default] } else { wanted };
            wanted.iter().map(|w| (w - x).abs()).fold(f64::MAX, f64::min)
        };

        self.records();
        let all = self.records.iter().flatten().chain(&self.registered);
        let score = |r: &Record| {
            let missing = if pattern.charsets.is_empty() { 0 } else { r.missing(&pattern) };
            let family = families.iter().position(|f| r.families.contains(f)).unwrap_or(families.len());
            let style = !styles.is_empty() && !styles.iter().any(|s| r.styles.contains(s));
            let look = [
                distance(&pattern.slants, 0.0, r.slant),
                distance(&pattern.weights, 80.0, r.weight),
                distance(&pattern.widths, 100.0, r.width),
            ];
            (missing, family, style, look)
        };
        let best = all.map(|r| (score(r), r)).reduce(|a, b| if b.0 < a.0 { b } else { a });
        let (_, record) = best.ok_or(NotFound::NoFont)?;
        let font = record.open().ok_or(NotFound::NoFont)?;
        let features = pattern.features.unwrap_or_default();
        Ok(Rc::new(Face::new(font, features.split(';'))))
    }
}

impl Record {
    fn open(&self) -> Option<Font> {
        let font = Font::new(open(&self.path)?, self.index)?;
        Some(match self.instance {
            Some(i) => font.instance_builder().named_instance(i).build(),
            None => font,
        })
    }

    /// How many characters the font lacks, for the best of the wanted sets.
    fn missing(&self, pattern: &Pattern) -> usize {
        let Some(font) = self.open() else { return usize::MAX };
        let map = font.charmap();
        let count = |set: &Vec<std::ops::RangeInclusive<u32>>| {
            set.iter().cloned().flatten().filter(|c| map.map_unicode(*c).is_none()).count()
        };
        pattern.charsets.iter().map(count).min().unwrap_or(0)
    }
}
