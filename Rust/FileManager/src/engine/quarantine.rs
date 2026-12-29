// engine/quarantine.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Copies the mark that macOS puts on downloaded files.
//!
//! Gatekeeper checks a program before its first start only if the program has this mark, and
//! `7zz` does not copy it from the archive to the extracted files.

use std::ffi::CString;
use std::fs::{self, Permissions};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

/// The name of the extended attribute.
pub const QUARANTINE: &str = "com.apple.quarantine";

fn c_strings(path: &Path) -> io::Result<(CString, CString)> {
    Ok((CString::new(path.as_os_str().as_bytes())?, CString::new(QUARANTINE)?))
}

/// Returns the mark of `path`, if it has one.
pub fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    let (path, name) = c_strings(path)?;
    let mut value = vec![0u8; 4096];
    // SAFETY: both strings end with NUL and `value` has the given length.
    let size = unsafe {
        libc::getxattr(path.as_ptr(), name.as_ptr(), value.as_mut_ptr().cast(), value.len(), 0, 0)
    };
    if size < 0 {
        let error = io::Error::last_os_error();
        return match error.raw_os_error() {
            Some(libc::ENOATTR | libc::ENOTSUP) => Ok(None),
            _ => Err(error),
        };
    }
    value.truncate(size as usize);
    Ok(Some(value))
}

fn write(path: &Path, value: &[u8]) -> io::Result<()> {
    let (path, name) = c_strings(path)?;
    // SAFETY: both strings end with NUL and `value` has the given length.
    let result = unsafe {
        libc::setxattr(
            path.as_ptr(),
            name.as_ptr(),
            value.as_ptr().cast(),
            value.len(),
            0,
            libc::XATTR_NOFOLLOW,
        )
    };
    if result == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Marks a file or folder that is not a link.
pub fn apply(path: &Path, value: &[u8]) -> io::Result<()> {
    match write(path, value) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            // A file without write permission does not accept attributes.
            let mode = fs::symlink_metadata(path)?.permissions().mode();
            fs::set_permissions(path, Permissions::from_mode(mode | 0o200))?;
            let result = write(path, value);
            fs::set_permissions(path, Permissions::from_mode(mode))?;
            result
        }
        result => result,
    }
}
