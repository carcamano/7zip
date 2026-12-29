// engine/error.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

use std::path::PathBuf;

pub type Result<T> = std::result::Result<T, Error>;

/// Why an operation did not succeed. The window turns these into text for the user.
#[derive(Debug)]
pub enum Error {
    /// The file at this path is not a working 7-Zip program.
    NotSevenZip(PathBuf),
    /// `7zz` could not be started.
    Start(std::io::Error),
    Cancelled,
    PasswordRequired,
    WrongPassword,
    /// Some encrypted items could not be read. `7zz` cannot tell a wrong password from damaged data.
    WrongPasswordOrDamaged(String),
    /// The text cannot be used as a password.
    InvalidPassword,
    /// `7zz` accepts only ASCII passwords of up to 99 characters for a new zip archive.
    InvalidZipPassword,
    /// The file is not an archive that `7zz` can read.
    NotArchive(String),
    /// The archive was read, but some data is damaged.
    Damaged(String),
    /// Some items could not be read or written for another reason, such as an unsupported
    /// method or a name that is too long.
    Incomplete(String),
    /// These selected items could not be extracted on their own.
    SelectionNotFound(Vec<String>),
    /// Two items to add have the same name.
    DuplicateName(String),
    /// The new archive would be created inside a folder that it contains.
    OutputInsideSource(PathBuf),
    /// The destination is a file, or it is an app or another bundle or a folder inside one.
    NotOrdinaryFolder(PathBuf),
    /// The new archive exists and replacing it was not confirmed.
    OutputExists(PathBuf),
    /// Any other failure that `7zz` reported.
    Failed(String),
    /// Replacing `item` failed and it could not be put back, so it was kept at `kept`.
    NotRestored {
        item: PathBuf,
        kept: PathBuf,
        error: std::io::Error,
    },
    /// A file system operation of this program failed.
    Io(PathBuf, std::io::Error),
}

impl Error {
    pub fn io(path: impl Into<PathBuf>) -> impl FnOnce(std::io::Error) -> Self {
        let path = path.into();
        move |error| Self::Io(path, error)
    }

    /// The messages of `7zz`, if it continued after a problem with some items.
    pub fn item_problems(&self) -> Option<&str> {
        match self {
            Self::WrongPasswordOrDamaged(detail)
            | Self::Damaged(detail)
            | Self::Incomplete(detail) => Some(detail),
            _ => None,
        }
    }
}

const ITEM_WRONG_PASSWORD: &str = "ERROR: Wrong password";
const ITEM_WRONG_PASSWORD_OR_DAMAGED: [&str; 3] = [
    ITEM_WRONG_PASSWORD,
    "ERROR: CRC Failed in encrypted file. Wrong password?",
    "ERROR: Data Error in encrypted file. Wrong password?",
];

/// Whether the password is wrong for all of the `encrypted` items. In a zip archive each item
/// has its own check of the password, so `7zz` can refuse one and read the others.
pub fn every_item_refused(stderr: &str, encrypted: usize) -> bool {
    let failed = stderr
        .lines()
        .filter(|line| ITEM_WRONG_PASSWORD_OR_DAMAGED.iter().any(|text| line.starts_with(text)));
    stderr.lines().any(|line| line.starts_with(ITEM_WRONG_PASSWORD)) && failed.count() >= encrypted
}

/// Works out what went wrong from the exit code and the error stream.
///
/// `7zz` exit codes: 0 no error, 1 warning, 2 error, 7 bad command line, 8 out of memory,
/// 255 stopped by the user or no answer to a question.
pub fn classify(code: Option<i32>, stderr: &str, password_given: bool) -> Error {
    // The messages come first in a line and a file name can only follow, so a file that is
    // called "Wrong password" is not mistaken for this error.
    const WRONG_PASSWORD: [&str; 2] = [
        "Cannot open encrypted archive. Wrong password?",
        "Headers Error in encrypted archive. Wrong password?",
    ];
    const DAMAGED: [&str; 11] = [
        "ERROR: CRC Failed",
        "ERROR: Data Error",
        "ERROR: Headers Error",
        "ERROR: Unavailable data",
        "ERROR: Unexpected end of data",
        "ERROR: There are some data after the end of the payload data",
        // These are about the archive and not about one item.
        "Headers Error",
        "Unavailable start of archive",
        "Unexpected end of archive",
        "Data Error",
        "CRC Error",
    ];
    let has = |prefix: &str| stderr.lines().any(|line| line.starts_with(prefix));

    if code == Some(255) && !password_given {
        return Error::PasswordRequired;
    }
    if WRONG_PASSWORD.iter().any(|message| has(message))
        // The list command puts the archive name before the message.
        || stderr.lines().any(|line| {
            line.starts_with("ERROR: ")
                && line.ends_with(" : Cannot open encrypted archive. Wrong password?")
        })
    {
        return if password_given { Error::WrongPassword } else { Error::PasswordRequired };
    }
    let detail = summarize(stderr);
    if has("Cannot open the file as archive")
        || has("Open ERROR: Cannot open the file as [")
        || stderr.lines().any(|line| {
            line.starts_with("ERROR: ") && line.ends_with(" : Cannot open the file as archive")
        })
    {
        return Error::NotArchive(detail);
    }
    let end: Vec<&str> = stderr.lines().skip_while(|line| !is_end_of_run(line)).collect();
    if !end.is_empty() {
        return Error::Failed(summarize(&end.join("\n")));
    }
    if code == Some(2) {
        if ITEM_WRONG_PASSWORD_OR_DAMAGED.iter().any(|message| has(message)) {
            return if password_given {
                Error::WrongPasswordOrDamaged(detail)
            } else {
                Error::PasswordRequired
            };
        }
        if DAMAGED.iter().any(|message| has(message)) {
            return Error::Damaged(detail);
        }
        if has("ERROR: ") {
            return Error::Incomplete(detail);
        }
    }
    if detail.is_empty() {
        let code = code.map_or("a signal".to_owned(), |code| format!("code {code}"));
        return Error::Failed(format!("7zz stopped with {code}."));
    }
    Error::Failed(detail)
}

/// Whether `7zz` stopped the whole run with this message, so later items are missing too.
///
/// It then prints the system error, or the absolute path of the archive, directly after the
/// prefix. A message about one item has a text of its own there.
fn is_end_of_run(line: &str) -> bool {
    const MESSAGES: [&str; 9] = [
        "errno=",
        "E_",
        "STG_E_",
        "CLASS_E_",
        "Can't allocate required memory",
        "Memory usage limit was exceeded",
        "Internal Error",
        "System ERROR:",
        "/",
    ];
    let message = line.strip_prefix("ERROR: ").unwrap_or(line);
    // An unknown system error has eight digits. An unknown error of an item has fewer.
    let is_code = |code: &str| code.len() == 8 && code.bytes().all(|b| b.is_ascii_hexdigit());
    line.trim_end() == "ERROR:"
        || MESSAGES.iter().any(|text| message.starts_with(text))
        || message.strip_prefix("Error #").is_some_and(is_code)
}

/// Keeps the first lines of a message; one damaged archive can produce thousands.
pub fn summarize(text: &str) -> String {
    const MAX_LINES: usize = 12;
    let mut lines = text.lines().map(str::trim).filter(|line| !line.is_empty());
    let mut summary: Vec<&str> = lines.by_ref().take(MAX_LINES).collect();
    let more = lines.count();
    let note = format!("… and {more} more lines");
    if more > 0 {
        summary.push(&note);
    }
    summary.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_errors() {
        assert!(matches!(classify(Some(255), "Break signaled", false), Error::PasswordRequired));
        let wrong = "ERROR: Wrong password : a.txt";
        assert!(matches!(classify(Some(2), wrong, true), Error::WrongPasswordOrDamaged(_)));
        assert!(matches!(classify(Some(2), wrong, false), Error::PasswordRequired));
        let list = "ERROR: /tmp/a.7z : Cannot open encrypted archive. Wrong password?";
        assert!(matches!(classify(Some(2), list, true), Error::WrongPassword));
        let test = "ERROR: /tmp/a.7z\nCannot open encrypted archive. Wrong password?";
        assert!(matches!(classify(Some(2), test, true), Error::WrongPassword));
    }

    #[test]
    fn damaged_or_wrong_password() {
        for problem in ["CRC Failed", "Data Error"] {
            let text = format!("ERROR: {problem} in encrypted file. Wrong password? : a.txt");
            let error = classify(Some(2), &text, true);
            assert!(matches!(error, Error::WrongPasswordOrDamaged(detail) if detail == text));
            assert!(matches!(classify(Some(2), &text, false), Error::PasswordRequired));
        }
    }

    #[test]
    fn a_password_is_wrong_only_if_every_item_is_refused() {
        let wrong = "ERROR: Wrong password : a\n";
        let damaged = "ERROR: CRC Failed in encrypted file. Wrong password? : b\n";
        assert!(every_item_refused(wrong, 1));
        assert!(!every_item_refused(wrong, 2));
        assert!(every_item_refused(&format!("{wrong}{damaged}"), 2));
        assert!(!every_item_refused(damaged, 1));
    }

    #[test]
    fn only_data_errors_are_damage() {
        for text in ["ERROR: Unexpected end of data : a", "ERRORS:\nUnexpected end of archive"] {
            assert!(matches!(classify(Some(2), text, false), Error::Damaged(_)), "{text}");
        }
        for text in [
            "ERROR: Unsupported Method : Data Error",
            "ERROR: Cannot open output file : errno=63 : File name too long : data/a",
        ] {
            assert!(matches!(classify(Some(2), text, false), Error::Incomplete(_)), "{text}");
        }
    }

    #[test]
    fn a_stopped_run_is_not_a_problem_with_some_items() {
        for end in [
            "ERROR: errno=27 : File too large",
            "ERROR: Can't allocate required memory!",
            "ERROR: E_FAIL : Unspecified error",
            "ERROR: Error #80004005",
            "ERROR:\nsome exception",
            "System ERROR:\nerrno=28 : No space left on device",
            "ERROR: /tmp/a.zip\n\nerrno=5 : Input/output error",
        ] {
            for before in [
                "",
                "ERROR: CRC Failed : a\n",
                "ERROR: Wrong password : a\n",
                "ERROR: Unsupported Method : a\n",
            ] {
                let error = classify(Some(2), &format!("{before}\n{end}\n"), true);
                let Error::Failed(detail) = error else { panic!("{before}{end}: {error:?}") };
                assert!(detail.starts_with(end.lines().next().unwrap()), "{detail}");
            }
        }
        let item = "ERROR: Error #10 : errno=27";
        assert!(matches!(classify(Some(2), item, true), Error::Incomplete(_)));
        let item = "ERROR: CRC Failed : a";
        assert!(matches!(classify(Some(8), item, true), Error::Failed(_)));
    }

    #[test]
    fn a_file_name_does_not_look_like_a_password_error() {
        let text = "ERROR: CRC Failed : Wrong password";
        assert!(matches!(classify(Some(2), text, true), Error::Damaged(_)));
    }

    #[test]
    fn other_errors() {
        let text = "ERROR: /tmp/a : Cannot open the file as archive";
        assert!(matches!(classify(Some(2), text, false), Error::NotArchive(_)));
        let text = "ERROR: a.7z : a.7z\nOpen ERROR: Cannot open the file as [7z] archive";
        assert!(matches!(classify(Some(2), text, false), Error::NotArchive(_)));
        assert!(matches!(classify(Some(8), "", false), Error::Failed(text) if text.contains('8')));
        assert!(matches!(classify(None, "", true), Error::Failed(_)));
    }

    #[test]
    fn long_messages_are_cut() {
        let text = "ERROR: CRC Failed : a\n".repeat(100);
        assert_eq!(summarize(&text).lines().count(), 13);
        assert!(summarize(&text).ends_with("and 88 more lines"));
    }
}
