# Interface plan

Status: agreed on 2026-12-26; phases 1 to 6 built by 2026-12-27 (see the end), except the trial with users. Pictures: open [mockup.html](mockup.html) (Today, Design, Problem, Export, Start; light and dark).

The designers named here are used as lenses: the judgements are ours, drawn from their published principles, not quotes or endorsements.

**The idea in one line:** a design is an object, a recipe and a few dials. Give the object the room, keep the recipe beside it, bring out the dials when they exist, and hide the machinery until it is needed.

## What was looked at

A separate copy of the app with fresh settings: welcome window, empty window, a design with parameters, a design with two mistakes, find bar, Error-Log, Animate, Color List, Font List, Customizer, a finished render, the 3MF export dialog, and the 3D View, Editor, Advanced, Axes, Mouse and 3D Print pages of Preferences. Menus, toolbars, shortcuts, and the remaining dialogs and pages were read in the code.

Not looked at on screen: light appearance, Viewport-Control, the AI panel, printing, the About window, very small windows, VoiceOver. No users were observed, so the ranking below is expert judgement.

## What is wrong today

| # | Seen | Severity |
|---|---|---|
| 1 | Opening a design does not frame it. Both test designs ran off the edge of the view. | High |
| 2 | Preview and Render look the same afterwards. Nothing says which one is shown, or that it is out of date. | High |
| 3 | A mistake is reported in three places (bar, Console, Error-Log) but not on its line in the editor. | High |
| 4 | Export needs a separate Render first. | High |
| 5 | Light editor, dark panels and pale yellow view are three unrelated looks in one window. The editor and view ignore the system's light or dark setting. | High |
| 6 | The 3D view draws without edge smoothing (`sample_count: 1` in `gpu.rs`), so lines and edges are jagged. | High |
| 7 | 31 small grey unlabelled buttons in two toolbars. Preview and Render appear in both; STL and DXF have permanent places whatever the design is. | High |
| 8 | A Window menu entry closes its panel when the panel is open behind another tab. The user asked to see it. | Medium |
| 9 | Panel names, close buttons, separators and status text form up to four stacked strips below the view. | Medium |
| 10 | The status line shows raw camera numbers and the version, cut off with "…". It never shows the size of the design. | Medium |
| 11 | Preferences has 12 pages, up to 11 shown, mixing daily choices with joystick trim. Icons are old pictures; Update and Network share one. | Medium |
| 12 | The scheme list has 16 names and no pictures. | Medium |
| 13 | Console, by default, opens with internals such as "Normalized CSG tree has 3 elements". | Medium |
| 14 | Main commands depend on F4–F12, which on a Mac need the fn key by default. Commenting is ⌘D rather than the usual ⌘/. | Medium |
| 15 | Welcome: an empty Recents list, examples as file names, "Open Recent" clickable with nothing to open. | Medium |
| 16 | The 3MF dialog shows six file-details fields every time, before you can save. | Low |
| 17 | Rows in the Font List vary in height and some are clipped. Sample text is cut off. | Low |
| 18 | Wording mixes styles: "Error-Log", "mouse centric zoom", "Dump Pictures", "helper widgets". | Low |

## Pass 1: Can people tell what is going on? (Don Norman)

Tests: can I see what I can do, what state I am in, and what my action did?

- **State chip** in the view, always visible: `Preview · 40 × 20 × 5 mm · 0.02 s`, `Rendered`, `Out of date`, `1 problem`. (2, 10)
- **Mistakes on their line**: a mark in the margin, an underline, the message below, and a suggested name when one is close. (3)
- **Frame the design** when it is first opened. Never move the camera after that unless asked. (1)
- **Export renders by itself** when it has to, with progress and Cancel. (4)
- **Show means show**: a panel command brings a hidden tab forward; it closes the panel only when that panel is already in front. (8)

*Result: clear, but it only added things. The window got busier.*

## Pass 2: What can go? (Dieter Rams, Jony Ive)

Tests: does each thing earn its place; does it all look made by one hand?

- **One title bar** replaces the two toolbars: code panel, file name, Search commands, Export, parameters panel. Nothing leaves the menus.
- **Four tools float over the view**: fit, measure, section*, appearance (axes, edges, scales, crosshairs, colours, perspective).
- **A view cube** replaces six direction buttons. Click a face; drag to turn.
- **No panel boxes.** The bottom area is closed until wanted.
- **One look for the whole window.** A light and a dark design that set editor, panels and view together and follow the system. Yellow marks the model and the one main button, nothing else. The 16 existing schemes and 13 editor themes stay available.
- **A better-looking object**: smooth edges, soft studio light, faint floor grid, dimmed axes. Colours chosen in code are not altered.
- **System parts throughout**: SF Pro, SF Mono, SF Symbols, the system's own title bar and materials, so it matches the Mac it runs on.

*Result: calm, but it hid things beginners and experts both need. Search and the first-run path had to become real features.*

\* Section view is new; OpenSCAD has none.

## Pass 3: The whole journey (Tony Fadell)

Tests: what happens in the first five minutes; what do people put up with because they are used to it?

| Moment | Today | Proposed |
|---|---|---|
| First start | List of file names | Pictures of recent designs, and examples named by what they teach |
| Empty file | Blank page | A quiet hint: "Type `cube(10);` or insert a shape". Goes at the first key |
| First change | Press F5 | The view follows as you pause typing |
| Slow design | Same wait, repeated | Live update turns itself off for that design, says so, offers Preview |
| Adjusting | Find the Customizer in a menu | Parameters open by themselves if the design has any |
| First mistake | Read the Console | See it on the line, accept the fix |
| Finish | Render, then pick from 12 exports | Export: formats that fit, size, "ready to print" or what is wrong |
| Finding a command | Hunt in menus | ⇧⌘P searches all commands, settings and examples |

*Result: a good path for beginners. It risked slowing down people who know the old one.*

## Pass 4: Make every mark say something (Edward Tufte)

Tests: how much of the ink is information; are things labelled where they are?

- **Size on the object**: thin dimension lines while measuring or changing a parameter, faded out afterwards.
- **Scale marks adapt** to the zoom, sit behind the model, and lose the dashed half-axes unless axes are switched on.
- **Console becomes a log of runs**: one line per run (time, size, warnings), details unfold. The full original text stays one click away and in Copy.
- **Parameters**: number beside its name, the changed ones marked, range ends shown while dragging.
- **Colours and fonts**: a compact swatch grid and a list of families with one sample each. Both open beside the cursor when typing `color(` or `font=`, as well as from the menu.
- **Schemes** are chosen from small pictures of your own design.

*Result: denser and quieter at the same time. Dimension lines had to be temporary or they became clutter themselves.*

## Pass 5: Where the passes disagreed

| Conflict | Decision |
|---|---|
| Fewer buttons (Rams) or visible choices (Norman) | Four tools with names on hover, plus searchable commands. If tests show people miss Preview, it goes back in the bar |
| Hide the console (Rams) or show what happened (Norman) | The state chip always reports. The console opens on a click |
| Live updates (Fadell) or predictable control (Norman) | Live by default, off per design when slow, one switch to turn off for good |
| Clean view (Ive) or measured view (Tufte) | Grid and size by default; axes and scale marks one click away |
| New design or OpenSCAD users' habits | Every command, menu and F-key stays. There is no classic layout: one design, done well |

Things considered and rejected: a ribbon, a chat-first window, visual blocks in place of code, custom-drawn controls, animation for its own sake.

## The window

- **Left: code.** Tabs only with more than one file. Find opens in place.
- **Middle: the model**, under everything, never boxed in.
- **Right: parameters**, only if there are any. Also holds Animate, Colours, Fonts and AI.
- **Bottom: log**, closed at first.
- Narrow windows: the right side closes first, then the code.

Measures: spacing in steps of 4; text 13 with 11 for notes; one corner size each for controls, floating tools and window; motion under 200 ms and none when Reduce Motion is on. Text contrast at least 4.5:1. The mockup colours were calculated: body text 14:1, notes 4.6:1 or better. White on the yellow is only 1.6:1, so text on yellow is always dark.

Settings go from 12 pages to 6: **General, Editor, View, Printing, Controllers** (mouse, axes, buttons), **Advanced** (features, language checks, caches, network, AI). Searchable. All settings keep their stored names.

## Order of work

Each phase ends with a usable app and all tests passing.

| Phase | What | Size | Risk |
|---|---|---|---|
| **1. Fix what misleads** | Frame on open, state chip, mistakes on their line, Export renders first, panel commands, wording, Mac shortcuts added beside the F-keys | M | Low |
| **2. One look** | Light and dark designs across the whole window, SF Symbols, edge smoothing, light, grid | M | Edge smoothing. Preview sorts surfaces per pixel, so the usual method may be slow; test first, and draw finer only while the camera rests if so |
| **3. New window** | Single title bar, floating tools, view cube, right side, log | L | Touches `window.rs`, `dock.rs`, `menus.rs`; existing panel positions must survive |
| **4. Journey** | Start window with pictures, sliders that change the code, live updates, command search, export sheet, empty-file hint | L | Live updates must never block typing |
| **5. Detail** | Settings, dimension lines, run log, colour and font pickers, scheme pictures, section view | L | Section view is new geometry work |
| **6. Prove it** | VoiceOver, keyboard only, contrast, small windows, trial with users | S | – |

Command-line pictures (`openscad -o x.png`) keep the original look: the 3,212 comparison tests depend on it. New looks apply to the app only.

## How we know it worked

Try with about five people, some new to OpenSCAD and some not:

1. A newcomer changes an example and exports it without help, within five minutes.
2. Everyone can say whether they see a preview or a render, and whether it is current.
3. Given a typing mistake, people go straight to the line.
4. Experienced users find every command they used before, by menu, F-key or search.
5. With default settings the model gets at least half of the window.

## Decisions (2026-12-26)

1. **The new design is the only one.** No classic layout to fall back to. Commands, menus and F-keys all stay.
2. **Sliders change the code**, with undo, when no saved set is chosen. Saved sets keep working as before. Built in phase 4.
3. **Section view: yes.** Built in phase 5.

## Phase 1 as built

- **Framing:** a design is framed when it is first shown, unless it sets `$vp*` itself. Each open design keeps its own camera.
- **State label**, upper left of the view: Preview, Rendered, Out of date or "of <other file>"; size, time, number of problems, and Update. "up to" stands before the size of a preview when parts are cut off, as only a rendering knows the exact size.
- **Mistakes** are written below their line, with the word underlined and "Did you mean …?" for misspelled names (click, or Edit > Use Suggestion, ⌃⌘E).
- **Export, Send to 3D Printer and Check for Printing Problems** render first when needed. Dialogs say what to do when a format does not fit.
- **Panel commands** bring a hidden panel to the front; only the front one is closed.
- **Shortcuts:** ⌘↩ preview, ⇧⌘↩ render, ⌘P print, ⌥⌘R reload, ⌥⌘1 and ⌥⌘2 view modes, ⌘/ comment. F4, F5, F6, F8, F9 and F12 are kept.
- **Wording:** `CLEARER` in `i18n.rs`. Translations and stored settings are still found by the original words.
- **Welcome screen** closes when a design is opened from outside.

Left for phase 3: the camera numbers and the version below the view.

## Phase 2 as built

- **Automatic** is the new default for the view and the editor: one light and one dark design that follow the system, also while the program runs. They are in `look.rs`, with the shared colours, corners and symbols. The 16 schemes and 13 editor themes are still listed, and keep their original light. Stored choices still apply.
- **Contrast** of all editor colours, and of the text in panels, is at least 4.5:1. A test checks it.
- **Yellow** is for the model and the Update button. Warnings are orange.
- **System parts:** SF Symbols in the toolbars, tabs and Preferences, SF Mono in the editor and the console, the title bar on the same surface as the panels.
- **Object:** studio light and a floor grid that fades out (replaced by the stage, see the end). Axes and scale marks start switched off. The small compass stays while the stage or the axes are shown.
- **Smooth edges** are drawn at twice the size and scaled down. Measured with 1800 × 1400 pixels: 11 to 22 ms without, 27 to 41 ms with them. So a design that is slow to draw gets them 0.12 s after the camera rests, others always.
- **Command line:** pictures are the same as before. Light, grid and smooth edges are switched off there.

Left for phase 3: the symbols for the six sides, which the view cube replaces.

## Phase 3 as built

- **Title bar:** the system's own, with a button for the code, the name of the file ("Edited" below it), a yellow Export and a button for the right side. Both toolbars are gone; every command is still in the menus. Export lists the formats that fit the design, with the usual ones from Preferences > Advanced first, and renders when needed.
- **Four tools** became three until the section view exists (phase 5): fit, measure, appearance (grid, axes, scale marks, edges, crosshairs, perspective, color scheme). Measuring renders first when needed, says what to click, and stops with Esc.
- **View cube**, upper right: click a side, drag to turn, with the three axes on it. Turning to a side takes 0.18 s, or no time with Reduce Motion. The compass is drawn only while the cube is hidden, and in exported pictures.
- **State label** stays upper left, as the tools need the lower edge. It has a menu (preview, render, thrown together), progress with Cancel, "Exported …" after an export, and a button for the console.
- **Right side:** opens by itself when the design has parameters and closes again when it has none. Closed by hand, it stays closed. Animate and Camera are there now, too.
- **Console** starts closed. It opens by itself only for errors that are not about the text of the design, such as a failed export.
- **Narrow windows:** with less than 360 points for the view the right side closes, then the code. They come back with the room. The side asked for last stays.
- **Older settings:** places, sizes and order of panels that were changed by hand are kept. "Hide Editor toolbar" and "Hide 3D View toolbar" now hide the buttons in the title bar and the tools in the view.
- **Moving the code:** it has no heading when it is alone on its side; right-click its button in the title bar.
- **Gone from below the view:** the camera numbers (Window > Camera) and the version (About).

Left for phase 4: Search commands in the title bar, and a sheet in place of the menu of Export.

## Phase 4 as built

- **Sliders change the code.** Without a parameter set in use, every control of the panel rewrites the value in the text, as one step for Undo however long the drag. With a set in use the set changes and the code stays, as in the original.
- **Live updates** are on while typing and while a control moves (Design > Update While Typing). A design that takes longer than 2 seconds pauses them by itself: the state label says so and offers Update. Mistakes that may only be half a line show after a second.
- **An empty design** offers four shapes to begin with instead of a blank view.
- **Search Commands** (⇧⌘P or the magnifier): commands with their keys, settings, recent files and examples. The original names are found, too.
- **Export** opens a sheet: a card for each format that fits, a word on what it is for, whether the body is closed ("solid, ready to print"), options that unfold. 3MF comes first until another one is used.
- **Start window**: New Design, Open, recent designs with a picture of each, eight lessons, all examples, and room to drop a file. The pictures are kept in ~/Library/Caches.

## Phase 5 as built

- **Section view**, the fourth tool: X, Y or Z, a slider in millimetres, the other half with one click, Esc to close. Cut surfaces are orange. It is only a way to look: exports and measurements are of the whole design.
- **Size on the design**: thin lines with the length of each side while measuring and for two seconds after a parameter changed. "≤" says that a preview only knows the outer limits.
- **Scale marks** follow the zoom in steps of 1, 2 and 5, lie behind the design, and need no axes. The dashed halves belong to the axes alone. They are off at first; pictures from the command line are as before.
- **Parameters**: the number stands beside the name with the slider below. A dot marks what differs from the saved design (or from the design, for a set); a click on it goes back. The ends of the range show while the slider moves.
- **Console**: one line per run with size, time, warnings and errors. A click unfolds all that was said. The last run shows its echoes, warnings and errors without a click. Runs of one drag are one line ("×12"). Full Text is the original's console; Copy All always copies that.
- **Colours** are a grid, sorted by hue at first. **Fonts** are listed by family with one sample; the style is chosen below. Both open beside the caret after `color(` and `font=`, narrow down while typing, and take arrow keys and Tab.
- **Colour schemes** are shown on the own design, in Settings > View and in the menu of the view.
- **Settings** have six pages instead of twelve and a search field. The names of stored settings are the same.

## Phase 6 as built

- **VoiceOver:** the controls of the window and of all six settings pages have a name; a walk through every one of them found none without. The 3D view reads out the state, the size and how to steer it. The result of a run that was asked for is announced, a live update is not.
- **Keyboard only:** in the 3D view the arrow keys turn the design, with shift they move it, + and - zoom, and Tab goes on to the next control. A frame shows that the view has the keyboard if a key brought it there. Return opens a row of a list. In the code Tab indents, so Window > Next Window (Cmd-K) and Jump To (Cmd-J) lead out of it. Buttons take part in Tab once Keyboard navigation is on in System Settings, as in every Mac app.
- **Contrast:** a test holds text of the editor, panels, buttons and view cube to at least 4.5 to 1, light and dark. With Increase Contrast on, the lesser text becomes as strong as the rest.
- **Small windows:** the slider of the section view gets shorter, and the view cube hides while the view is less than 190 points high.
- **Settings search** names the group too, as several settings are called "Font", and marks the one it leads to. Return goes to the first one found.

Still open: the trial with about five people, listening to it with VoiceOver switched on, the frame around the view and Increase Contrast on a screen.

# Round two: last changes before the new name (2026-12-27)

Status: all 14 built (2026-12-27), see "As built" at the end. Same method as before: five lenses, used on the finished app with fresh settings. Looked at on screen: start window, a lesson with parameters, moving a slider, export sheet, search, three open files, a design with mistakes, a design of 1.5 seconds (a dragon with 23 parameters), section view, measuring menu, an empty design, General settings, About, dark and light. Not looked at: the other settings pages, printing, narrow windows (tried in phase 6), VoiceOver. No users were observed.

**In one line:** the view is right. What is left is the parameters panel, a few moments where the window says something untrue, and one real danger.

## What the lenses found

- **Norman** (is it true, is it safe?): saving a lesson overwrites the copy inside the program. A section stays on when another design comes to the front. After a change of tabs the old model stands beside the new code until the new one is ready.
- **Rams and Ive** (does it earn its place?): six controls stand above the first parameter, most of them for saved sets that few designs have. Every number has a stepper that is always drawn. About looks like a web page of another program.
- **Fadell** (the first minutes): an empty design starts with "WARNING: No top level objects". Search opens with "About" on top. The third open file is cut off.
- **Tufte** (does each mark inform?): number fields begin at a different place in every row, so values cannot be compared down a column. A color is three numbers and no color. The dragon fills less than half of the view's height after Fit.

## Recommended, in this order

### A. Must be done before the name and the certificate

| # | Change | Why | Size |
|---|---|---|---|
| 1 | **A lesson opens as a copy.** Save asks for a place. Nothing is ever written into the program | Tried: Command-S changed the built-in example without a word and made the program's signature invalid. With a certificate, macOS may then refuse to open it | S |
| 2 | **New About window**, drawn by the system: icon, name, version, one sentence on where it comes from, License and Credits | It is white in dark mode, asks for donations to another project, and credits parts this program does not use (Qt, CGAL). Do it together with the name | S |

### B. The parameters panel

| # | Change | Why | Size |
|---|---|---|---|
| 3 | **One column for names, one for values.** Names on the left, values lined up on the right, sliders across both | Makes 23 parameters readable at a glance | M |
| 4 | **Nothing above the first parameter** but the title and one menu. The menu has the saved sets, the details and automatic preview. The set in use shows as a line once there is one | Six controls become one | S |
| 5 | **Color wells** for lists of 3 or 4 numbers from 0 to 1 whose name contains "color" or "colour" | Click and pick, as in every Mac app. The code keeps its numbers | M |
| 6 | **Steppers show only on the row under the pointer or with the keyboard** | Removes about 35 small marks from the dragon | S |
| 7 | **Changing a parameter marks its line in the code** for a moment | Shows that the dials and the recipe are one thing, which is the idea of the program | S |

### C. Moments that mislead

| # | Change | Why | Size |
|---|---|---|---|
| 8 | **Each open design keeps its last model** and shows it at once. A model that is not up to date is drawn paler | Changing tabs is instant and never shows the wrong object | M |
| 9 | **Section view belongs to its design** and is off in others | | S |
| 10 | **No warning for an empty design** | It is a beginning, not a mistake. Command line unchanged | S |
| 11 | **File tabs get narrower, then scroll**, and the one in front is always whole | The third is cut off today, with its close button | S |

### D. Polish

| # | Change | Why | Size |
|---|---|---|---|
| 12 | **Fit frames what is seen**, not a ball around the whole design | The object gets the room | S |
| 13 | **Search starts with what was used last**, then the usual ones (Export, Render, Measure, Section) | | S |
| 14 | **A wider code column at first** (about 380 points instead of 350), and wrapping that keeps the indent | Half of the lines in the lesson break today | S |

## Looked at and left alone

- The four tools, the view cube, the state label, the export sheet, mistakes on their line, light and dark: they work, and more would make them worse.
- Names on the four tools: they appear on hover. The trial with users should decide.
- A tour for new users: the lessons do this better.

## What I would do

A and B first, then C, then D. A is needed for the certificate, B is where people spend their time. All of it leaves files, commands and stored settings as they are.

## As built

- **Lessons** (1): the title says "Example", then "Copy of an example, not saved". Save opens in Documents and also copies the files the lesson reads. Two more guards: nothing is written inside a program, and the save panel refuses such folders.
- **About** (2): the name is one constant in `about.rs` and one variable in `bundle.sh`. `tools/credits.py` writes the credits from what is really built in. License and Credits are plain texts in `resources/`.
- **Parameters** (3 to 7): as planned. Names are shown as words (`wallHeight` as "wall height"); the code keeps them. Lists of more than three numbers get a line of their own.
- **The view belongs to the design in front** (8, 9): each design keeps its model, camera, section and results (`shown.rs`). So the label "of another.scad" is gone. The engine still has only the last rendering, so an export after a change of tabs renders again if it has to. While somebody types, the model turns paler only after a second, as half a word is no design.
- **Empty design** (10): no warning in the app, and the label says "Empty design".
- **Tabs** (11): the others shrink to a few letters, then the row scrolls to the one in front.
- **Fit** (12): `fit.rs` in the renderer. It leaves out what is taken away, so a preview can still show a little air where shapes cut each other. The command line keeps the original's framing.
- **Search** (13): the last five, then Export, Render, Measure, Section. "Export" opens the sheet with all formats.
- **Code** (14): 380 points, unless a width is stored already. Wrapped lines go on one step further in than their line ("Indented" in Settings, which "Same" and "Fixed" still replace).

# The stage (2026-12-27)

Asked for: a stage with edges, a little larger than the design, that follows it, and panels that let it shine through.

- **Stage** (`stage.rs` in the renderer): a plate with round corners, a thin side and a soft shadow, in place of the endless grid. It has a tenth of the size of the design as room on each side, rounded up to the next line. It lies under the lowest point of the design, not always at zero. From below one looks through it. View > Show Stage switches it off; the stored setting is still `view/showGrid`.
- **It follows** what is really seen, without shapes that are only taken away. A change of size takes 0.18 s, or no time with Reduce Motion. While a slider moves, the edges stay on lines, so it does not tremble. An empty design has one of 40 mm.
- **Behind the panels:** the picture fills the whole window, also under the title bar. The camera still aims at the free part in the middle, so fitting, measuring and exported pictures are as before (`Extras::around`).
- **Glass** (`look::glass`): panels hide 84 % of what is behind them. The blur of the system was tried, but nothing of the stage could be recognised through it. The colours of text were changed a little, so that all have a contrast of 4.5:1 even in front of black or white; the test checks that. Panels are solid with Reduce Transparency or Increase Contrast, in windows of their own, and with an editor theme other than Automatic only the code is.
- **Command line:** pictures are the same as before.
