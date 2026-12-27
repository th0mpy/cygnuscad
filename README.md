# Cygnus CAD

Solid models from code, in an app made for the Mac. Describe an object in a few lines, see it take shape as you type, change a number with a slider, look inside, and send it to your 3D printer.

By Chris "Th0mpy" Thompson. Website: [cygnuscad.app](https://cygnuscad.app)

Cygnus CAD opens `.scad` files. It is written in Rust, with AppKit for the windows and Metal for the drawing.

## Build it

There is no download yet. You need a Mac with Apple silicon and [Rust](https://rustup.rs).

```sh
./bundle.sh
open "target/Cygnus CAD.app"
```

The command line is `cygnus`:

```sh
cargo build --release -p cygnus-cli
./target/release/cygnus -o cube.stl cube.scad
```

## What is where

| Folder | |
|---|---|
| `crates/cygnus-core` | The language: reading and evaluating designs |
| `crates/cygnus-fonts` | Finding fonts and laying out text |
| `crates/cygnus-geometry` | Shapes, boolean operations, import and export |
| `crates/cygnus-render` | Drawing designs into images |
| `crates/cygnus-cli` | The command line, and the helper that lets assistants such as Claude look at the open design |
| `crates/cygnus-app` | The Mac app |
| `crates/regress` | Compares the results with those of OpenSCAD, using OpenSCAD's own tests |
| `design` | Plans and notes |
| `docs` | The website |

## Tests

```sh
cargo test --release --workspace
./target/release/regress --source path/to/openscad
```

The second one needs the source of OpenSCAD.

## Credits and license

Cygnus CAD is based on [OpenSCAD](https://openscad.org) by Marius Kintel, Claire Xenia Wolf and many others, and written anew in Rust since December 2026. It is not the official OpenSCAD, and is not made or endorsed by that project. Everybody whose work is in it is named in [Credits.txt](resources/Credits.txt).

It is free software under the GNU General Public License, version 3 or later; see [LICENSE](LICENSE). OpenSCAD itself is under version 2 or later; its terms are in [COPYING](COPYING). It comes without any warranty.
