// engine/progress.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Reads the progress line of `7zz`.
//!
//! `7zz` prints a text such as ` 12% 34 - folder/name` and later erases it with backspace
//! characters before it prints the next one.

/// How far an operation has got.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Progress {
    /// `None` while the total size is not known.
    pub percent: Option<u8>,
    pub files: Option<u64>,
    /// The item in work. `7zz` can shorten long names.
    pub name: String,
}

#[derive(Default)]
pub struct ProgressParser {
    pending: Vec<u8>,
}

impl ProgressParser {
    /// Takes the next piece of output and returns the latest progress in it.
    pub fn feed(&mut self, bytes: &[u8]) -> Option<Progress> {
        // Only an unfinished text is kept; the limit protects against unexpected output.
        const MAX_PENDING: usize = 4096;
        let mut latest = None;
        for &byte in bytes {
            match byte {
                0x08 | b'\n' | b'\r' => {
                    latest = parse(&self.pending).or(latest);
                    self.pending.clear();
                }
                _ if self.pending.len() < MAX_PENDING => self.pending.push(byte),
                _ => {}
            }
        }
        // 7zz flushes after each text, so the rest is normally complete. If it is not, the
        // next piece corrects it.
        parse(&self.pending).or(latest)
    }
}

fn parse(text: &[u8]) -> Option<Progress> {
    let text = String::from_utf8_lossy(text);
    let text = text.trim_start();
    let digits = text.find(|c: char| !c.is_ascii_digit())?;
    let number = &text[..digits];
    let rest = &text[digits..];
    let (percent, rest) = if let Some(rest) = rest.strip_prefix('%') {
        (Some(number.parse::<u64>().ok()?.min(100) as u8), rest)
    } else {
        // Megabytes done, used while the total is unknown.
        number.parse::<u64>().ok()?;
        (None, rest.strip_prefix('M')?)
    };
    let mut progress = Progress { percent, ..Progress::default() };
    let mut rest = rest.trim_start();
    let word_end = rest.find(' ').unwrap_or(rest.len());
    if let Ok(files) = rest[..word_end].parse() {
        progress.files = Some(files);
        rest = rest[word_end..].trim_start();
    }
    // One word for the operation, such as "-", "T" or "+", and then the name.
    if let Some((_, name)) = rest.split_once(' ') {
        progress.name = name.trim_start().to_owned();
    }
    Some(progress)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(text: &str) -> Option<Progress> {
        ProgressParser::default().feed(text.as_bytes())
    }

    #[test]
    fn reads_percent_files_and_name() {
        let progress = feed(" 12% 34 - folder/a file.txt").unwrap();
        assert_eq!(progress.percent, Some(12));
        assert_eq!(progress.files, Some(34));
        assert_eq!(progress.name, "folder/a file.txt");
        assert_eq!(feed("100%").unwrap().percent, Some(100));
        assert_eq!(feed("  5% T a").unwrap().name, "a");
    }

    #[test]
    fn unknown_total() {
        let progress = feed("  7M Scan  /tmp/x").unwrap();
        assert_eq!((progress.percent, progress.name.as_str()), (None, "/tmp/x"));
    }

    #[test]
    fn latest_text_wins_and_erasing_is_ignored() {
        let text = "  0%\u{8}\u{8}\u{8}\u{8}    \u{8}\u{8}\u{8}\u{8} 40% 2 + b";
        assert_eq!(feed(text).unwrap().percent, Some(40));
        assert_eq!(feed("  9%\u{8}\u{8}\u{8}\u{8}    \u{8}\u{8}").unwrap().percent, Some(9));
    }

    #[test]
    fn text_in_two_pieces() {
        let mut parser = ProgressParser::default();
        parser.feed(b" 1");
        assert_eq!(parser.feed(b"7% 3 - a").unwrap().percent, Some(17));
    }

    #[test]
    fn other_text_is_not_progress() {
        assert_eq!(feed("Everything is Ok"), None);
        assert_eq!(feed(""), None);
        assert_eq!(feed("12"), None);
    }
}
