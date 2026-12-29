// engine/locate.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Finds the installed `7zz` program.

use std::path::{Path, PathBuf};
use std::thread;
use std::time::Duration;

use super::{CancelToken, Engine, Error, Result, process};

/// An app started from the Finder does not get the `PATH` of the shell, so the usual
/// places are listed here: Homebrew on both processor types, manual installs and MacPorts.
const USUAL_PLACES: [&str; 4] =
    ["/opt/homebrew/bin/7zz", "/usr/local/bin/7zz", "/opt/local/bin/7zz", "/usr/bin/7zz"];

/// The places to look at, in order.
fn candidates() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = USUAL_PLACES.iter().map(PathBuf::from).collect();
    if let Some(home) = std::env::home_dir() {
        paths.extend(["bin/7zz", ".local/bin/7zz"].map(|name| home.join(name)));
    }
    if let Some(path) = std::env::var_os("PATH") {
        // A relative entry would depend on the current directory.
        let dirs = std::env::split_paths(&path).filter(|dir| dir.is_absolute());
        paths.extend(dirs.map(|dir| dir.join("7zz")));
    }
    paths
}

/// Returns the first working `7zz` and its version.
pub fn find_installed() -> Option<(Engine, String)> {
    candidates().into_iter().filter(|path| path.is_file()).find_map(|path| verify(&path).ok())
}

/// Checks that `path` is a 7-Zip program and returns its version.
pub fn verify(path: &Path) -> Result<(Engine, String)> {
    let not_seven_zip = || Error::NotSevenZip(path.to_owned());
    let mut out = Vec::new();
    // Without arguments 7zz prints its help and ends. Another program could keep running.
    let limit = CancelToken::default();
    let timer = limit.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(5));
        timer.cancel();
    });
    let outcome = process::run(path, &[], None, &limit, |bytes| {
        if out.len() < 64 * 1024 {
            out.extend_from_slice(bytes);
        }
    })
    .map_err(|_| not_seven_zip())?;
    let version = parse_version(&String::from_utf8_lossy(&out)).ok_or_else(not_seven_zip)?;
    outcome.into_result().map_err(|_| not_seven_zip())?;
    Ok((Engine { program: path.to_owned() }, version))
}

/// Finds the version in a line such as `7-Zip (z) 26.06 (arm64) : Copyright ...`.
fn parse_version(output: &str) -> Option<String> {
    let line = output.lines().find(|line| line.starts_with("7-Zip "))?;
    line.split_whitespace()
        .find(|word| word.contains('.') && word.chars().all(|c| c.is_ascii_digit() || c == '.'))
        .map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version() {
        let text = "\n7-Zip (z) 26.06 (arm64) : Copyright (c) 1999-2026 Igor Pavlov\n";
        assert_eq!(parse_version(text).as_deref(), Some("26.06"));
        assert_eq!(parse_version("GNU tar 1.35"), None);
    }

    #[test]
    fn other_programs_are_refused() {
        for path in ["/bin/ls", "/etc/hosts", "/nonexistent", "/tmp"] {
            assert!(matches!(verify(Path::new(path)), Err(Error::NotSevenZip(_))), "{path}");
        }
    }
}
