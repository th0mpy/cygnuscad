//! Preferences, kept as text under the names the original uses.

use objc2_foundation::{NSBundle, NSString, NSUserDefaults};

/// Everything that is not simply empty by default.
const DEFAULTS: &[(&str, &str)] = &[
    ("3dview/colorscheme", "Automatic"),
    ("3dview/showWarningsIn3dView", "true"),
    ("3dview/mouseCentricZoom", "true"),
    ("editor/fontfamily", "SF Mono"),
    ("editor/fontsize", "12"),
    ("editor/syntaxhighlight", "Automatic"),
    ("editor/ctrlmousewheelzoom", "false"),
    ("editor/indentationWidth", "4"),
    ("editor/tabWidth", "4"),
    ("editor/lineWrap", "Word"),
    ("editor/lineWrapIndentationStyle", "Indented"),
    ("editor/lineWrapIndentation", "4"),
    ("editor/showWhitespaces", "Never"),
    ("editor/autoIndent", "true"),
    ("editor/backspaceUnindents", "false"),
    ("editor/indentStyle", "Spaces"),
    ("editor/tabKeyFunction", "Indent"),
    ("editor/highlightCurrentLine", "true"),
    ("editor/enableBraceMatching", "true"),
    ("editor/enableLineNumbers", "true"),
    ("editor/enableNumberScrollWheel", "true"),
    ("editor/modifierNumberScrollWheel", "Alt"),
    ("editor/enableAutocomplete", "true"),
    ("editor/autocompleteMode", "ParsedFileMode"),
    ("editor/autoCompleteIncludeVariables", "true"),
    ("editor/autoCompleteIncludeModules", "true"),
    ("editor/autoCompleteIncludeFunctions", "true"),
    ("editor/characterThreshold", "1"),
    ("editor/stepSize", "1"),
    ("printing/printService", "NONE"),
    ("printing/enableRemotePrintServices", "false"),
    ("printing/always-show-dialog", "false"),
    ("printing/printServiceFileFormat", "asciistl"),
    ("printing/octoPrintAction", "upload"),
    ("printing/octoPrintFileFormat", "asciistl"),
    ("printing/localAppFileFormat", "asciistl"),
    ("printing/localAppParameterList", "[file]"),
    ("advanced/toolbarExport3D", "3mf"),
    ("advanced/toolbarExport2D", "dxf"),
    ("advanced/reorderWindows", "true"),
    ("advanced/undockableWindows", "false"),
    ("advanced/applicationFontFamily", ""),
    ("advanced/applicationFontSize", "13"),
    ("advanced/polysetCacheSizeMB", "512"),
    ("advanced/renderBackend3D", "Manifold"),
    ("advanced/openCSGLimit", "100000"),
    ("advanced/localization", "true"),
    ("advanced/autoReloadRaise", "false"),
    ("advanced/enableSoundNotification", "true"),
    ("advanced/timeThresholdOnRenderCompleteSound", "0"),
    ("console/full", "false"),
    ("advanced/consoleMaxLines", "5000"),
    ("advanced/consoleAutoClear", "false"),
    ("advanced/consoleFontFamily", "SF Mono"),
    ("advanced/consoleFontSize", "11"),
    ("advanced/customizerFontFamily", ""),
    ("advanced/customizerFontSize", "12"),
    ("advanced/enableHardwarnings", "false"),
    ("advanced/traceDepth", "12"),
    ("advanced/enableTraceUsermoduleParameters", "true"),
    ("advanced/enableParameterCheck", "true"),
    ("advanced/enableParameterRangeCheck", "false"),
    ("summary/camera", "false"),
    ("summary/measurementArea", "false"),
    ("summary/boundingBox", "false"),
    ("assistant/enabled", "false"),
    ("update/automatic", "false"),
    ("update/snapshots", "false"),
    ("launcher/showOnStartup", "true"),
    ("design/autoReload", "true"),
    ("design/live", "true"),
    ("view/showEdges", "false"),
    ("view/showAxes", "false"),
    ("view/showGrid", "true"),
    ("view/showCrosshairs", "false"),
    ("view/showScaleProportional", "false"),
    ("view/orthogonalProjection", "false"),
    ("view/hideEditorToolbar", "false"),
    ("view/hide3DViewToolbar", "false"),
    ("panel/groups", ""),
    ("panel/shares", ""),
    ("panel/Editor", "left"),
    ("panel/Console", "-bottom"),
    ("panel/Error-Log", "-bottom"),
    ("panel/Animate", "-right"),
    ("panel/Viewport-Control", "-right"),
    ("panel/Customizer", "-right"),
    ("panel/Font List", "-right"),
    ("panel/Color List", "-right"),
    ("panel/AI Chat", "-right"),
    ("customizer/autoPreview", "true"),
    ("customizer/autoOpen", "true"),
    ("customizer/details", "0"),
    ("fontList/filter-type", "fixed"),
    ("colorList/filter-type", "fixed"),
    ("colorList/enable-web-colors", "true"),
    ("colorList/enable-xkcd-colors", "false"),
    ("colorList/sort-type", "by_color_warmth"),
    ("colorList/sort-ascending", "true"),
    ("input/enableDriverHIDAPI", "false"),
    ("input/enableDriverQGAMEPAD", "false"),
    ("input/translationX", "+1"),
    ("input/translationY", "-2"),
    ("input/translationZ", "-3"),
    ("input/translationXVPRel", "None"),
    ("input/translationYVPRel", "None"),
    ("input/translationZVPRel", "None"),
    ("input/rotateX", "+4"),
    ("input/rotateY", "-5"),
    ("input/rotateZ", "-6"),
    ("input/rotateXVPRel", "None"),
    ("input/rotateYVPRel", "None"),
    ("input/rotateZVPRel", "None"),
    ("input/zoom", "None"),
    ("input/zoom2", "None"),
    ("input/translationGain", "1"),
    ("input/translationVPRelGain", "1"),
    ("input/rotateGain", "1"),
    ("input/rotateVPRelGain", "1"),
    ("input/zoomGain", "1"),
    ("input/axisDeadzone0", "0.1"),
    ("input/axisDeadzone1", "0.1"),
    ("input/axisDeadzone2", "0.1"),
    ("input/axisDeadzone3", "0.1"),
    ("input/axisDeadzone4", "0.1"),
    ("input/axisDeadzone5", "0.1"),
    ("input/axisDeadzone6", "0.1"),
    ("input/axisDeadzone7", "0.1"),
    ("input/axisDeadzone8", "0.1"),
    ("inputMouse/preset", "1"),
    ("export-stl/kind", "binstl"),
    ("export-3mf/always-show-dialog", "true"),
    ("export-3mf/color-mode", "model"),
    ("export-3mf/unit", "millimeter"),
    ("export-3mf/color", "#f9d72c"),
    ("export-3mf/material-type", "basematerial"),
    ("export-3mf/decimal-precision", "6"),
    ("export-3mf/add-meta-data", "true"),
    ("export-pdf/always-show-dialog", "true"),
    ("export-pdf/paper-size", "a4"),
    ("export-pdf/orientation", "portrait"),
    ("export-pdf/show-filename", "false"),
    ("export-pdf/show-scale", "true"),
    ("export-pdf/show-scale-message", "true"),
    ("export-pdf/show-grid", "false"),
    ("export-pdf/grid-size", "10"),
    ("export-pdf/add-meta-data", "true"),
    ("export-pdf/fill", "false"),
    ("export-pdf/fill-color", "black"),
    ("export-pdf/stroke", "true"),
    ("export-pdf/stroke-color", "black"),
    ("export-pdf/stroke-width", "0.35"),
    ("export-svg/always-show-dialog", "true"),
    ("export-svg/fill", "false"),
    ("export-svg/fill-color", "white"),
    ("export-svg/stroke", "true"),
    ("export-svg/stroke-color", "black"),
    ("export-svg/stroke-width", "0.35"),
];

/// What the program is known as to the system, and what it was before it had its own name.
const OWN: &str = "app.cygnuscad.CygnusCAD";
const BEFORE: &str = "org.openscad.OpenSCAD.rust";

/// Takes over the settings from before the program had its own name, once.
pub fn take_over() {
    const DONE: &str = "settings/takenOver";
    if NSBundle::mainBundle().bundleIdentifier().is_none_or(|i| i.to_string() != OWN) || flag(DONE) {
        return;
    }
    let store = NSUserDefaults::standardUserDefaults();
    let now = store.persistentDomainForName(&NSString::from_str(OWN));
    if let Some(old) = store.persistentDomainForName(&NSString::from_str(BEFORE)) {
        for key in old.allKeys().iter() {
            if now.as_ref().is_some_and(|n| n.objectForKey(&key).is_some()) {
                continue;
            }
            // SAFETY: the value comes from stored settings, so it can be stored.
            unsafe { store.setObject_forKey(old.objectForKey(&key).as_deref(), &key) };
        }
    }
    set_flag(DONE, true);
}

pub fn default(key: &str) -> &'static str {
    DEFAULTS.iter().find(|d| d.0 == key).map_or("", |d| d.1)
}

pub fn text(key: &str) -> String {
    let store = NSUserDefaults::standardUserDefaults();
    store.stringForKey(&NSString::from_str(key)).map_or_else(|| default(key).into(), |s| s.to_string())
}

pub fn flag(key: &str) -> bool {
    text(key) == "true"
}

/// The default if what is stored is not a number.
pub fn number(key: &str) -> f64 {
    text(key).trim().parse().unwrap_or_else(|_| default(key).parse().unwrap_or(0.0))
}

pub fn set(key: &str, value: &str) {
    let store = NSUserDefaults::standardUserDefaults();
    // SAFETY: text is among the types that can be stored.
    unsafe { store.setObject_forKey(Some(&NSString::from_str(value)), &NSString::from_str(key)) };
}

pub fn set_flag(key: &str, on: bool) {
    set(key, if on { "true" } else { "false" });
}

pub fn remove(key: &str) {
    NSUserDefaults::standardUserDefaults().removeObjectForKey(&NSString::from_str(key));
}

/// Lists are kept with one entry on each line.
pub fn list(key: &str) -> Vec<String> {
    text(key).lines().filter(|l| !l.is_empty()).map(String::from).collect()
}

/// The names of all settings of an exporter, such as `export-svg/fill`.
pub fn keys(prefix: &str) -> Vec<String> {
    const TEXTS: [&str; 9] =
        ["title", "author", "subject", "keywords", "designer", "description", "copyright", "license-terms", "rating"];
    let known = DEFAULTS.iter().map(|d| d.0.to_string()).filter(|k| k.starts_with(prefix));
    known.chain(TEXTS.iter().map(|t| format!("{prefix}/meta-data-{t}"))).collect()
}

/// Those that say something, with their values.
pub fn section(prefix: &str) -> std::collections::HashMap<String, String> {
    keys(prefix).into_iter().map(|k| (k.clone(), text(&k))).filter(|(_, v)| !v.is_empty()).collect()
}
