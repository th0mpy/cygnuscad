# Cygnus CAD: how OpenSCAD was rewritten in Rust

Goal: every OpenSCAD feature, rewritten in Rust, with the user interface, the
language and the library behaviour largely unchanged.

Reference source: `openscad-master` as downloaded from GitHub (about 90,000
lines of C++ excluding vendored code). The port is a derivative work, so it
is under GPL-3.0-or-later (see `LICENSE`), which the original's GPL-2.0-or-later allows (see `COPYING`).

## How we know it is right

The original's own regression suite is the specification. Its inputs are in
`tests/data` and its expected outputs in `tests/regression`. There is no
OpenSCAD binary on the development machine, so those files are the only oracle.

A feature is marked done here only when the matching suites pass. Tests that do
not pass are listed, never skipped silently.

## Feature inventory

Status: `todo`, `wip`, `done`.

### Language (milestone 1)

| Area | Status |
| --- | --- |
| Lexer: include/use, numbers, strings, Unicode identifiers | done |
| Parser and AST printing | done |
| Values, number formatting, ranges, objects, function literals | done |
| Scoping, `$` variables, modules, functions, tail calls | done |
| Messages: warnings, traces, repeat suppression, `--hardwarnings` | done |
| Builtin functions: maths, string, list, type tests, `rands`, `lookup`, `search`, `object`, `has_key`, `version`, `parent_module` | done |
| `import()` of JSON data | done |
| `dxf_dim`, `dxf_cross` | done |
| `textmetrics`, `fontmetrics` | done |
| Builtin modules building the node tree, `.csg` output | done |
| Customizer comments, parameter sets, `param` export | done |
| Command line options | done; `--backend=cgal` see below |

Run the suites with `cargo build --release && ./target/release/regress --diff`.
The runner takes its tests from the original's `tests/CMakeLists.txt`.

It runs both the text and the image suites. Images are compared as in the
original: blocks of 3 x 3 pixels count only if all nine differ in the same
direction. PDF files are drawn with macOS and compared as images. Last full run:
3206 of 3216 tests pass. Not counted are 72 tests the original has turned off (among
them `example023`, which needs the MCAD library) and 49 failures of designs it lists
as its own bugs.

The 10 failures:

- `export-pdf*` (4): the original leaves outlines open, which shows as a notch in the
  corner where they start. The port closes them, on purpose.
- `issue6607` (2): the expected image lacks a small piece of a wall, a flaw of the
  original's preview. The port draws the wall.
- `minkowski-cubes-touch-edge` and `minkowski-polyhedrons-touch-edge` (2): CGAL cannot
  handle these shapes, and a warning or an empty image is expected. The port computes
  them.
- `render-preserve-colors` and `linear_extrude_invisible-tests` with edges shown (2):
  CGAL splits some faces into other triangles.

Not run: `remesh-*`.

`--backend=cgal` does not bring CGAL itself: Manifold still computes the shapes. What
the user sees follows the original's CGAL: results have no colors, faces made by a
cut are marked, vertices are put on its grid, open meshes are refused instead of
mended, and `--summary` counts as for a Nef polyhedron. Exact arithmetic is missing.

The speed of the evaluator, and what could be done next, is in [SPEED_PLAN.md](SPEED_PLAN.md).

### Geometry (milestones 2 and 3)

| Area | Status |
| --- | --- |
| 3D primitives: cube, sphere, cylinder, polyhedron | done, see below |
| 2D primitives: square, circle, polygon | done, see below |
| Transforms, color, resize | done, see below |
| Booleans in 2D and 3D | done, see below |
| hull, minkowski, fill, offset, projection, render | done, see below |
| linear_extrude, rotate_extrude, surface | done, see below |
| roof (experimental), both methods | done |
| text: font discovery, shaping, outlines | done, see below |

The mesh export suites pass exactly. Shapes and colors match the images of the
`render-manifold` suite.

Text in the bundled Liberation fonts matches the original's numbers and images.
For other installed fonts there is nothing to compare with:

- Fonts are chosen by our own version of fontconfig's rules, so an incomplete or
  unknown name may give another font than the original does.
- Fonts are read from `.ttf`, `.otf`, `.ttc` and `.otc` files. The original also
  reads some older formats, such as Type 1.

### Files (milestones 2 and 3)

| Area | Status |
| --- | --- |
| Import: STL, OFF, OBJ, 3MF, PNG/DAT heightmaps | done |
| Import: DXF, SVG | done |
| Import: NEF3 | done, see below |
| 3D export: STL (ascii, binary), OBJ, OFF, WRL, 3MF, POV | done |
| 3D export: NEF3 (`nef3`, `nefdbg`) | done, see below |
| 2D export: SVG, DXF | done |
| 2D export: PDF | done |
| Text export: CSG, AST, ECHO, TERM, PARAM | done |
| Dependency files | done |
| `--summary` | done |
| PNG export | done |

The `export-svg*` suites pass exactly. DXF export has no expected files of its
own; the `render-dxf` suite exports every 2D design, imports it again and compares
the image. It passes.

NEF files are written from the finished solid. Where solids touch without sharing
corners, CGAL would divide their faces further than the port does.

One deliberate difference in SVG import: an arc with a radius of zero is drawn as
a line, and an arc that ends where it starts is left out, as the SVG standard
says. The original produces invalid points for both.

### Display and application (milestones 4 and 5)

| Area | Status |
| --- | --- |
| Preview (CSG without evaluating geometry), rendered view, thrown together | done |
| Camera, axes, scale markers, edges, crosshairs, colour schemes | done |
| Main window, menus, toolbars, dockable panels, shortcuts | done, see below |
| Editor: highlighting, completion, folding, find/replace, templates, tabs | done |
| Customizer, console, error log, animate, viewport control, font and colour lists | done |
| Preferences, export dialogs, library info, launch screen, about | done, see below |
| 3D mouse, gamepad and other input drivers (not D-Bus or Linux joystick, which macOS lacks) | written, never tried with a real device |
| Print services (OctoPrint and others) | written, never tried with a real server or printer |
| Translations (existing `.po` files) | done |
| Update check, offline manuals, interface font | done, see below |
| AI features (experimental) | done, tried only with a pretend server |
| Python engine (experimental) | done, see below |

The preview does not use OpenCSG. For every pixel, the graphics card records all
surfaces of a product, sorts them by depth and finds the first place that is inside
everything to intersect and outside everything to subtract. This takes one step for
each product, whatever `convexity` says, so shapes with a convexity set too low are
shown correctly where the original leaves parts out.

### How the application differs from the original

Unlike the other parts, the application has no expected results to compare with.
It was tried by hand; only its parts without windows have unit tests.

- About is a window of its own, with the license and the credits as texts. After a
  change of the parts in `Cargo.lock`, run `python3 tools/credits.py <original source>`.
- Examples open as copies, so saving one asks for a place.
- An empty design gives no warning. The command line still does.
- The update check tells about a new version of the original and opens the download
  page. It does not install anything: those releases are another program and would
  replace this one. Installing needs a place where releases of the port are
  published and a Developer ID certificate to sign them, and there is neither yet.
- Panels can be dragged to another side or into a window of their own. A side can
  hold several groups of tabs: beside each other at the top and bottom, below each
  other at the left and right.
- A Python file runs only after a question. The original skips the question for files
  that begin with `from openscad import`, which any harmful file can do too. If the
  AI assistant changes a Python file, the question comes again.
- Previous Window is ⇧⌘K, as ⌘H hides an application on a Mac.
- `input-driver-dbus` and `vertex-object-renderers-indexing` are shown but cannot be
  switched on: macOS has no D-Bus, and the port draws in another way.
- Settings are kept in the domain `app.cygnuscad.CygnusCAD`, apart from those
  of an installed OpenSCAD.

### Python

The original has CPython built in. The port runs the user's own `python3` in a process
of its own. The `openscad` module there writes down the design in OpenSCAD's language,
and `mesh()` and `textmetrics()` ask OpenSCAD while the design runs. So:

- Python has to be installed. macOS comes with it only together with Apple's
  command line tools.
- `python3` in the program's place (starting `openscad` under the name `python`) is not
  there; `--trust-python` and `--python-module` are.
- The original has no tests for Python. The port has unit tests in
  `crates/cygnus-geometry/src/python`.

`./bundle.sh` builds `target/Cygnus CAD.app`, which also holds the command line as
`Contents/MacOS/cygnus-cli`. It is signed for this computer only: giving it to
others without a warning needs an Apple developer account.

## Milestones

1. **Language core** (done). Suites: `astdump`, `echo`, `dump`, `dump-examples`,
   `customizer*`, `export-param`.
2. **Geometry and mesh files** (done). Suites: `export-*`, `render` (geometry side).
3. **Text, vector and remaining formats** (done).
4. **Rendering to PNG** (done). Suites: `preview*`, `render*`, `throwntogether*`,
   `openscad-*`.
5. **Application** (macOS, AppKit) (done).

## Decisions

| Question | Decision |
| --- | --- |
| Parser | Hand-written lexer and precedence parser. The grammar is small, and exact error text and locations matter more than a generator. |
| Strings | Byte strings internally: OpenSCAD accepts source that is not valid UTF-8. |
| Dependencies | Rust crates only, no C or C++ libraries to build or ship; the application also calls the frameworks that are part of macOS. The language core uses none beyond what Unicode normalisation needs. |
| Platform | The application is for macOS only. The core, the geometry and the command line stay free of macOS code, so another interface remains possible. |
| User interface | AppKit called from Rust through the `objc2` crates. No Swift and no Qt. |
| 3D view | Drawn with wgpu (Metal) into a native view, by a renderer that does not depend on AppKit, so PNG export can share it. |
| Code editor | Built on `NSTextView`. Highlighting, folding, error markers and completion are ours to add. |
| Panels | Native split views, with our own dragging and floating. |
| Roof | Our own straight skeleton, and `boostvoronoi` (Boost licence) for the Voronoi method. |
| NEF3 | Our own reader and writer, with exact numbers from `dashu-int`. |
| Input devices | `hidapi` for 3D mice, Apple's GameController framework for gamepads. |
| AI | Requests go through `curl`, which is part of macOS, to the server the user enters. |
| Python | The user's own Python in a separate process. Nothing is linked, and a design can be stopped. |
| Random numbers | mt19937 with the original's float hash, so seeded `rands()` gives identical numbers. |
| Preview of booleans | Our own method on the graphics card, described above, instead of a port of OpenCSG. |
| 3D booleans | `manifold-rust`, a Rust port of the Manifold library that the original uses by default. There is no CGAL; see `--backend=cgal` above. |
| 2D booleans and offsets | `clipper2-rust`, a Rust port of the original's Clipper2. |
| Splitting faces into triangles | `tess2-rust`, a Rust port of the original's libtess2. |
| Fonts | `harfrust`, a Rust port of HarfBuzz, shapes the text, and its font reader gives the outlines. Finding fonts is our own code. Lengths are rounded where FreeType rounds them. |
| SVG import | Our own reader on top of the `quick-xml` parser. It never opens files or addresses named in a drawing. |
| Bundled fonts | `fonts/` holds the original's Liberation fonts (SIL Open Font License). The program looks for that folder in the application, the installation or the project. |
| Licence of the program | `manifold-rust` is under Apache-2.0, which is compatible with GPL version 3 but not 2. Our source and the built program are under GPL-3.0-or-later, which OpenSCAD's "version 2 or later" allows. |

Since 2026-12-26 the interface follows its own plan, [ux/UX_PLAN.md](ux/UX_PLAN.md), and differs from the original on purpose.
