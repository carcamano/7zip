# 7-Zip Mac GUI

A macOS window for the `7zz` program of 7-Zip, written in Rust.

This is an unofficial program, not made by the author of 7-Zip. It does not contain the
7-Zip engine: it starts the `7zz` program that is already installed, as a separate process.
Nothing in the C and C++ code of 7-Zip was changed for it.

## What it does

- opens every archive that `7zz` can read, and shows its folders;
- extracts everything or only the selected items;
- creates 7z and zip archives, with compression level and password;
- tests an archive, with progress and a cancel button;
- accepts files that are dropped on the window: one archive is opened, other files start a
  new archive;
- opens archives from the Finder, with *Open With* or a drop on the icon in the Dock.

## Build

You need macOS 11 or later, Rust 1.95 or later and the Command Line Tools
(`xcode-select --install`). Xcode is not needed.

    ./make-app.sh

This makes `target/7-Zip Mac GUI.app` with an ad-hoc signature, for use on the same Mac.

The app needs `7zz`, from <https://7-zip.org> or with `brew install sevenzip`. It looks in the
usual folders (`/opt/homebrew/bin`, `/usr/local/bin`, `/opt/local/bin`, `/usr/bin`, `~/bin`,
`~/.local/bin`) and in `PATH`. For another place use *File > Choose 7zz…*. It was tested with
7-Zip 26.06.

The icon is `icon/AppIcon.icns`. `icon/make-icon.sh` draws it again from the SVG files in that
folder. It needs a macOS whose `sips` can read SVG.

## Tests

    cargo test
    cargo clippy --all-targets -- -D warnings
    cargo fmt --check

The tests in `tests/` use the installed `7zz`. The tests in `tests/window.rs` use the window
without a screen.

## Keys

| Key | Action |
|---|---|
| ⌘O, ⌘N | open an archive, create an archive |
| ⌘E, ⇧⌘E, ⌘T | extract all, extract the selected items, test |
| arrows, Page Up, Page Down, Home, End | move in the list, with ⇧ to select a range |
| Return or ⌘↓, Backspace or ⌘↑ | open a folder, go to the enclosing folder |
| ⌘A | select all |

## How it works

`src/engine` starts `7zz`, reads its output and handles files. It does not know the window.
`src/ui` is the window. All text for the user is in `src/ui/text.rs`.

**Names.** `7zz` is started without a shell. Names come after `--`, or quoted in a list file if
there are many, and wildcards are off (`-spd`).

**Passwords.** A password is written to the standard input of `7zz`. It is never an argument,
where other programs could see it, and it is not saved. If a zip
archive refuses the password for every encrypted item, or an archive with hidden names does not
open, the window asks again. In other cases `7zz` cannot tell a wrong password from damaged
data, and one zip archive can have items with different passwords. Then the window says so and
shows the message of `7zz`.

**Opening from the Finder.** `Info.plist` declares the archive types with the rank *Alternate*, so
the app is in the *Open With* menu, but does not replace another app as the default. A type that no
other app opens, such as `rar` on a new Mac, does open with it. macOS sends the files as an Apple
event, which `src/ui/open.rs` receives, because the window library has no code for it. One file is
opened as an archive. Several files are the same as a drop: they start a new archive. While an
operation runs or a dialog is open, the request is ignored, also as for a drop.

**Problems with some items.** Damaged data, an unsupported method or a name that is too long can
affect only a part of an archive. The window shows which items `7zz` reported, and offers to keep
the files that could be extracted. It calls the archive damaged only if `7zz` found an error in
the data. If `7zz` stops before the end, for example because a file is too large for the disk, the
extraction fails and nothing is kept, because the remaining files are missing.

**Extraction.** `7zz` extracts to a private folder next to the destination. The result is moved
into place only when it is complete, so a cancelled operation leaves nothing behind. Existing
items are replaced only if the user says so. If a replacement fails and the old item cannot be
put back, the private folder stays and the message says where the old item is. Nothing is
extracted into an existing app or another bundle, because that would break its signature. The
suggested folder for `Name.app.zip` is therefore `Name`.

**Symbolic links.** By default `7zz` does not create a link that passes through another link.
All macOS frameworks have such links, so a zipped app can be incomplete after extraction.
The switch `-snld20` allows these links, but dangerous ones too. This program uses neither
way. `7zz` extracts no links (`-snl-`), and the program adds them afterwards. It keeps only
links that stay inside the extracted items when every step is followed.

**Quarantine.** If the archive has the attribute `com.apple.quarantine`, which macOS gives to
downloaded files, the extracted files get it too. So Gatekeeper still checks them.

## Choices

**Folder.** The top folders of the repository are languages (`Asm`, `C`, `CPP`), and the
Windows program with the same purpose is `CPP/7zip/UI/FileManager`. Hence `Rust/FileManager`.

**Toolkit.** The screens use egui. Three toolkits for Rust were compared:

| | egui 0.38 | Slint 1.19 | iced 0.14 |
|---|---|---|---|
| License | MIT or Apache-2.0 | GPL-3.0, or its own terms | MIT |
| Files dropped from the Finder | yes | not in its winit backend | yes |
| Support for screen readers | yes | yes | no |
| Crates in a macOS build | about 140, with panels and menu | about 250 | about 155 |

egui is the only one with a license that fits the LGPL without conditions, dropped files and
screen readers. The crates rfd and muda add the native panels and menu bar.

## Known limits

- An archive in several parts opens from its first part, such as `name.7z.001`.
- `7zz` lists a line break in a name as `_`. Such an item can be extracted with the whole
  archive or with its folder, but not on its own.
- `7zz` accepts only ASCII passwords for new zip archives.
- Absolute links are not created. The program reports each link that it leaves out.
- A `.tar.gz` or `.tar.xz` file shows the `.tar` file inside it, as in 7-Zip. Extract it first.
- Extended attributes other than quarantine are not kept. This includes those in a disk image
  (`.dmg`), which `7zz` alone would write to files such as `name:com.apple.provenance`. Zip files
  from the Finder can have them in a `__MACOSX` folder, which is extracted like any other folder.
- Some other tools store such attributes in `._` files next to the originals. Inside an app they
  make the signature invalid, and this program does not merge them.
- Folders without write permission for the owner get it during extraction.
- If the program is killed, a hidden folder `.7zip-mac-gui-…` can stay next to the
  destination. It can be deleted, but first look for an item named `replaced-…` in it: that is
  an old item that was being replaced.

## License

GNU LGPL 2.1 or later, like 7-Zip. See `DOC/License.txt` and `DOC/copying.txt`.

The logo in the icon belongs to the 7-Zip project. It shows which program does the work; this
program is unofficial.

The program uses these crates directly:

| Crate | Reason | License |
|---|---|---|
| eframe (egui) | window, widgets, drag and drop, accessibility | MIT or Apache-2.0 |
| rfd | open panels of macOS | MIT |
| muda | menu bar of macOS | MIT or Apache-2.0 |
| libc | system calls for rename, attributes, signals | MIT or Apache-2.0 |
| objc2, objc2-foundation | the event for files that macOS asks to open | MIT |
| objc2-app-kit | the same | MIT, Apache-2.0 or Zlib |

All crates that Cargo resolves for macOS, by license. Some are optional and are not compiled.
Each one can be used in a program under the LGPL.
Crates that are only under Apache-2.0 fit version 3 of the LGPL, which "or later" allows.

| License | Crates |
|---|---|
| Apache-2.0 OR MIT | accesskit, accesskit_consumer, accesskit_macos, adler32furious, ahash, arboard, arrayvec, autocfg, bitflags, cfg-if, cgl, color, core-foundation, core-foundation-sys, core-graphics, core-graphics-types, crc32fast, crossbeam-channel, crossbeam-utils, document-features, ecolor, eframe, egui, egui-winit, egui_glow, egui_system_font_provider, either, emath, epaint, euclid, fdeflate, fearless_simd, fearless_simd_macros, flate2, font-types, fontique, foreign-types, foreign-types-macros, foreign-types-shared, getrandom, glifo, guillotiere, half, hashbrown, image, itertools, keyboard-types, kurbo, libc, linebender_resource_handle, litrs, lock_api, log, memmap2, muda, nohash-hasher, num-traits, once_cell, parking_lot, parking_lot_core, parlance, peniko, pin-project-lite, png, poll-promise, polycool, proc-macro2, profiling, quick-error, quote, read-fonts, scopeguard, serde, serde_core, serde_derive, sirocco, skrifa, smallvec, smol_str, stable_deref_trait, static_assertions, syn, sys-locale, thiserror, thiserror-impl, unicode-script, unicode-segmentation, uuid, vello_common, vello_cpu, version_check, web-time, weezl |
| MIT | block2, cfg_aliases, dispatch, fax, glutin-winit, harfrust, objc-sys, objc2, objc2-app-kit, objc2-core-data, objc2-core-image, objc2-encode, objc2-foundation, objc2-metal, objc2-quartz-core, rfd, simd-adler32, synstructure, tiff, tracing, tracing-attributes, tracing-core |
| Apache-2.0 OR MIT OR Zlib | bytemuck, bytemuck_derive, cursor-icon, dispatch2, glow, miniz_oxide, objc2-app-kit, objc2-core-foundation, objc2-core-graphics, objc2-core-text, objc2-io-surface, objc2-uniform-type-identifiers, raw-window-handle, zune-core, zune-jpeg |
| Apache-2.0 | accesskit_winit, glutin, unicode-general-category, winit |
| Unicode-3.0 | yoke, yoke-derive, zerofrom, zerofrom-derive |
| Zlib | foldhash, zlib-rs |
| Apache-2.0 OR BSD-3-Clause | moxcms, pxfm |
| (MIT OR Apache-2.0) AND Unicode-3.0 | unicode-ident, unicode-properties |
| Apache-2.0 OR BSD-2-Clause OR MIT | zerocopy, zerocopy-derive |
| 0BSD OR Apache-2.0 OR MIT | adler2 |
| MIT OR Unlicense | byteorder-lite |
| Apache-2.0 AND MIT | dpi |
| ISC | libloading |
| Apache-2.0 OR GPL-2.0-only | self_cell |
