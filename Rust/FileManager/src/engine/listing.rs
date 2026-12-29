// engine/listing.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Opens an archive with `7zz l -slt` and reads the technical listing.
//!
//! The listing has a part for the archive, which starts with `--`, then a line of ten
//! hyphens, and then a block of `Name = value` lines for each item. A value with several
//! lines, such as a comment, is written between a line `{` and a line `}`.
//!
//! The listing is only information for the window. An archive can contain text that imitates
//! it, so extraction does not trust it: see the `links` and `merge` modules.

use std::path::{Path, PathBuf};

use super::error::summarize;
use super::{CancelToken, Engine, Error, Password, Result, command, process};

/// One file, folder or link in an archive.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Entry {
    /// The path as `7zz` prints it. A line break in a name is shown as `_`.
    pub path: String,
    pub is_dir: bool,
    /// The archive says that this item is a symbolic link.
    pub is_link: bool,
    /// Where the link points, if the format stores it as a property. Zip and 7z store it as
    /// the contents of the item.
    pub link_target: Option<String>,
    pub encrypted: bool,
    pub size: Option<u64>,
    pub packed: Option<u64>,
    /// Local time, `YYYY-MM-DD hh:mm:ss`.
    pub modified: String,
}

/// An open archive.
#[derive(Clone, Debug, Default)]
pub struct Archive {
    /// Always absolute.
    pub path: PathBuf,
    /// The format, such as `7z` or `zip`.
    pub format: String,
    pub entries: Vec<Entry>,
    /// Problems that did not prevent `7zz` from reading at least a part of the list.
    pub problems: String,
}

impl Archive {
    /// Whether an operation on the contents needs a password.
    pub fn is_encrypted(&self) -> bool {
        self.entries.iter().any(|entry| entry.encrypted)
    }
}

impl Engine {
    pub fn open(
        &self,
        path: &Path,
        password: Option<&Password>,
        cancel: &CancelToken,
    ) -> Result<Archive> {
        let path = std::path::absolute(path).map_err(Error::io(path))?;
        let path = first_volume(&path);
        std::fs::File::open(&path).map_err(Error::io(&path))?;
        let mut parser = ListingParser::default();
        let args = command::list(&path);
        let outcome =
            process::run(&self.program, &args, password, cancel, |bytes| parser.feed(bytes))?;
        let mut archive = parser.finish();
        archive.path = path;
        let stderr = summarize(&outcome.stderr);
        if let Err(error) = outcome.into_result() {
            // 7zz can list a part of a damaged archive. That part is useful.
            if !matches!(error, Error::Damaged(_) | Error::Failed(_)) || archive.entries.is_empty()
            {
                return Err(error);
            }
        }
        if !stderr.is_empty() {
            if !archive.problems.is_empty() {
                archive.problems.push('\n');
            }
            archive.problems.push_str(&stderr);
        }
        Ok(archive)
    }
}

/// For a later part of a set such as `name.7z.002`, returns the first part if it exists.
fn first_volume(path: &Path) -> PathBuf {
    let number = path.extension().and_then(|text| text.to_str()).unwrap_or_default();
    if number.len() >= 3 && number.bytes().all(|byte| byte.is_ascii_digit()) {
        let first = path.with_extension(format!("{:0width$}", 1, width = number.len()));
        if first.is_file() {
            return first;
        }
    }
    path.to_owned()
}

#[derive(Default, PartialEq)]
enum Section {
    /// Text before the archive properties.
    #[default]
    Start,
    Archive,
    /// Messages after a line such as `ERRORS:`, up to the next property.
    Messages,
    Entries,
}

#[derive(Default)]
struct ListingParser {
    line: Vec<u8>,
    section: Section,
    archive: Archive,
    /// The last line was `Name = ` without a value.
    empty_value: bool,
    in_braces: bool,
    /// The value in the braces is an error or a warning about the archive.
    value_is_problem: bool,
    /// The block of an item is open, so more of its properties can follow.
    in_entry: bool,
}

impl ListingParser {
    fn feed(&mut self, bytes: &[u8]) {
        let mut rest = bytes;
        while let Some(end) = rest.iter().position(|byte| *byte == b'\n') {
            self.line.extend_from_slice(&rest[..end]);
            let line = std::mem::take(&mut self.line);
            self.take_line(&String::from_utf8_lossy(&line));
            rest = &rest[end + 1..];
        }
        self.line.extend_from_slice(rest);
    }

    fn finish(mut self) -> Archive {
        if !self.line.is_empty() {
            let line = std::mem::take(&mut self.line);
            self.take_line(&String::from_utf8_lossy(&line));
        }
        self.archive
    }

    fn take_line(&mut self, line: &str) {
        if self.in_braces {
            self.in_braces = line != "}";
            if self.in_braces && self.value_is_problem {
                self.add_problem(line);
            }
            return;
        }
        if std::mem::take(&mut self.empty_value) && line == "{" {
            self.in_braces = true;
            return;
        }
        if self.section == Section::Entries {
            self.take_entry_line(line);
            return;
        }
        match line {
            // An archive inside another one, such as the parts of a set, has its own block.
            "--" => self.section = Section::Archive,
            "----------" => self.section = Section::Entries,
            "ERRORS:" | "WARNINGS:" if self.section != Section::Start => {
                self.section = Section::Messages;
            }
            _ if self.section == Section::Start => {}
            _ => {
                if let Some((name, value)) = line.split_once(" = ") {
                    self.section = Section::Archive;
                    self.empty_value = value.is_empty();
                    self.value_is_problem = matches!(name, "ERROR" | "WARNING");
                    if name == "Type" {
                        self.archive.format = value.to_owned();
                    } else if self.value_is_problem {
                        self.add_problem(value);
                    }
                } else if self.section == Section::Messages || line.starts_with("Open WARNING") {
                    self.add_problem(line);
                }
            }
        }
    }

    fn add_problem(&mut self, text: &str) {
        if !text.is_empty() {
            if !self.archive.problems.is_empty() {
                self.archive.problems.push('\n');
            }
            self.archive.problems.push_str(text);
        }
    }

    fn take_entry_line(&mut self, line: &str) {
        let Some((name, value)) = line.split_once(" = ") else {
            self.in_entry &= !line.is_empty();
            return;
        };
        self.empty_value = value.is_empty();
        self.value_is_problem = false;
        if name == "Path" && !self.in_entry {
            self.in_entry = true;
            self.archive.entries.push(Entry { path: value.to_owned(), ..Entry::default() });
            return;
        }
        if !self.in_entry {
            return;
        }
        let Some(entry) = self.archive.entries.last_mut() else { return };
        match name {
            "Size" => entry.size = value.parse().ok(),
            "Packed Size" => entry.packed = value.parse().ok(),
            "Modified" => entry.modified = value.chars().take(19).collect(),
            "Folder" => entry.is_dir |= value == "+",
            "Encrypted" => entry.encrypted = value == "+",
            "Symbolic Link" if !value.is_empty() => {
                entry.is_link = true;
                entry.link_target = Some(value.to_owned());
            }
            // `D drwxr-xr-x`, `A lrwxr-xr-x`, ` -rw-r--r--` or only one of both parts.
            "Attributes" | "Mode" => {
                for word in value.split_whitespace() {
                    let unix = word.len() == 10 && word[1..].starts_with(['r', '-']);
                    entry.is_link |= unix && word.starts_with('l');
                    entry.is_dir |= if unix {
                        word.starts_with('d')
                    } else {
                        name == "Attributes" && word.contains('D')
                    };
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "\
\n7-Zip (z) 26.06\n\nListing archive: x.zip\n\n--\nPath = x.zip\nType = zip\n\
Physical Size = 2173\nComment = \n{\nPath = not an item\n----------\n}\n\n----------\n\
Path = src\nFolder = +\nSize = 0\nPacked Size = 0\nModified = 2026-12-28 21:20:46.1467951\n\
Attributes = D drwxr-xr-x\nEncrypted = -\nComment = \nCRC = \n\n\
Path = src/a = b.txt\nFolder = -\nSize = 6\nPacked Size = 5\nModified = 2026-12-28 21:20:46\n\
Attributes =  -rw-r--r--\nEncrypted = +\nComment = \n{\n\nPath = fake\n}\n\n\
Path = src/link\nFolder = -\nSize = 11\nPacked Size = \nAttributes = A lrwxr-xr-x\n\n\
Path = tarlink \nMode = lrwxr-xr-x\nSymbolic Link = ld/deep.txt\nHard Link = \n\n\
Warnings: 1\n";

    fn parse(text: &str, piece: usize) -> Archive {
        let mut parser = ListingParser::default();
        text.as_bytes().chunks(piece).for_each(|bytes| parser.feed(bytes));
        parser.finish()
    }

    #[test]
    fn reads_items() {
        for piece in [1, 7, 100_000] {
            let archive = parse(SAMPLE, piece);
            assert_eq!(archive.format, "zip");
            assert_eq!(archive.problems, "");
            let paths: Vec<&str> = archive.entries.iter().map(|e| e.path.as_str()).collect();
            assert_eq!(paths, ["src", "src/a = b.txt", "src/link", "tarlink "]);
            let [dir, file, link, tar_link] = &archive.entries[..] else { panic!() };
            assert!(dir.is_dir && !dir.is_link);
            assert_eq!((file.size, file.packed), (Some(6), Some(5)));
            assert_eq!(file.modified, "2026-12-28 21:20:46");
            assert_eq!(dir.modified, "2026-12-28 21:20:46");
            assert!(file.encrypted && !file.is_dir && !file.is_link);
            assert!(link.is_link && link.link_target.is_none() && link.packed.is_none());
            assert_eq!(tar_link.link_target.as_deref(), Some("ld/deep.txt"));
            assert!(archive.is_encrypted());
        }
    }

    #[test]
    fn reads_problems() {
        let text = "--\nPath = a.zip\nType = zip\nWARNINGS:\nThere are data after the end of \
                    archive\nPhysical Size = 1\nERROR = \n{\nUnexpected end\n}\n\n----------\n\
                    Path = a\nSize = 1\n";
        let archive = parse(text, 9);
        assert_eq!(archive.problems, "There are data after the end of archive\nUnexpected end");
        assert_eq!(archive.entries.len(), 1);
    }

    #[test]
    fn the_inner_archive_of_a_set_counts() {
        let text = "--\nPath = a.7z.001\nType = Split\n----\nPath = a.7z\nSize = 9\n--\n\
                    Path = a.7z\nType = 7z\n\n----------\nPath = a\n";
        let archive = parse(text, 100);
        assert_eq!(archive.format, "7z");
        assert_eq!(archive.entries.len(), 1);
    }

    #[test]
    fn windows_attributes() {
        let archive =
            parse("--\n----------\nPath = d\nAttributes = RD\n\nPath = f\nAttributes = RA\n", 50);
        assert!(archive.entries[0].is_dir && !archive.entries[1].is_dir);
    }
}
