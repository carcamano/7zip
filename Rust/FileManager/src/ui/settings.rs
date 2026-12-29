// ui/settings.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Remembers the only setting, the place of `7zz` if the user chose one.

use std::ffi::OsString;
use std::fs;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::{Path, PathBuf};

fn file() -> Option<PathBuf> {
    let folder = "Library/Application Support/org.example.sevenzz-frontend";
    Some(std::env::home_dir()?.join(folder).join("7zz-path"))
}

pub fn program() -> Option<PathBuf> {
    let bytes = fs::read(file()?).ok()?;
    (!bytes.is_empty()).then(|| OsString::from_vec(bytes).into())
}

pub fn set_program(path: &Path) -> std::io::Result<()> {
    let file = file().ok_or(std::io::ErrorKind::NotFound)?;
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(file, path.as_os_str().as_bytes())
}
