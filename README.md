# Stem

<img src="data/icons/hicolor/scalable/apps/io.github.frandavid100.stem.svg" width="96" height="96" alt="Stem’s icon: a green sprout growing out of a spreadsheet shaped like a planter box">

Stem is a spreadsheet app for GNOME that opens and saves Excel workbooks. It is a sister app of
[Leaf](https://github.com/frandavid100/leaf), the word processor, and aims for the same thing:
fidelity to your files behind a simple interface, in English and Spanish.

**Stem is in beta. Work on copies of important files.**

## Try Stem

[![Get it on FlatPark](https://flatpark.org/badges/get-it-on-flatpark.svg)](https://flatpark.org/apps/io.github.frandavid100.stem/)

Install Stem from [FlatPark](https://flatpark.org/apps/io.github.frandavid100.stem/) to get updates
through your software manager. You can also
[download the Flatpak](https://github.com/frandavid100/stem/releases/tag/v0.2.0-beta.2) and open it with
GNOME Software; you then update it by hand. There are packages for x86_64 and for ARM (aarch64).
[Installation](packaging/INSTALL.md) ·
[What is new and what is missing](docs/releases/v0.2.0-beta.2.md)

There are also experimental builds [for Windows](docs/WINDOWS.md) and [for Mac](docs/MACOS.md), which
nobody has tried by hand. They are still version 0.1.

## Files

| Format | Open | Save |
| --- | --- | --- |
| `.xlsx`, `.xlsm`, `.csv`, `.tsv` | Yes | Yes |
| `.xls` | Yes | No, only as a copy in another format |
| `.ods`, `.ots` | Yes, with some parts missing | No, only as a copy in another format |
| `.xlsb` | Data and formulas only | No, only as a copy in another format |

Stem says so in the header bar when parts of a workbook could not be read, and warns before saving
if something would be lost. Unsaved work is copied to `~/.local/state/stem/recovery` (inside
`~/.var/app` in Flatpak) and offered again when Stem starts.

[What Stem keeps and what you can't edit yet](docs/FILES.md) · [En español](docs/FILES_ES.md)

Compatibility is checked with public test workbooks. That does not prove that every Excel file is
kept whole.

## Build

You need a recent Rust toolchain, GTK 4.14, libadwaita 1.5 and `glib-compile-resources`. On Debian and Ubuntu:
`libgtk-4-dev`, `libadwaita-1-dev` and `libglib2.0-dev-bin`.

```sh
cargo build --release
cargo test --release
./target/release/stem
```

- `packaging/link_start.py` builds Stem as it is published for Linux x86_64: like
  `cargo build --release`, with the code used at the start put together, which saves 8 MB of memory.
- `packaging/build-bundle.sh` makes a test Flatpak in `dist/` from the built executable.
- `STEM_CHECK=list.txt stem` opens, draws and edits every workbook of a list, one path per line, to look for crashes.
- `STEM_CHECK_BOOKS=list.txt STEM_CHECK_OUT=folder stem` takes each workbook through the whole app: it draws it, retypes some cells, makes random edits, undoes and redoes them, saves, opens the result and compares. A line starting with `FALLO` means something changed that should not have. `STEM_CHECK_LOOK` only leaves a picture of the grid, and `STEM_CHECK_KILL` and `STEM_CHECK_RECOVER` test recovery after killing the app (see `src/gnome/check_books.rs`).

## Code

- `src/`: the document, Spanish formulas, safe saving, recovery and what a save would lose.
- `src/gnome/`: the window, the toolbar and the dialogs. `src/gnome/grid/` is the grid.
- `po/es.po`: the Spanish translation. Interface texts are in English in the code; comments are in Spanish.

The engine is [GridCraft](https://github.com/storytold/gridcraft), from
[a copy with fixes](https://github.com/frandavid100/gridcraft/tree/stem) pinned to one revision in
`Cargo.toml`. The interface pieces shared with Leaf come from
[posy-ui](https://github.com/frandavid100/posy-ui).

## Report a problem

[Open an issue](https://github.com/frandavid100/stem/issues), in English or Spanish. Please don't
attach confidential workbooks: a small one with made-up data is best.

## Development with AI

Most of the code, the tests and the documentation are written by AI agents (Claude). The maintainer
has devised or chosen every detail of the interface, and tests the app. Automated tests don't replace a full
human code review.

Stem is an independent project, not an official GNOME application, and has no connection with
Microsoft. Free software under [GPL-3.0-or-later](LICENSE).
