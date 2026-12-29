// ui/text.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! All text that the user sees, in one place so that it can be translated.

use std::path::Path;

use crate::engine::{Error, ExtractSummary, Format};

pub const APP_NAME: &str = "Front End for 7zz";
pub const ABOUT: &str = "An unofficial window for the 7zz program of 7-Zip. \
    It is not a release of the 7-Zip project.";

pub const OPEN: &str = "Open…";
pub const NEW_ARCHIVE: &str = "New Archive…";
pub const EXTRACT_ALL: &str = "Extract All…";
pub const EXTRACT_SELECTED: &str = "Extract Selected…";
pub const TEST: &str = "Test";
pub const CHOOSE_PROGRAM: &str = "Choose 7zz…";
pub const MENU_FILE: &str = "File";
pub const MENU_ARCHIVE: &str = "Archive";
pub const MENU_WINDOW: &str = "Window";

pub const EMPTY_TITLE: &str = "Open an archive or create a new one";
pub const EMPTY_HINT: &str = "You can also drop files on this window.";
pub const EMPTY_FOLDER: &str = "This folder is empty.";
pub const DROP_HINT: &str = "Drop an archive to open it, or other files to create an archive";
pub const SEARCHING: &str = "Looking for 7zz…";
pub const MISSING_TITLE: &str = "7-Zip was not found";
pub const MISSING_TEXT: &str = "This app needs the 7zz program, which is not part of it. \
    You can download 7-Zip for macOS from 7-zip.org, or install it with Homebrew:";
pub const MISSING_COMMAND: &str = "brew install sevenzip";
pub const LOOK_AGAIN: &str = "Look Again";

pub const COLUMN_NAME: &str = "Name";
pub const COLUMN_SIZE: &str = "Size";
pub const COLUMN_PACKED: &str = "Packed";
pub const COLUMN_MODIFIED: &str = "Modified";
pub const ENCLOSING_FOLDER: &str = "Enclosing folder";
pub const PROBLEMS: &str = "The archive has problems:";
pub const ENCRYPTED: &str = "encrypted";

pub const CANCEL: &str = "Cancel";
pub const CANCELLING: &str = "Cancelling…";
pub const OK: &str = "OK";
pub const CLOSE: &str = "Close";
pub const SHOW_IN_FINDER: &str = "Show in Finder";
pub const CHOOSE_FOLDER: &str = "Choose…";

pub const PASSWORD_TITLE: &str = "Password needed";
pub const PASSWORD_WRONG: &str =
    "This password is not correct, or the archive is damaged. Try again.";
pub const PASSWORD: &str = "Password";
pub const PASSWORD_REPEAT: &str = "Repeat password";
pub const PASSWORD_SHOW: &str = "Show password";
pub const PASSWORD_DIFFERENT: &str = "The passwords are different.";
pub const PASSWORD_INVALID: &str = "This text cannot be used as a password.";
pub const PASSWORD_ZIP: &str =
    "A password for a zip archive can have up to 99 letters, digits and signs without accents.";

pub const EXTRACT: &str = "Extract";
pub const EXTRACT_TO: &str = "Extract to";
pub const IN_NEW_FOLDER: &str = "In a folder named";

pub const CREATE: &str = "Create";
pub const CREATE_TITLE: &str = "New archive";
pub const ADD_FILES: &str = "Add…";
pub const REMOVE: &str = "Remove";
pub const ITEMS: &str = "Items";
pub const NO_ITEMS: &str = "Add files or folders, or drop them here.";
pub const ARCHIVE_NAME: &str = "Name";
pub const SAVE_IN: &str = "Save in";
pub const FORMAT: &str = "Format";
pub const LEVEL: &str = "Compression";
pub const HIDE_NAMES: &str = "Hide the file names too";
pub const OPTIONAL: &str = "optional";
pub const INVALID_NAME: &str = "Enter a name without “/”.";

pub const CONFLICT_TITLE: &str = "Some items already exist";
pub const REPLACE: &str = "Replace";
pub const SKIP: &str = "Skip";
pub const KEEP_BOTH: &str = "Keep Both";
pub const CONFLICT_HINT: &str =
    "“Keep Both” gives the new items another name. “Skip” leaves the existing items as they are.";
pub const DAMAGED_TITLE: &str = "Some items are damaged";
pub const PASSWORD_OR_DAMAGED: &str = "The password is wrong or the data is damaged";
pub const INCOMPLETE_TITLE: &str = "Some items could not be read or written";
pub const KEEP_TEXT: &str =
    "Do you want to keep what could be extracted? The files named here can be empty or incomplete.";
pub const KEEP_FILES: &str = "Keep Files";
pub const DISCARD: &str = "Discard";

pub const TEST_GOOD: &str = "The test found no errors.";
pub const DONE_WITH_NOTES: &str = "Finished with notes";
pub const FAILED_TITLE: &str = "The operation failed";

pub fn keep_title(error: &Error) -> &'static str {
    match error {
        Error::WrongPasswordOrDamaged(_) => PASSWORD_OR_DAMAGED,
        Error::Damaged(_) => DAMAGED_TITLE,
        _ => INCOMPLETE_TITLE,
    }
}

pub fn format_name(format: Format) -> &'static str {
    match format {
        Format::SevenZip => "7z",
        Format::Zip => "zip",
    }
}

pub fn level_name(level: u8) -> &'static str {
    match level {
        0 => "None (store)",
        1 => "Fastest",
        3 => "Fast",
        5 => "Normal",
        7 => "Maximum",
        _ => "Ultra",
    }
}

pub fn opening(name: &str) -> String {
    format!("Opening “{name}”")
}

pub fn extracting(name: &str) -> String {
    format!("Extracting “{name}”")
}

pub fn testing(name: &str) -> String {
    format!("Testing “{name}”")
}

pub fn creating(name: &str) -> String {
    format!("Creating “{name}”")
}

pub fn password_for(name: &str) -> String {
    format!("“{name}” is encrypted. Enter its password.")
}

pub fn percent(percent: Option<u8>, files: Option<u64>) -> String {
    match (percent, files) {
        (Some(percent), Some(files)) => format!("{percent}% – {} done", items(files as usize)),
        (Some(percent), None) => format!("{percent}%"),
        _ => String::new(),
    }
}

pub fn items(count: usize) -> String {
    if count == 1 { "1 item".into() } else { format!("{} items", group(count as u64)) }
}

pub fn selected(count: usize, size: u64) -> String {
    format!("{} selected, {}", items(count), size_text(size))
}

pub fn program(version: &str) -> String {
    format!("7zz {version}")
}

pub fn more(count: usize) -> String {
    format!("… and {} more", group(count as u64))
}

pub fn conflicts(count: usize) -> String {
    match count {
        1 => "This item is already in the destination:".into(),
        _ => format!("{} are already in the destination:", items(count)),
    }
}

pub fn replace_archive(name: &str) -> String {
    format!("“{name}” already exists. Do you want to replace it?")
}

pub fn extracted_to(path: &Path) -> String {
    format!("Extracted to {}", path.display())
}

pub fn created(name: &str) -> String {
    format!("Created “{name}”")
}

/// Facts about an extraction that the user should know. Empty if there are none.
pub fn extract_notes(summary: &ExtractSummary) -> String {
    let mut notes = Vec::new();
    if !summary.damaged.is_empty() {
        notes.push(format!("{INCOMPLETE_TITLE}:\n{}", summary.damaged));
    }
    if !summary.refused_links.is_empty() {
        notes.push(format!(
            "These links were not created, because they lead outside of the extracted files or \
             cannot be read:\n{}",
            short_list(&summary.refused_links)
        ));
    }
    if !summary.merge.kept_folders.is_empty() {
        let folders: Vec<String> =
            summary.merge.kept_folders.iter().map(|path| path.display().to_string()).collect();
        notes.push(format!(
            "These folders were kept, because a file cannot replace a folder:\n{}",
            short_list(&folders)
        ));
    }
    if !summary.warnings.is_empty() {
        notes.push(format!("7zz reported:\n{}", summary.warnings));
    }
    notes.join("\n\n")
}

pub fn create_notes(warnings: &str) -> String {
    format!(
        "The archive was created, but 7zz reported problems. Some files can be missing.\n{warnings}"
    )
}

fn short_list(lines: &[String]) -> String {
    const MAX: usize = 10;
    let mut text: Vec<String> = lines.iter().take(MAX).map(|line| printable(line)).collect();
    if lines.len() > MAX {
        text.push(more(lines.len() - MAX));
    }
    text.join("\n")
}

pub fn error(error: &Error) -> String {
    match error {
        Error::NotSevenZip(path) => {
            format!("{} is not a working 7zz program.", path.display())
        }
        Error::Start(error) => format!("7zz could not be started: {error}"),
        Error::Cancelled => "Cancelled.".into(),
        Error::PasswordRequired => "A password is needed.".into(),
        Error::WrongPassword => PASSWORD_WRONG.into(),
        Error::WrongPasswordOrDamaged(detail) => format!("{PASSWORD_OR_DAMAGED}.\n\n{detail}"),
        Error::InvalidPassword => PASSWORD_INVALID.into(),
        Error::InvalidZipPassword => PASSWORD_ZIP.into(),
        Error::NotArchive(detail) => {
            format!("The file is not an archive that 7zz can read, or it is damaged.\n\n{detail}")
        }
        Error::Damaged(detail) => format!("The archive is damaged.\n\n{detail}"),
        Error::Incomplete(detail) => format!("{INCOMPLETE_TITLE}.\n\n{detail}"),
        Error::SelectionNotFound(names) => format!(
            "These items cannot be extracted on their own, because their names contain special \
             characters. Extract the whole archive instead.\n\n{}",
            short_list(names)
        ),
        Error::DuplicateName(name) => format!(
            "Two of the items are named “{name}”. An archive cannot contain both at the same place."
        ),
        Error::OutputInsideSource(path) => format!(
            "The new archive would be inside “{}”, which is one of the items to add. Save it in \
             another folder.",
            path.display()
        ),
        Error::NotOrdinaryFolder(path) => format!(
            "Nothing can be extracted to “{}”, because it is a file, an app or a part of an app. \
             Choose another folder.",
            path.display()
        ),
        Error::OutputExists(path) => format!("“{}” already exists.", path.display()),
        Error::Failed(detail) => detail.clone(),
        Error::NotRestored { item, kept, error } => format!(
            "“{}” could not be replaced: {error}\n\nThe old item could not be put back. It is now \
             here:\n{}",
            item.display(),
            kept.display()
        ),
        Error::Io(path, error) => format!("{}: {error}", path.display()),
    }
}

/// Replaces characters that could hide the real name of a file, such as line breaks and
/// changes of the writing direction. `7zz` does the same in a terminal.
pub fn printable(text: &str) -> String {
    let hidden =
        |c: char| c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    text.chars().map(|c| if c != '\n' && hidden(c) { '_' } else { c }).collect()
}

/// Shortens a path at its start, because the end says more.
pub fn short_path(path: &Path) -> String {
    const MAX: usize = 34;
    let home = std::env::home_dir().and_then(|home| Some(path.strip_prefix(home).ok()?.to_owned()));
    let full = match home {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    };
    let full = printable(&full);
    let count = full.chars().count();
    if count <= MAX {
        return full;
    }
    let end: String = full.chars().skip(count - MAX).collect();
    // Start with a complete name if there is one.
    let start = end.find('/').unwrap_or(0);
    format!("…{}", &end[start..])
}

/// Uses units of 1000 bytes, like the Finder.
pub fn size_text(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["KB", "MB", "GB", "TB", "PB"];
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    while value >= 999.5 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    let digits = if value < 9.95 { 1 } else { 0 };
    format!("{value:.digits$} {}", UNITS[unit])
}

fn group(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(group(0), "0");
        assert_eq!(group(100_000), "100,000");
        assert_eq!(size_text(999), "999 B");
        assert_eq!(size_text(1234), "1.2 KB");
        assert_eq!(size_text(999_700), "1.0 MB");
        assert_eq!(size_text(45_600_000), "46 MB");
        assert_eq!(items(1), "1 item");
    }

    #[test]
    fn short_paths() {
        assert_eq!(short_path(Path::new("/Volumes/x")), "/Volumes/x");
        let long = "/Volumes/a long name/another long name/Downloads";
        assert_eq!(short_path(Path::new(long)), "…/another long name/Downloads");
        assert!(short_path(Path::new(&format!("/{}", "é".repeat(60)))).ends_with("éé"));
    }

    #[test]
    fn hidden_characters() {
        assert_eq!(printable("a\tb\u{202e}gpj.exe"), "a_b_gpj.exe");
        assert_eq!(printable("ação 日本"), "ação 日本");
    }
}
