// tests/archives.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Tests with the installed `7zz` program. They fail if it is not installed.

use std::ffi::OsString;
use std::fs::{self, Permissions};
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use sevenzip_mac_gui::engine::*;

const ODD_NAMES: [&str; 9] = [
    "-dash",
    "@at",
    "st*r?",
    "new\nline",
    "ação.txt",
    "\"quoted\"",
    "trailing ",
    "日本語",
    "back\\slash",
];

/// A new directory that is removed at the end of the test.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Self {
        static NUMBER: AtomicUsize = AtomicUsize::new(0);
        let name = format!(
            "7zip-mac-gui-test-{}-{}",
            std::process::id(),
            NUMBER.fetch_add(1, Ordering::Relaxed)
        );
        let path = std::env::temp_dir().canonicalize().unwrap().join(name);
        fs::create_dir(&path).unwrap();
        Self(path)
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn write(&self, name: &str, contents: impl AsRef<[u8]>) -> PathBuf {
        let path = self.path(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, contents).unwrap();
        path
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Fixed answers to the questions of an extraction.
struct Answers {
    policy: Option<ConflictPolicy>,
    keep_damaged: bool,
    asked: Vec<PathBuf>,
    /// The error of the last question about incomplete items.
    problem: Option<Error>,
}

impl Decisions for Answers {
    fn conflicts(&mut self, paths: &[PathBuf]) -> Option<ConflictPolicy> {
        self.asked = paths.to_vec();
        self.policy
    }

    fn keep_damaged(&mut self, error: Error) -> bool {
        self.problem = Some(error);
        self.keep_damaged
    }
}

fn answers(policy: Option<ConflictPolicy>) -> Answers {
    Answers { policy, keep_damaged: false, asked: Vec::new(), problem: None }
}

fn engine() -> Engine {
    find_installed().expect("these tests need an installed 7zz").0
}

fn password(text: &str) -> Option<Password> {
    Some(Password::new(text).unwrap())
}

fn no_cancel() -> CancelToken {
    CancelToken::default()
}

fn request(sources: Vec<PathBuf>, output: PathBuf) -> CreateRequest {
    let format = if output.extension().unwrap() == "zip" { Format::Zip } else { Format::SevenZip };
    CreateRequest {
        sources,
        output,
        format,
        level: 1,
        password: None,
        hide_names: false,
        replace: false,
    }
}

fn create(request: &CreateRequest) {
    assert_eq!(engine().create(request, &no_cancel(), |_| {}).unwrap(), "");
}

fn open(path: &Path) -> Archive {
    engine().open(path, None, &no_cancel()).unwrap()
}

fn extract(archive: &Archive, selection: Selection, destination: &Path) -> Result<ExtractSummary> {
    let request =
        ExtractRequest { archive, password: None, selection, destination: destination.to_owned() };
    engine().extract(&request, &mut answers(None), &no_cancel(), |_| {})
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .unwrap()
        .map(|item| item.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    names
}

/// Runs a tool that is part of macOS.
fn tool(program: &str, args: &[&std::ffi::OsStr]) -> bool {
    Command::new(program).args(args).output().unwrap().status.success()
}

macro_rules! tool {
    ($program:expr, $($arg:expr),+) => {
        tool($program, &[$(std::ffi::OsStr::new($arg)),+])
    };
}

/// One header of a tar archive. This allows contents that no archiver would write.
fn tar_item(name: &str, kind: u8, link: &str, contents: &[u8]) -> Vec<u8> {
    let mut block = vec![0u8; 512];
    let mut put =
        |at: usize, text: &str| block[at..at + text.len()].copy_from_slice(text.as_bytes());
    put(0, name);
    put(100, "0000755");
    put(108, "0000000");
    put(116, "0000000");
    put(124, &format!("{:011o}", contents.len()));
    put(136, "14000000000");
    put(148, "        ");
    put(157, link);
    put(257, "ustar");
    put(263, "00");
    block[156] = kind;
    let sum: u32 = block.iter().map(|byte| u32::from(*byte)).sum();
    block[148..155].copy_from_slice(format!("{sum:06o}\0").as_bytes());
    block.extend_from_slice(contents);
    block.resize(block.len().next_multiple_of(512), 0);
    block
}

fn tar(items: &[Vec<u8>]) -> Vec<u8> {
    let mut out = items.concat();
    out.resize(out.len() + 1024, 0);
    out
}

#[test]
fn create_open_and_extract_everything() {
    for extension in ["7z", "zip"] {
        let temp = Temp::new();
        for name in ODD_NAMES {
            temp.write(&format!("in/{name}"), name);
        }
        temp.write("in/folder/deep/file", "deep");
        fs::create_dir(temp.path("in/empty")).unwrap();
        // The names are also used directly, not only as contents of a folder.
        let mut sources: Vec<PathBuf> =
            ODD_NAMES.iter().map(|name| temp.path("in").join(name)).collect();
        sources.push(temp.path("in/folder"));
        sources.push(temp.path("in/empty"));
        let output = temp.path(&format!("-new archive.{extension}"));
        create(&request(sources, output.clone()));

        let archive = open(&output);
        assert_eq!(archive.format, extension);
        assert_eq!(archive.problems, "");
        assert!(!archive.is_encrypted());
        assert_eq!(archive.entries.iter().filter(|entry| !entry.is_dir).count(), 10);

        let out = temp.path("out/new folder");
        let summary = extract(&archive, Selection::Everything, &out).unwrap();
        assert_eq!(summary.merge, MergeReport::default());
        assert_eq!(names(&out), names(&temp.path("in")));
        for name in ODD_NAMES {
            assert_eq!(fs::read_to_string(out.join(name)).unwrap(), name);
        }
        assert_eq!(fs::read_to_string(out.join("folder/deep/file")).unwrap(), "deep");
        // Nothing is left from the private directory.
        assert_eq!(names(&temp.path("out")), ["new folder"]);
        assert_eq!(names(&temp.0).len(), 3);
    }
}

#[test]
fn levels_change_the_size() {
    let temp = Temp::new();
    let text = (0..60_000).map(|n| format!("line {}\n", n * 7919 % 10_007)).collect::<String>();
    let source = temp.write("text", text);
    for format in ["7z", "zip"] {
        let sizes = [0, 1, 9].map(|level| {
            let output = temp.path(&format!("{level}.{format}"));
            create(&CreateRequest { level, ..request(vec![source.clone()], output.clone()) });
            fs::metadata(output).unwrap().len()
        });
        assert!(sizes[0] > sizes[1] && sizes[1] > sizes[2], "{format}: {sizes:?}");
    }
}

#[test]
fn extract_only_the_selected_items() {
    for extension in ["7z", "zip"] {
        let temp = Temp::new();
        for name in ODD_NAMES {
            temp.write(&format!("top/sub/{name}"), name);
        }
        temp.write("top/sub/folder/inner", "x");
        temp.write("top/sub/folder2/no", "x");
        temp.write("top/sub/ST*R?x", "x");
        temp.write("top/other", "x");
        symlink("folder/inner", temp.path("top/sub/link")).unwrap();
        let output = temp.path(&format!("a.{extension}"));
        create(&request(vec![temp.path("top")], output.clone()));
        let archive = open(&output);

        let wanted = ["-dash", "@at", "st*r?", "ação.txt", "\"quoted\"", "folder", "link"];
        let items = |names: &[&str]| Selection::Items {
            folder: "top/sub".into(),
            paths: names.iter().map(|name| format!("top/sub/{name}")).collect(),
        };
        let out = temp.path("out");
        extract(&archive, items(&wanted), &out).unwrap();
        let mut expected = wanted.map(String::from);
        expected.sort();
        assert_eq!(names(&out), expected);
        assert_eq!(fs::read_to_string(out.join("link")).unwrap(), "x");

        // 7zz lists a line break as "_", so this item cannot be named. That is an error and
        // not an empty result.
        let result = extract(&archive, items(&["new_line"]), &temp.path("out2"));
        assert!(matches!(result, Err(Error::SelectionNotFound(names)) if names.len() == 1));
        assert!(!temp.path("out2").exists());
    }
}

/// A program that writes its arguments to a file and then becomes the real `7zz`.
fn recording_engine(temp: &Temp) -> (Engine, PathBuf) {
    let log = temp.path("arguments.log");
    let real = engine().program;
    let script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$@\" >> '{}'\nenv >> '{}'\nexec '{}' \"$@\"\n",
        log.display(),
        log.display(),
        real.display()
    );
    let program = temp.write("bin/7zz", script);
    fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();
    (Engine { program }, log)
}

#[test]
fn passwords() {
    // The first case has hidden names. Only 7z accepts other characters than ASCII.
    let cases = [("7z", "sénha \"x' $HOME", true), ("7z", "p w", false), ("zip", "p w\"'", false)];
    for (extension, secret, hide_names) in cases {
        let temp = Temp::new();
        temp.write("in/secret name.txt", "contents");
        symlink("secret name.txt", temp.path("in/link")).unwrap();
        let output = temp.path(&format!("a.{extension}"));
        let (engine, log) = recording_engine(&temp);
        let request = CreateRequest {
            password: password(secret),
            hide_names,
            ..request(vec![temp.path("in")], output.clone())
        };
        engine.create(&request, &no_cancel(), |_| {}).unwrap();

        // The normal command line of 7zz gives the same result, so the password is correct
        // and not, for example, empty or cut.
        let real = find_installed().unwrap().0.program;
        let mut check = OsString::from("-p");
        check.push(secret);
        assert!(tool(real.to_str().unwrap(), &["t".as_ref(), &check, output.as_ref()]));
        assert!(!tool!(real.to_str().unwrap(), "t", "-pwrong", &output));

        let no_password = engine.open(&output, None, &no_cancel());
        let wrong = password("wrong");
        if hide_names {
            assert!(matches!(no_password, Err(Error::PasswordRequired)));
            let result = engine.open(&output, wrong.as_ref(), &no_cancel());
            assert!(matches!(result, Err(Error::WrongPassword)));
            let bytes = fs::read(&output).unwrap();
            assert!(!bytes.windows(6).any(|part| part == b"s\0e\0c\0"));
        } else {
            assert!(no_password.unwrap().is_encrypted());
        }

        let secret_password = password(secret);
        let archive = engine.open(&output, secret_password.as_ref(), &no_cancel()).unwrap();
        assert!(archive.is_encrypted());

        let test =
            |password: Option<&Password>| engine.test(&archive, password, &no_cancel(), |_| {});
        assert_eq!(test(secret_password.as_ref()).unwrap(), "");
        // Without hidden names, 7z has nothing to check a password with except the data.
        let is_refusal = |error: &Error| match error {
            Error::WrongPassword => hide_names || extension == "zip",
            Error::WrongPasswordOrDamaged(_) => !hide_names && extension == "7z",
            _ => false,
        };
        assert!(is_refusal(&test(wrong.as_ref()).unwrap_err()));
        assert!(matches!(test(None), Err(Error::PasswordRequired)));

        let extract = |password: Option<Password>| {
            let request = ExtractRequest {
                archive: &archive,
                password,
                selection: Selection::Everything,
                destination: temp.path("out"),
            };
            engine.extract(&request, &mut answers(None), &no_cancel(), |_| {})
        };
        assert!(matches!(extract(None), Err(Error::PasswordRequired)));
        let error = extract(wrong).unwrap_err();
        // A few random bytes can look like data. Then the question was answered with no.
        assert!(is_refusal(&error) || (extension == "7z" && matches!(error, Error::Cancelled)));
        assert!(!temp.path("out").exists());
        extract(secret_password).unwrap();
        // Reading through the link also proves that its target was decrypted.
        assert_eq!(fs::read_to_string(temp.path("out/in/link")).unwrap(), "contents");

        let log = fs::read_to_string(log).unwrap();
        for command in ["a", "l", "t", "x"] {
            assert!(log.lines().any(|line| line == command), "{command} was not used");
        }
        assert!(!log.contains(secret), "the password is in the arguments or the environment");
    }
}

#[test]
fn damaged_archives() {
    let temp = Temp::new();
    temp.write("in/a", "first".repeat(1000));
    temp.write("in/b", "second".repeat(1000));
    let output = temp.path("a.zip");
    create(&CreateRequest { level: 0, ..request(vec![temp.path("in")], output.clone()) });
    let good = fs::read(&output).unwrap();
    let at = good.windows(6).position(|part| part == b"second").unwrap();
    let mut bad = good.clone();
    bad[at] = b'X';
    fs::write(&output, &bad).unwrap();

    let archive = open(&output);
    let result = engine().test(&archive, None, &no_cancel(), |_| {});
    assert!(
        matches!(&result, Err(Error::Damaged(text)) if text.contains("CRC Failed")),
        "{result:?}"
    );

    let request = ExtractRequest {
        archive: &archive,
        password: None,
        selection: Selection::Everything,
        destination: temp.path("out"),
    };
    let mut decisions = answers(None);
    let result = engine().extract(&request, &mut decisions, &no_cancel(), |_| {});
    assert!(matches!(result, Err(Error::Cancelled)));
    assert!(!temp.path("out").exists());

    decisions.keep_damaged = true;
    let summary = engine().extract(&request, &mut decisions, &no_cancel(), |_| {}).unwrap();
    assert!(summary.damaged.contains("CRC Failed"));
    assert_eq!(fs::read(temp.path("out/in/a")).unwrap(), fs::read(temp.path("in/a")).unwrap());

    fs::write(&output, &good[..good.len() / 2]).unwrap();
    match engine().open(&output, None, &no_cancel()) {
        Ok(archive) => assert_ne!(archive.problems, ""),
        Err(error) => assert!(matches!(error, Error::NotArchive(_) | Error::Damaged(_))),
    }
    let text = temp.write("not an archive.7z", "plain text");
    assert!(matches!(engine().open(&text, None, &no_cancel()), Err(Error::NotArchive(_))));
    assert!(matches!(engine().open(&temp.path("none"), None, &no_cancel()), Err(Error::Io(..))));
}

#[test]
fn damaged_encrypted_archives_with_the_right_password() {
    for extension in ["7z", "zip"] {
        let temp = Temp::new();
        temp.write("in/a", "first".repeat(1000));
        temp.write("in/b", "second".repeat(1000));
        symlink("a", temp.path("in/link")).unwrap();
        let output = temp.path(&format!("a.{extension}"));
        create(&CreateRequest {
            level: 0,
            password: password("right"),
            ..request(vec![temp.path("in")], output.clone())
        });
        // Without compression the first file fills the start of the archive.
        let mut bytes = fs::read(&output).unwrap();
        bytes[1000] ^= 0xff;
        fs::write(&output, bytes).unwrap();

        let archive = open(&output);
        let right = password("right");
        let result = engine().test(&archive, right.as_ref(), &no_cancel(), |_| {});
        assert!(
            matches!(&result, Err(Error::WrongPasswordOrDamaged(text))
                if text.contains("CRC Failed") && text.contains("in/a") && !text.contains("in/b")),
            "{result:?}"
        );

        let request = ExtractRequest {
            archive: &archive,
            password: right,
            selection: Selection::Everything,
            destination: temp.path("out"),
        };
        let mut decisions = answers(None);
        let result = engine().extract(&request, &mut decisions, &no_cancel(), |_| {});
        assert!(matches!(result, Err(Error::Cancelled)));
        assert!(matches!(decisions.problem, Some(Error::WrongPasswordOrDamaged(_))));
        assert!(!temp.path("out").exists());

        decisions.keep_damaged = true;
        let summary = engine().extract(&request, &mut decisions, &no_cancel(), |_| {}).unwrap();
        assert!(summary.damaged.contains("CRC Failed"));
        assert_eq!(fs::read(temp.path("out/in/b")).unwrap(), fs::read(temp.path("in/b")).unwrap());
        assert_eq!(fs::read_link(temp.path("out/in/link")).unwrap(), Path::new("a"));
    }
}

/// The places of the local and the central header of an item, as in the zip specification.
fn zip_headers(bytes: &[u8], name: &str) -> (usize, usize) {
    let find = |signature: &[u8], name_at: usize| {
        (0..bytes.len())
            .find(|at| {
                bytes[*at..].starts_with(signature)
                    && bytes[at + name_at..].starts_with(name.as_bytes())
            })
            .unwrap()
    };
    (find(b"PK\x03\x04", 30), find(b"PK\x01\x02", 46))
}

/// Creates `new.zip` with the files `a` and `b`.
fn two_files(temp: &Temp, password: Option<Password>) -> PathBuf {
    let sources = ["a", "b"].map(|name| temp.write(name, name.repeat(1000)));
    let output = temp.path("new.zip");
    create(&CreateRequest { password, ..request(sources.into(), output.clone()) });
    output
}

#[test]
fn a_password_that_fails_for_one_item_does_not_block_the_others() {
    let salt = Temp::new();
    let output = two_files(&salt, password("right"));
    let mut bytes = fs::read(&output).unwrap();
    let (local, _) = zip_headers(&bytes, "a");
    let extra = usize::from(u16::from_le_bytes([bytes[local + 28], bytes[local + 29]]));
    bytes[local + 30 + "a".len() + extra] ^= 0xff; // The contents start with the salt.
    fs::write(&output, bytes).unwrap();

    let two = Temp::new();
    let output = two_files(&two, password("right"));
    let program = engine().program;
    let a = two.path("a");
    assert!(tool!(program.to_str().unwrap(), "a", "-pother", "-mem=AES256", &output, &a));

    for temp in [salt, two] {
        let archive = open(&temp.path("new.zip"));
        let test = |text| engine().test(&archive, password(text).as_ref(), &no_cancel(), |_| {});
        let result = test("right");
        assert!(
            matches!(&result, Err(Error::WrongPasswordOrDamaged(text))
                if text.contains("Wrong password : a") && !text.contains(": b")),
            "{result:?}"
        );
        assert!(matches!(test("wrong"), Err(Error::WrongPassword)));

        let mut decisions = answers(None);
        decisions.keep_damaged = true;
        let mut extract = |text, paths: &[&str], out: &str| {
            let request = ExtractRequest {
                archive: &archive,
                password: password(text),
                selection: Selection::Items {
                    folder: String::new(),
                    paths: paths.iter().map(|path| (*path).to_owned()).collect(),
                },
                destination: temp.path(out),
            };
            engine().extract(&request, &mut decisions, &no_cancel(), |_| {})
        };
        for paths in [&["a", "b"][..], &["b"]] {
            assert!(matches!(extract("wrong", paths, "out"), Err(Error::WrongPassword)));
        }
        assert!(matches!(extract("right", &["a"], "out"), Err(Error::WrongPassword)));
        assert!(!temp.path("out").exists());
        let summary = extract("right", &["a", "b"], "out").unwrap();
        assert!(summary.damaged.contains("Wrong password : a"));
        assert_eq!(fs::read(temp.path("out/b")).unwrap(), fs::read(temp.path("b")).unwrap());
        assert!(matches!(decisions.problem, Some(Error::WrongPasswordOrDamaged(_))));
    }
}

#[test]
fn an_unsupported_method_is_not_damage() {
    let temp = Temp::new();
    let output = two_files(&temp, None);
    let mut bytes = fs::read(&output).unwrap();
    let (local, central) = zip_headers(&bytes, "a");
    for at in [local + 8, central + 10] {
        bytes[at..at + 2].copy_from_slice(&77u16.to_le_bytes()); // Not in the specification.
    }
    fs::write(&output, bytes).unwrap();
    let archive = open(&output);
    let error = engine().test(&archive, None, &no_cancel(), |_| {}).unwrap_err();
    assert!(matches!(&error, Error::Incomplete(text) if text.contains("Unsupported Method : a")));
    assert!(!sevenzip_mac_gui::ui::text::error(&error).contains("damaged"));

    let request = ExtractRequest {
        archive: &archive,
        password: None,
        selection: Selection::Everything,
        destination: temp.path("out"),
    };
    let mut decisions = answers(None);
    decisions.keep_damaged = true;
    let summary = engine().extract(&request, &mut decisions, &no_cancel(), |_| {}).unwrap();
    assert!(summary.damaged.contains("Unsupported Method : a"));
    assert!(matches!(decisions.problem, Some(Error::Incomplete(_))));
    assert_eq!(fs::read(temp.path("out/b")).unwrap(), fs::read(temp.path("b")).unwrap());
}

#[test]
fn an_extraction_that_stops_early_leaves_nothing_behind() {
    let temp = Temp::new();
    for name in ["f1", "f2", "f4", "f5"] {
        temp.write(&format!("in/{name}"), name);
    }
    temp.write("in/f3", vec![b'x'; 400_000]);
    let output = temp.path("a.zip");
    create(&request(vec![temp.path("in")], output.clone()));
    // A limit for the size of a file, like that of a FAT32 disk.
    let script = format!(
        "#!/bin/sh\ntrap '' XFSZ\nulimit -f 100\nexec '{}' \"$@\"\n",
        engine().program.display()
    );
    let program = temp.write("bin/7zz", script);
    fs::set_permissions(&program, Permissions::from_mode(0o755)).unwrap();

    let request = ExtractRequest {
        archive: &open(&output),
        password: None,
        selection: Selection::Everything,
        destination: temp.path("out"),
    };
    let mut decisions = answers(None);
    decisions.keep_damaged = true;
    let result = Engine { program }.extract(&request, &mut decisions, &no_cancel(), |_| {});
    assert!(
        matches!(&result, Err(Error::Failed(text)) if text.contains("File too large")),
        "{result:?}"
    );
    assert!(decisions.problem.is_none());
    assert_eq!(names(&temp.0), ["a.zip", "bin", "in"]);
}

#[test]
fn a_damaged_encrypted_link_does_not_stop_the_extraction() {
    let temp = Temp::new();
    temp.write("in/file", "good");
    let target = "x".repeat(1000);
    symlink(&target, temp.path("in/a-link")).unwrap();
    let output = temp.path("a.zip");
    create(&CreateRequest {
        level: 0,
        password: password("right"),
        ..request(vec![temp.path("in/a-link"), temp.path("in/file")], output.clone())
    });
    let mut bytes = fs::read(&output).unwrap();
    bytes[500] ^= 0xff;
    fs::write(&output, bytes).unwrap();
    let archive = open(&output);
    let request = ExtractRequest {
        archive: &archive,
        password: password("right"),
        selection: Selection::Everything,
        destination: temp.path("out"),
    };
    let mut decisions = answers(None);
    decisions.keep_damaged = true;
    let summary = engine().extract(&request, &mut decisions, &no_cancel(), |_| {}).unwrap();
    assert_eq!(summary.refused_links, ["a-link"]);
    assert_eq!(names(&temp.path("out")), ["file"]);
}

#[test]
fn a_destination_that_is_a_file_or_a_bundle_is_refused_before_the_start() {
    let temp = Temp::new();
    let source = temp.write("in/file", "x");
    let output = temp.path("archive");
    create(&request(vec![source], temp.path("a.zip")));
    fs::rename(temp.path("a.zip"), &output).unwrap();
    temp.write("Test.app/Contents/old", "old");
    symlink(temp.path("Test.app"), temp.path("alias")).unwrap();
    let (engine, log) = recording_engine(&temp);
    let archive = open(&output);
    for name in ["archive", "archive/new", "Test.app", "Test.app/Contents/new", "alias"] {
        let request = ExtractRequest {
            archive: &archive,
            password: None,
            selection: Selection::Everything,
            destination: temp.path(name),
        };
        let result = engine.extract(&request, &mut answers(None), &no_cancel(), |_| {});
        assert!(matches!(result, Err(Error::NotOrdinaryFolder(_))), "{name}: {result:?}");
    }
    assert!(!log.exists());
    assert_eq!(names(&temp.path("Test.app")), ["Contents"]);
    assert_eq!(names(&temp.path("Test.app/Contents")), ["old"]);
}

#[test]
fn cancel_leaves_nothing_behind() {
    let temp = Temp::new();
    // Numbers without a pattern, so that the work takes a while.
    let mut state = 1u64;
    let noise: Vec<u8> = (0..10_000_000)
        .flat_map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state.to_le_bytes()
        })
        .collect();
    let source = temp.write("in/noise", noise);
    let output = temp.path("a.7z");
    let mut request = CreateRequest { level: 9, ..request(vec![source], output.clone()) };

    let cancel = no_cancel();
    let start = Instant::now();
    let result = engine().create(&request, &cancel, |progress| {
        if progress.percent.is_some() {
            cancel.cancel();
        }
    });
    assert!(matches!(result, Err(Error::Cancelled)), "{result:?}");
    assert!(start.elapsed() < Duration::from_secs(10));
    assert_eq!(names(&temp.0), ["in"]);

    // An archive that is being replaced stays as it was.
    fs::write(&output, "old").unwrap();
    request.replace = true;
    let cancel = no_cancel();
    let result = engine().create(&request, &cancel, |_| cancel.cancel());
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(fs::read_to_string(&output).unwrap(), "old");

    request.level = 0;
    create(&request);
    let archive = open(&output);
    let cancel = no_cancel();
    let extract = ExtractRequest {
        archive: &archive,
        password: None,
        selection: Selection::Everything,
        destination: temp.path("out"),
    };
    let result = engine().extract(&extract, &mut answers(None), &cancel, |_| cancel.cancel());
    assert!(matches!(result, Err(Error::Cancelled)));
    let cancel = no_cancel();
    let result = engine().test(&archive, None, &cancel, |_| cancel.cancel());
    assert!(matches!(result, Err(Error::Cancelled)));
    assert_eq!(names(&temp.0), ["a.7z", "in"]);
}

#[test]
fn existing_files_are_never_replaced_without_an_answer() {
    let temp = Temp::new();
    temp.write("d/a.txt", "new");
    temp.write("d/b.txt", "new");
    let output = temp.path("a.7z");
    create(&request(vec![temp.path("d")], output.clone()));
    let archive = open(&output);
    let read = |name: &str| fs::read_to_string(temp.path("out/d").join(name)).unwrap();
    let run = |policy| {
        temp.write("out/d/a.txt", "old");
        let request = ExtractRequest {
            archive: &archive,
            password: None,
            selection: Selection::Everything,
            destination: temp.path("out"),
        };
        let mut decisions = answers(policy);
        let result = engine().extract(&request, &mut decisions, &no_cancel(), |_| {});
        assert!(decisions.asked.contains(&PathBuf::from("d/a.txt")));
        result
    };
    assert!(matches!(run(None), Err(Error::Cancelled)));
    assert_eq!((read("a.txt").as_str(), names(&temp.path("out/d")).len()), ("old", 1));
    assert_eq!(run(Some(ConflictPolicy::Skip)).unwrap().merge.skipped, 1);
    assert_eq!((read("a.txt").as_str(), read("b.txt").as_str()), ("old", "new"));
    assert_eq!(run(Some(ConflictPolicy::Rename)).unwrap().merge.renamed, 2);
    assert_eq!((read("a.txt").as_str(), read("a 2.txt").as_str()), ("old", "new"));
    assert!(run(Some(ConflictPolicy::Replace)).unwrap().merge.replaced > 0);
    assert_eq!(read("a.txt"), "new");

    let again = request(vec![temp.path("d")], output.clone());
    let result = engine().create(&again, &no_cancel(), |_| {});
    assert!(matches!(result, Err(Error::OutputExists(path)) if path == output));
}

#[test]
fn requests_that_cannot_work_are_refused_early() {
    let temp = Temp::new();
    let (a, b) = (temp.write("1/Same", ""), temp.write("2/same", ""));
    let check = |request: CreateRequest| request.check().unwrap_err();
    let duplicate = check(request(vec![a.clone(), b], temp.path("a.7z")));
    assert!(matches!(duplicate, Error::DuplicateName(_)));
    let inside = check(request(vec![temp.path("1")], temp.path("1/a.7z")));
    assert!(matches!(inside, Error::OutputInsideSource(_)));
    let zip = CreateRequest { password: password("é"), ..request(vec![a], temp.path("a.zip")) };
    assert!(matches!(check(zip), Error::InvalidZipPassword));
}

/// Builds a small signed app with a framework, which has links through other links.
fn signed_app(temp: &Temp) -> PathBuf {
    let app = temp.path("Test.app");
    let framework = app.join("Contents/Frameworks/Some.framework");
    let info = |name: &str| {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><plist version=\"1.0\"><dict>\
             <key>CFBundleExecutable</key><string>{name}</string>\
             <key>CFBundleIdentifier</key><string>org.example.{name}</string>\
             </dict></plist>"
        )
    };
    let version = framework.join("Versions/A");
    fs::create_dir_all(version.join("Resources")).unwrap();
    fs::create_dir_all(app.join("Contents/MacOS")).unwrap();
    fs::copy("/usr/bin/true", version.join("Some")).unwrap();
    fs::write(version.join("Resources/Info.plist"), info("Some")).unwrap();
    symlink("A", framework.join("Versions/Current")).unwrap();
    symlink("Versions/Current/Some", framework.join("Some")).unwrap();
    symlink("Versions/Current/Resources", framework.join("Resources")).unwrap();
    fs::copy("/usr/bin/true", app.join("Contents/MacOS/Test")).unwrap();
    fs::write(app.join("Contents/Info.plist"), info("Test")).unwrap();
    assert!(tool!("/usr/bin/codesign", "--force", "--sign", "-", &framework));
    assert!(tool!("/usr/bin/codesign", "--force", "--sign", "-", &app));
    app
}

fn has_valid_signature(app: &Path) -> bool {
    tool!("/usr/bin/codesign", "--verify", "--deep", "--strict", app)
}

#[test]
fn a_mac_app_still_has_a_valid_signature() {
    let temp = Temp::new();
    let app = signed_app(&temp);
    assert!(has_valid_signature(&app));
    // One archive like those of the Finder (see `man ditto`) and one of each format from this
    // program.
    let finder = temp.path("finder.zip");
    assert!(tool!("/usr/bin/ditto", "-c", "-k", "--sequesterRsrc", "--keepParent", &app, &finder));
    create(&request(vec![app.clone()], temp.path("own.zip")));
    create(&request(vec![app.clone()], temp.path("own.7z")));
    for name in ["finder.zip", "own.zip", "own.7z"] {
        let mark = "0083;00000000;Test;";
        assert!(tool!("/usr/bin/xattr", "-w", QUARANTINE, mark, &temp.path(name)));
        let out = temp.path(&format!("out {name}"));
        let summary = extract(&open(&temp.path(name)), Selection::Everything, &out).unwrap();
        assert!(summary.refused_links.is_empty() && summary.quarantined);
        let app = out.join("Test.app");
        assert!(has_valid_signature(&app), "{name}");
        let framework = app.join("Contents/Frameworks/Some.framework");
        let target = fs::read_link(framework.join("Some")).unwrap();
        assert_eq!(target, Path::new("Versions/Current/Some"));
    }
}

#[test]
fn malicious_links_do_not_escape() {
    let temp = Temp::new();
    let outside = temp.path("outside");
    let absolute = outside.to_str().unwrap();
    temp.write("outside/victim", "safe");
    let mut depth = String::new();
    for _ in 0..30 {
        depth.push_str("../");
    }
    let up = format!("{}{}", &depth[..60], "tmp");
    let archives = [
        // A link and then an item through it.
        vec![
            tar_item("x", b'2', absolute, b""),
            tar_item("x/victim", b'0', "", b"evil"),
            tar_item("x/new", b'0', "", b"evil"),
        ],
        // A link through a link, so that each text alone looks harmless.
        vec![
            tar_item("d/e/", b'5', "", b""),
            tar_item("d/e/root", b'2', "../..", b""),
            tar_item("leave", b'2', "d/e/root/../outside", b""),
            tar_item("leave/victim", b'2', "nothing", b""),
        ],
        vec![tar_item("up", b'2', "../outside", b""), tar_item("up2", b'2', &up, b"")],
        vec![tar_item("../outside/victim", b'0', "", b"evil")],
        // A hard link to an outside file and then new contents for it.
        vec![
            tar_item("hard", b'1', &format!("{absolute}/victim"), b""),
            tar_item("hard", b'0', "", b"evil"),
        ],
    ];
    for (number, items) in archives.iter().enumerate() {
        let path = temp.write(&format!("{number}.tar"), tar(items));
        let out = temp.path(&format!("out{number}/deep"));
        let archive = open(&path);
        let request = ExtractRequest {
            archive: &archive,
            password: None,
            selection: Selection::Everything,
            destination: out.clone(),
        };
        let mut decisions = answers(None);
        decisions.keep_damaged = true;
        let _ = engine().extract(&request, &mut decisions, &no_cancel(), |_| {});
        assert_eq!(names(&outside), ["victim"], "archive {number}");
        assert_eq!(fs::read_to_string(outside.join("victim")).unwrap(), "safe");
        check_links(&out, &out);
    }
}

/// Every link under `dir` must lead to a place inside `root` or to nothing.
fn check_links(root: &Path, dir: &Path) {
    let Ok(items) = fs::read_dir(dir) else { return };
    for item in items {
        let path = item.unwrap().path();
        let data = fs::symlink_metadata(&path).unwrap();
        if data.is_symlink() {
            let target = fs::read_link(&path).unwrap();
            assert!(target.is_relative(), "{path:?} -> {target:?}");
            if let Ok(real) = path.canonicalize() {
                assert!(real.starts_with(root.canonicalize().unwrap()), "{path:?} -> {real:?}");
            }
        } else if data.is_dir() {
            check_links(root, &path);
        }
    }
}

#[test]
fn malicious_links_in_zip_and_7z_are_reported() {
    for extension in ["7z", "zip"] {
        let temp = Temp::new();
        temp.write("outside/victim", "safe");
        temp.write("in/ok", "ok");
        symlink(temp.path("outside"), temp.path("in/absolute")).unwrap();
        symlink("../../outside", temp.path("in/up")).unwrap();
        symlink("ok", temp.path("in/good")).unwrap();
        let output = temp.path(&format!("a.{extension}"));
        create(&request(vec![temp.path("in")], output.clone()));
        let summary = extract(&open(&output), Selection::Everything, &temp.path("out")).unwrap();
        let mut refused = summary.refused_links;
        refused.sort();
        assert_eq!(refused, ["in/absolute", "in/up"]);
        assert_eq!(names(&temp.path("out/in")), ["good", "ok"]);
    }
}

#[test]
fn quarantine_is_copied() {
    let temp = Temp::new();
    temp.write("in/folder/file", "x");
    let read_only = temp.write("in/read only", "x");
    fs::set_permissions(&read_only, Permissions::from_mode(0o444)).unwrap();
    let output = temp.path("a.zip");
    create(&request(vec![temp.path("in")], output.clone()));
    let read = |path: &Path| {
        let out = Command::new("/usr/bin/xattr").args(["-p", QUARANTINE]).arg(path).output();
        String::from_utf8(out.unwrap().stdout).unwrap().trim().to_owned()
    };

    let summary = extract(&open(&output), Selection::Everything, &temp.path("plain")).unwrap();
    assert!(!summary.quarantined);
    assert_eq!(read(&temp.path("plain/in/folder/file")), "");

    let mark = "0083;5f000000;Some Browser;11111111-2222-3333-4444-555555555555";
    assert!(tool!("/usr/bin/xattr", "-w", QUARANTINE, mark, &output));
    let expected = read(&output);
    assert!(expected.contains("Some Browser"));
    let summary = extract(&open(&output), Selection::Everything, &temp.path("out")).unwrap();
    assert!(summary.quarantined);
    for name in ["in", "in/folder", "in/folder/file", "in/read only"] {
        assert_eq!(read(&temp.path("out").join(name)), expected, "{name}");
    }
    let mode = fs::metadata(temp.path("out/in/read only")).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o444);
}

#[test]
fn archives_of_one_file_without_a_name() {
    let temp = Temp::new();
    let source = temp.write("a.tar", tar(&[tar_item("file", b'0', "", b"contents")]));
    let program = engine().program;
    for (name, format, item) in [
        ("a.tar.xz", "xz", "a.tar"),
        ("b.txz", "xz", "b.tar"),
        ("a.tar.bz2", "bzip2", "a.tar"),
        ("b.tbz2", "bzip2", "b.tar"),
        ("text.bz2", "bzip2", "text"),
        ("plain", "bzip2", "plain~"),
    ] {
        let path = temp.path(name);
        let kind = format!("-t{format}");
        assert!(tool!(program.to_str().unwrap(), "a", &kind, "-sae", "--", &path, &source));
        let archive = open(&path);
        let paths: Vec<&str> = archive.entries.iter().map(|entry| entry.path.as_str()).collect();
        assert_eq!(paths, [item], "{name}");
        let out = temp.path(&format!("out {name}"));
        let selection = Selection::Items { folder: String::new(), paths: vec![item.into()] };
        extract(&archive, selection, &out).unwrap();
        assert_eq!(names(&out), [item]);
        assert_eq!(fs::read(out.join(item)).unwrap(), fs::read(&source).unwrap());
    }
}

#[test]
fn an_app_in_a_disk_image_still_has_a_valid_signature() {
    let temp = Temp::new();
    let app = signed_app(&temp);
    fs::create_dir(temp.path("in")).unwrap();
    fs::rename(&app, temp.path("in/Test.app")).unwrap();
    let info = temp.path("in/Test.app/Contents/Info.plist");
    let link = temp.path("in/Test.app/Contents/Frameworks/Some.framework/Some");
    for path in [&info, &link] {
        assert!(tool!("/usr/bin/xattr", "-w", "-s", "com.example.note", "text", path));
    }
    for system in ["APFS", "HFS+"] {
        let image = temp.path(&format!("{system}.dmg"));
        let source = temp.path("in");
        assert!(tool!(
            "/usr/bin/hdiutil",
            "create",
            "-quiet",
            "-fs",
            system,
            "-volname",
            "Disk",
            "-srcfolder",
            &source,
            &image
        ));
        let archive = open(&image);
        assert!(archive.entries.iter().any(|entry| entry.path.ends_with("Contents/Info.plist")));
        let out = temp.path(&format!("out {system}"));
        let summary = extract(&archive, Selection::Everything, &out).unwrap();
        assert!(summary.refused_links.is_empty(), "{summary:?}");
        // The list and the extracted files agree.
        let mut listed: Vec<PathBuf> =
            archive.entries.iter().map(|entry| out.join(&entry.path)).collect();
        let mut found = Vec::new();
        all_items(&out, &mut found);
        listed.sort();
        found.sort();
        assert_eq!(listed, found, "{system}");
        assert!(!found.iter().any(|path| path.to_string_lossy().contains(":com.")));
        let app = found.iter().find(|path| path.ends_with("Test.app")).unwrap();
        assert!(has_valid_signature(app), "{system}");
    }
}

fn all_items(dir: &Path, found: &mut Vec<PathBuf>) {
    for item in fs::read_dir(dir).unwrap() {
        let item = item.unwrap();
        found.push(item.path());
        if item.file_type().unwrap().is_dir() {
            all_items(&item.path(), found);
        }
    }
}

#[test]
fn archives_in_several_parts() {
    let temp = Temp::new();
    let text: String = (0..20_000).map(|n| format!("{} ", n * 7919 % 10_007)).collect();
    let source = temp.write("text", &text);
    let program = engine().program;
    let output = temp.path("a.7z");
    assert!(tool!(program.to_str().unwrap(), "a", "-mx0", "-v10k", &output, &source));
    assert!(temp.path("a.7z.002").exists());
    let archive = open(&temp.path("a.7z.001"));
    assert_eq!(archive.format, "7z");
    assert_eq!(archive.entries.len(), 1);
    let out = temp.path("out");
    extract(&archive, Selection::Everything, &out).unwrap();
    assert_eq!(fs::read_to_string(out.join("text")).unwrap(), text);
    let result = engine().open(&temp.path("a.7z.002"), None, &no_cancel());
    assert!(matches!(result, Err(Error::NotArchive(_))));
    fs::remove_file(temp.path("a.7z.002")).unwrap();
    let result = engine().open(&temp.path("a.7z.001"), None, &no_cancel());
    assert!(result.is_err() || !result.unwrap().problems.is_empty());
}

#[test]
fn a_number_as_the_extension_opens_that_file() {
    let temp = Temp::new();
    for (name, archive) in [("wanted", "report.2024"), ("other", "report.0001")] {
        let source = temp.write(name, name);
        create(&request(vec![source], temp.path("new.zip")));
        fs::rename(temp.path("new.zip"), temp.path(archive)).unwrap();
    }
    let archive = open(&temp.path("report.2024"));
    assert_eq!(archive.path, temp.path("report.2024"));
    assert_eq!(archive.entries.len(), 1);
    assert_eq!(archive.entries[0].path, "wanted");
}

#[test]
fn a_hundred_thousand_items() {
    let temp = Temp::new();
    let items: Vec<Vec<u8>> = (0..100_000)
        .map(|n| tar_item(&format!("folder {}/file {n}", n % 100), b'0', "", b""))
        .collect();
    let path = temp.write("big.tar", tar(&items));
    let archive = open(&path);
    assert_eq!(archive.entries.len(), 100_000);
    let tree = Tree::new(&archive);
    assert_eq!(tree.node(ROOT).children.len(), 100);

    // So many names do not fit in the arguments of a process.
    let folder = tree.node(tree.node(ROOT).children[7]);
    let mut paths: Vec<String> =
        folder.children.iter().map(|id| tree.node(*id).path.clone()).collect();
    paths.pop();
    for other in 8..20 {
        paths.extend(
            tree.node(tree.node(ROOT).children[other])
                .children
                .iter()
                .map(|id| tree.node(*id).path.clone()),
        );
    }
    let selection = Selection::Items { folder: String::new(), paths };
    extract(&archive, selection, &temp.path("out")).unwrap();
    assert_eq!(names(&temp.path("out")).len(), 13);
    assert_eq!(names(&temp.path("out/folder 7")).len(), 999);
}

#[test]
fn wildcards_in_the_names_of_folders_and_archives() {
    for extension in ["7z", "zip"] {
        let temp = Temp::new();
        let source = temp.write("we*ird ?dir/in/file", "right");
        let other = temp.write("we*ird ?dir/other", "wrong");
        // The first name also matches the second one if it is taken for a pattern.
        let output = temp.path(&format!("we*ird ?dir/a*.{extension}"));
        create(&request(vec![source], output.clone()));
        create(&request(vec![other], temp.path(&format!("we*ird ?dir/abc.{extension}"))));
        let archive = open(&output);
        assert_eq!(archive.entries.len(), 1);
        assert_eq!(archive.entries[0].path, "file");
        engine().test(&archive, None, &no_cancel(), |_| {}).unwrap();
        let out = temp.path("we*ird ?dir/o*t");
        extract(&archive, Selection::Everything, &out).unwrap();
        assert_eq!(names(&out), ["file"]);
        assert_eq!(names(&temp.0), ["we*ird ?dir"]);
    }
}
