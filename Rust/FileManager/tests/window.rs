// tests/window.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Uses the window without a screen. The tests find buttons and rows in the accessibility
//! tree, as a screen reader does, and click on them. They need an installed `7zz`.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Context, Event, FontId, Key, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape,
    accesskit, pos2, vec2,
};
use sevenzip_mac_gui::ui::{App, OpenQueue, text};

#[derive(Debug)]
struct Dropped(PathBuf);

impl egui::DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        fs::read(&self.0).map_err(|error| error.to_string())
    }
}

struct Window {
    ctx: Context,
    app: App,
    /// Files that macOS asks the app to open.
    opened: OpenQueue,
    time: f64,
    /// The label or value, the place, and whether a click has an effect.
    elements: Vec<(String, Rect, bool)>,
    /// Every character that was painted, except ASCII.
    symbols: BTreeSet<char>,
    folder: PathBuf,
}

impl Drop for Window {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.folder);
    }
}

impl Window {
    fn new(name: &str) -> Self {
        let mut window = Self::starting(name);
        window.wait_for(text::EMPTY_TITLE);
        window
    }

    /// The window before it has found `7zz`.
    fn starting(name: &str) -> Self {
        let name = format!("7zip-mac-gui-window-{}-{name}", std::process::id());
        let folder = std::env::temp_dir().canonicalize().unwrap().join(name);
        fs::create_dir(&folder).unwrap();
        let ctx = Context::default();
        ctx.enable_accesskit();
        let opened = OpenQueue::default();
        let app = App::new(&ctx, None, opened.clone());
        let symbols = BTreeSet::new();
        Self { ctx, app, opened, time: 0.0, elements: Vec::new(), symbols, folder }
    }

    fn write(&self, name: &str, contents: &str) -> PathBuf {
        let path = self.folder.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        path
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.folder.join(name)).unwrap()
    }

    fn frame(&mut self, events: Vec<Event>, files: &[PathBuf]) {
        self.time += 1.0 / 60.0;
        let input = RawInput {
            time: Some(self.time),
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(860.0, 560.0))),
            events,
            dropped_files: files
                .iter()
                .map(|path| Arc::new(Dropped(path.clone())) as egui::DroppedFileHandle)
                .collect(),
            focused: true,
            ..RawInput::default()
        };
        let app = &mut self.app;
        let ctx = self.ctx.clone();
        app.update(&ctx);
        let mut output = ctx.run_ui(input, |ui| app.show(ui));
        output.textures_delta.clear(); // Nothing is painted here.
        for shape in &output.shapes {
            collect_symbols(&shape.shape, &mut self.symbols);
        }
        if let Some(update) = output.platform_output.accesskit_update {
            self.elements = update.nodes.iter().filter_map(|(_, node)| describe(node)).collect();
        }
    }

    fn has(&self, label: &str) -> bool {
        self.elements.iter().any(|(text, ..)| text.contains(label))
    }

    fn wait_for(&mut self, label: &str) {
        let start = Instant::now();
        while !self.has(label) {
            assert!(start.elapsed() < Duration::from_secs(5), "no {label:?}: {:#?}", self.elements);
            std::thread::sleep(Duration::from_millis(5));
            self.frame(Vec::new(), &[]);
        }
        // Dialogs need a second pass until they have their final place.
        self.frame(Vec::new(), &[]);
    }

    fn click_with(&mut self, label: &str, count: usize, modifiers: Modifiers) {
        let place = |(text, rect, enabled): &(String, Rect, bool)| {
            (*enabled && (text == label || text.starts_with(&format!("{label}, "))))
                .then(|| rect.center())
        };
        // The last element is in front.
        let position = self.elements.iter().rev().find_map(place);
        let pos = position.unwrap_or_else(|| panic!("no {label:?}: {:#?}", self.elements));
        self.time += 1.0; // Otherwise it could count as part of a double click.
        self.frame(vec![Event::ModifiersChanged(modifiers), Event::PointerMoved(pos)], &[]);
        for _ in 0..count {
            for pressed in [true, false] {
                let button = PointerButton::Primary;
                self.frame(vec![Event::PointerButton { pos, button, pressed, modifiers }], &[]);
            }
        }
        self.frame(vec![Event::ModifiersChanged(Modifiers::NONE)], &[]);
    }

    fn click(&mut self, label: &str) {
        self.click_with(label, 1, Modifiers::NONE);
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        let event =
            |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        self.frame(vec![event(true)], &[]);
        self.frame(vec![event(false)], &[]);
    }

    fn enter(&mut self, content: &str) {
        self.frame(vec![Event::Text(content.into())], &[]);
        self.frame(Vec::new(), &[]);
    }

    fn drop_files(&mut self, files: &[PathBuf]) {
        self.frame(Vec::new(), files);
    }
}

fn collect_symbols(shape: &Shape, symbols: &mut BTreeSet<char>) {
    match shape {
        Shape::Text(text) => {
            symbols.extend(text.galley.text().chars().filter(|c| !c.is_ascii()));
        }
        Shape::Vec(shapes) => shapes.iter().for_each(|shape| collect_symbols(shape, symbols)),
        _ => {}
    }
}

fn describe(node: &accesskit::Node) -> Option<(String, Rect, bool)> {
    let text = node.label().or(node.value())?.to_owned();
    let bounds = node.bounds()?;
    let rect = Rect::from_min_max(
        pos2(bounds.x0 as f32, bounds.y0 as f32),
        pos2(bounds.x1 as f32, bounds.y1 as f32),
    );
    let usable = !node.is_disabled()
        && node.supports_action(accesskit::Action::Click)
        && node.role() != accesskit::Role::Label;
    Some((text, rect, usable))
}

#[test]
fn create_browse_extract_and_test() {
    let mut window = Window::new("basic");
    let files = [
        window.write("in/a.txt", "a"),
        window.write("in/b.txt", "b"),
        window.write("in/folder/c.txt", "c").parent().unwrap().to_owned(),
    ];

    // Dropped files start a new archive, and more files can be added.
    window.drop_files(&files[..2]);
    window.wait_for(text::CREATE_TITLE);
    assert!(window.has("Items: 2") && window.has("a.txt"));
    window.drop_files(&files[2..]);
    window.wait_for("Items: 3");
    window.click("zip");
    window.click(text::CREATE);
    window.wait_for("Created “in.zip”");
    let archive = window.folder.join("in/in.zip");
    assert!(archive.exists());

    // A dropped archive opens.
    window.drop_files(std::slice::from_ref(&archive));
    window.wait_for("folder, 1 B");
    assert!(window.has("3 items, 3 B"));
    window.click_with("folder", 2, Modifiers::NONE);
    window.wait_for("c.txt, 1 B");
    assert!(!window.has("a.txt"));
    window.click(text::ENCLOSING_FOLDER);
    window.wait_for("a.txt, 1 B");

    window.click(text::TEST);
    window.wait_for(text::TEST_GOOD);
    window.click(text::OK);

    // Only the selected items.
    window.click("a.txt");
    window.click_with("folder", 1, Modifiers::COMMAND);
    window.wait_for("2 items selected");
    window.click(text::EXTRACT_SELECTED);
    window.wait_for(text::IN_NEW_FOLDER);
    window.click(text::IN_NEW_FOLDER);
    window.click(text::EXTRACT);
    window.wait_for("Extracted to ");
    // The checkbox made the new folder, which has the name of the archive.
    assert_eq!(window.read("in/in/folder/c.txt"), "c");
    assert!(!window.folder.join("in/in/b.txt").exists());

    // Everything, over the items from before.
    window.write("in/in/a.txt", "old");
    window.click(text::EXTRACT_ALL);
    window.wait_for(text::EXTRACT_TO);
    window.click(text::EXTRACT);
    window.wait_for(text::CONFLICT_TITLE);
    assert!(window.has("a.txt") && !window.folder.join("in/in/b.txt").exists());
    window.click(text::KEEP_BOTH);
    window.wait_for("Extracted to ");
    assert_eq!(window.read("in/in/a.txt"), "old");
    assert_eq!(window.read("in/in/a 2.txt"), "a");
    assert_eq!(window.read("in/in/b.txt"), "b");
}

#[test]
fn passwords_and_keyboard() {
    let mut window = Window::new("password");
    let file = window.write("in/secret.txt", "s");
    window.drop_files(&[file]);
    window.wait_for(text::CREATE_TITLE);
    window.click(text::PASSWORD);
    window.enter("päss");
    window.click(text::HIDE_NAMES);
    window.click(text::CREATE);
    window.wait_for(text::PASSWORD_DIFFERENT);
    window.click(text::PASSWORD_REPEAT);
    window.enter("päss");
    window.click(text::CREATE);
    window.wait_for("Created “secret.7z”");

    // A password dialog has the focus, so typing works at once.
    window.drop_files(&[window.folder.join("in/secret.7z")]);
    window.wait_for(text::PASSWORD_TITLE);
    window.enter("wrong");
    window.key(Key::Enter, Modifiers::NONE);
    window.wait_for(text::PASSWORD_WRONG);
    assert!(!window.has("päss") && !window.has("wrong"));
    window.enter("päss");
    window.key(Key::Enter, Modifiers::NONE);
    window.wait_for("secret.txt, 1 B");

    // The password is remembered for this archive.
    window.click(text::TEST);
    window.wait_for(text::TEST_GOOD);
    window.key(Key::Enter, Modifiers::NONE);
    window.key(Key::A, Modifiers::COMMAND);
    window.wait_for("1 item selected");
    window.click(text::EXTRACT_ALL);
    window.wait_for(text::EXTRACT_TO);
    window.key(Key::Escape, Modifiers::NONE);
    assert!(!window.has(text::EXTRACT_TO));

    // An existing archive is replaced only after a question.
    window.drop_files(&[window.folder.join("in/secret.txt")]);
    window.wait_for(text::CREATE_TITLE);
    let before = fs::read(window.folder.join("in/secret.7z")).unwrap();
    window.click(text::CREATE);
    window.wait_for("already exists. Do you want to replace it?");
    window.click(text::CANCEL);
    assert!(window.has(text::CREATE_TITLE));
    assert_eq!(fs::read(window.folder.join("in/secret.7z")).unwrap(), before);
    window.click(text::CREATE);
    window.click(text::REPLACE);
    window.wait_for("Created “secret.7z”");
    assert_ne!(fs::read(window.folder.join("in/secret.7z")).unwrap(), before);
}

#[test]
fn files_that_macos_asks_to_open() {
    // The request that starts the app comes before `7zz` is found.
    let mut window = Window::starting("open");
    let text_file = window.write("in/note.txt", "n");
    let inner = window.write("in/inner file.txt", "i");
    let first = window.folder.join("in/ação 1.7z");
    let secret = window.folder.join("in/secret.7z");
    let create = |archive: &Path, options: &[&str]| {
        let mut command = std::process::Command::new("7zz");
        command.args(["a", "-bso0", "-bsp0"]).args(options).arg(archive).arg(&inner);
        assert!(command.stdin(std::process::Stdio::null()).status().unwrap().success());
    };
    create(&first, &[]);
    create(&secret, &["-psecret", "-mhe=on"]);
    window.opened.push(vec![first.clone()]);
    window.wait_for("inner file.txt, 1 B");
    assert!(window.has("1.7z") && !window.has(text::CREATE_TITLE));

    // The app is running: a password question, and other files are ignored during it.
    window.opened.push(vec![secret]);
    window.wait_for(text::PASSWORD_TITLE);
    window.opened.push(vec![first.clone()]);
    window.frame(Vec::new(), &[]);
    assert!(window.has(text::PASSWORD_TITLE));
    window.enter("secret");
    window.key(Key::Enter, Modifiers::NONE);
    window.wait_for("secret.7z");
    window.wait_for("inner file.txt, 1 B");

    // One file is always opened. If it is not an archive, there is an error, not a new archive.
    window.opened.push(vec![text_file.clone()]);
    window.wait_for(text::FAILED_TITLE);
    window.click(text::OK);
    assert!(window.has("secret.7z") && !window.has(text::CREATE_TITLE));

    // Several files are the same as a drop.
    window.opened.push(vec![text_file.clone(), inner.clone()]);
    window.wait_for(text::CREATE_TITLE);
    assert!(window.has("Items: 2"));
    // An archive is not added to the new one.
    window.opened.push(vec![first.clone()]);
    window.frame(Vec::new(), &[]);
    window.frame(Vec::new(), &[]);
    assert!(window.has(text::CREATE_TITLE) && window.has("Items: 2"));
    window.click(text::CANCEL);

    // The requests that were ignored do not come back later.
    for _ in 0..5 {
        window.frame(Vec::new(), &[]);
    }
    assert!(window.has("secret.7z") && !window.has("1.7z"));
    window.opened.push(vec![first]);
    window.wait_for("1.7z");
}

#[test]
fn errors_and_cancel() {
    let mut window = Window::new("errors");
    let broken = window.write("in/broken.zip", "this is not a zip archive");
    window.drop_files(&[broken]);
    window.wait_for(text::FAILED_TITLE);
    window.click(text::OK);
    assert!(!window.has(text::FAILED_TITLE));

    // A file that takes long enough to press the button.
    let mut state = 1u64;
    let noise: Vec<u8> = (0..12_000_000)
        .flat_map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()
        })
        .collect();
    let file = window.write("in/noise.bin", "");
    fs::write(&file, noise).unwrap();
    window.drop_files(&[file]);
    window.wait_for(text::CREATE_TITLE);
    window.click(text::CREATE);
    window.wait_for("Creating “noise.7z”");
    window.click(text::CANCEL);
    window.wait_for(text::EMPTY_TITLE);
    while window.has("Creating “noise.7z”") {
        window.frame(Vec::new(), &[]);
    }
    let mut names: Vec<_> = fs::read_dir(window.folder.join("in"))
        .unwrap()
        .map(|item| item.unwrap().file_name())
        .collect();
    names.sort();
    assert_eq!(names, ["broken.zip", "noise.bin"]);
}

/// Changes one byte near the start, where the contents of the first file are.
fn damage(path: &Path) {
    let mut bytes = fs::read(path).unwrap();
    bytes[1000] ^= 0xff;
    fs::write(path, bytes).unwrap();
}

#[test]
fn damaged_encrypted_archive() {
    let mut window = Window::new("damaged");
    // Contents without a pattern, so that each file keeps its size in the archive.
    let mut state = 1u32;
    let mut noise = || -> String {
        (0..5000)
            .map(|_| {
                state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
                char::from(b' ' + (state >> 16) as u8 % 90)
            })
            .collect()
    };
    let (a, b) = (noise(), noise());
    let files = [window.write("in/a.txt", &a), window.write("in/b.txt", &b)];
    window.drop_files(&files);
    window.wait_for(text::CREATE_TITLE);
    window.click("zip");
    window.click(text::PASSWORD);
    window.enter("right");
    window.click(text::PASSWORD_REPEAT);
    window.enter("right");
    window.click(text::CREATE);
    window.wait_for("Created “in.zip”");
    let archive = window.folder.join("in/in.zip");
    damage(&archive);
    window.drop_files(&[archive]);
    window.wait_for("a.txt, ");

    // The test reports the damage and does not only ask for the password again.
    window.click(text::TEST);
    window.wait_for(text::PASSWORD_TITLE);
    window.enter("right");
    window.key(Key::Enter, Modifiers::NONE);
    window.wait_for(text::PASSWORD_OR_DAMAGED);
    assert!(window.has(text::FAILED_TITLE) && window.has("in encrypted file"));
    window.click(text::OK);

    window.click(text::EXTRACT_ALL);
    window.wait_for(text::EXTRACT_TO);
    window.click(text::EXTRACT);
    window.wait_for(text::PASSWORD_TITLE);
    window.enter("right");
    window.key(Key::Enter, Modifiers::NONE);
    window.wait_for(text::KEEP_TEXT);
    assert!(window.has(text::PASSWORD_OR_DAMAGED));
    window.click(text::KEEP_FILES);
    window.wait_for(text::DONE_WITH_NOTES);
    assert_eq!(window.read("in/in/b.txt"), b);
}

#[test]
fn the_suggested_folder_is_new_and_ordinary() {
    let mut window = Window::new("folder");
    let file = window.write("in/file", "x");
    window.drop_files(&[file]);
    window.wait_for(text::CREATE_TITLE);
    window.click("zip");
    window.click(text::CREATE);
    window.wait_for("Created “file.zip”");
    let archive = window.folder.join("in/Name.app.zip");
    fs::rename(window.folder.join("in/file.zip"), &archive).unwrap();
    window.write("in/Name.app/Contents/old", "old");
    window.drop_files(&[archive]);
    window.wait_for("file, 1 B");
    window.click(text::EXTRACT_ALL);
    window.wait_for(text::EXTRACT_TO);
    window.click(text::EXTRACT);
    window.wait_for("Extracted to ");
    assert_eq!(window.read("in/Name/file"), "x");
    assert!(!window.folder.join("in/Name.app/file").exists());
}

/// A character that the font does not have is shown as a striped box.
#[test]
fn the_font_has_every_symbol_on_the_screen() {
    let mut window = Window::new("symbols");
    let folder = window.write("in/folder/file", "x").parent().unwrap().to_owned();
    window.drop_files(&[folder]);
    window.wait_for(text::CREATE_TITLE);
    window.click(text::PASSWORD);
    window.enter("secret");
    window.click(text::PASSWORD_REPEAT);
    window.enter("secret");
    window.click(text::CREATE);
    window.wait_for("Created “folder.7z”");
    window.drop_files(&[window.folder.join("in/folder.7z")]);
    window.wait_for("folder, 1 B");
    window.click("Name ↑");
    window.wait_for("Name ↓");
    window.click_with("folder", 2, Modifiers::NONE);
    window.wait_for("file, 1 B");

    // The symbols of the buttons, the path, the sort mark, the password and the texts.
    for symbol in "…×•“”↑↓›".chars() {
        assert!(window.symbols.contains(&symbol), "{symbol} was not shown: {:?}", window.symbols);
    }
    let texts = [
        text::MISSING_TITLE,
        text::MISSING_TEXT,
        text::LOOK_AGAIN,
        text::CHOOSE_PROGRAM,
        text::CANCELLING,
        text::INVALID_NAME,
        text::CONFLICT_HINT,
        &text::percent(Some(1), Some(1)),
        &text::more(1),
    ];
    window.symbols.extend(texts.iter().flat_map(|text| text.chars()));
    let font = FontId::proportional(13.0);
    let missing: String = window
        .symbols
        .iter()
        .filter(|c| !window.ctx.fonts_mut(|fonts| fonts.has_glyph(&font, **c)))
        .collect();
    assert_eq!(missing, "");
}
