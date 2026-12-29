// engine/staging.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! A private directory for unfinished work.
//!
//! It is on the same volume as the final place, so finished items are moved with a rename.
//! It is removed when the operation ends, which is why a cancelled operation leaves nothing
//! behind. The only exception is a replaced item that could not be put back.

use std::cell::Cell;
use std::ffi::{CString, OsString};
use std::fs::{self, Permissions};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::command::OUTPUT;
use super::{Error, Result};

const TEMPLATE: &str = ".7zip-mac-gui-XXXXXX";

pub struct Staging {
    dir: PathBuf,
    keep: Cell<bool>,
}

impl Staging {
    /// Creates the directory in `parent`, or in the nearest folder above it that exists.
    pub fn near(parent: &Path) -> Result<Self> {
        let existing = parent
            .ancestors()
            .find(|path| path.is_dir())
            .ok_or_else(|| Error::Io(parent.into(), io::ErrorKind::NotFound.into()))?;
        let existing = existing.canonicalize().map_err(Error::io(existing))?;
        let template = CString::new(existing.join(TEMPLATE).into_os_string().into_vec())
            .map_err(|error| Error::Io(existing.clone(), error.into()))?;
        let template = template.into_raw();
        // SAFETY: `template` is a valid, writable, NUL-terminated string. mkdtemp changes only
        // the last six characters, so taking the string back with `from_raw` is sound.
        let (result, path) =
            unsafe { (libc::mkdtemp(template), CString::from_raw(template).into_bytes()) };
        if result.is_null() {
            return Err(Error::Io(existing, io::Error::last_os_error()));
        }
        Ok(Self { dir: OsString::from_vec(path).into(), keep: Cell::new(false) })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Where `7zz` writes. It does not exist yet.
    pub fn data(&self) -> PathBuf {
        self.dir.join(OUTPUT)
    }

    pub fn list_file(&self, number: usize) -> PathBuf {
        self.dir.join(format!("list-{number}"))
    }

    /// Where a replaced item goes. It is removed together with this directory.
    pub fn replaced(&self, number: usize) -> PathBuf {
        self.dir.join(format!("replaced-{number}"))
    }

    /// Leaves the directory in place, because it has the only copy of an item of the user.
    pub fn keep(&self) {
        self.keep.set(true);
    }
}

impl Drop for Staging {
    fn drop(&mut self) {
        if self.keep.get() {
            return;
        }
        if fs::remove_dir_all(&self.dir).is_err() {
            // Folders without write permission cannot be emptied.
            let _ = make_folders_writable(&self.dir);
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

/// Gives the owner full access to `dir` and all folders in it. Does not follow links.
pub fn make_folders_writable(dir: &Path) -> io::Result<()> {
    let mode = fs::symlink_metadata(dir)?.permissions().mode();
    if mode & 0o700 != 0o700 {
        fs::set_permissions(dir, Permissions::from_mode(mode | 0o700))?;
    }
    for item in fs::read_dir(dir)? {
        let item = item?;
        if item.file_type()?.is_dir() {
            make_folders_writable(&item.path())?;
        }
    }
    Ok(())
}

/// Renames, but fails with `AlreadyExists` instead of replacing `to`.
pub fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    let text = |path: &Path| CString::new(path.as_os_str().as_bytes());
    let (c_from, c_to) = (text(from)?, text(to)?);
    // SAFETY: both arguments are valid NUL-terminated strings for the whole call.
    if unsafe { libc::renamex_np(c_from.as_ptr(), c_to.as_ptr(), libc::RENAME_EXCL) } == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if !matches!(error.raw_os_error(), Some(libc::ENOTSUP | libc::EINVAL)) {
        return Err(error);
    }
    // Some network and foreign file systems do not have this kind of rename.
    match fs::symlink_metadata(to) {
        Ok(_) => Err(io::ErrorKind::AlreadyExists.into()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => fs::rename(from, to),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_private_and_removed_at_the_end() {
        let parent = Staging::near(&std::env::temp_dir()).unwrap();
        let staging = Staging::near(&parent.dir.join("not/there")).unwrap();
        let dir = staging.dir.clone();
        assert_eq!(dir.parent(), Some(parent.dir.as_path()));
        assert_eq!(fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        let locked = staging.data().join("locked");
        fs::create_dir_all(&locked).unwrap();
        fs::write(locked.join("file"), "x").unwrap();
        fs::set_permissions(&locked, Permissions::from_mode(0o500)).unwrap();
        drop(staging);
        assert!(!dir.exists());
    }

    #[test]
    fn rename_does_not_replace() {
        let staging = Staging::near(&std::env::temp_dir()).unwrap();
        let (a, b) = (staging.dir.join("a"), staging.dir.join("b"));
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        assert_eq!(rename_new(&a, &b).unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read_to_string(&b).unwrap(), "b");
        rename_new(&a, &staging.dir.join("c")).unwrap();
    }
}
