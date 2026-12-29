// engine/links.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Creates the symbolic links of an archive.
//!
//! By default `7zz` refuses a link that passes through another link, and every macOS
//! framework has such links. The switch `-snld20` allows them, but it also allows links that
//! leave the output folder, and then a later item can be written through such a link.
//!
//! So `7zz` creates no links here (`-snl-`). It extracts the other items to a private
//! directory, and this module adds the links afterwards. A link stays only if it resolves to
//! a place inside the extracted items, with every other link on the way followed too.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File, FileTimes};
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Component, Path, PathBuf};
use std::time::SystemTime;

use super::{Error, Result};

/// The longest target that macOS accepts.
pub const MAX_TARGET: u64 = 1023;

/// Turns a path from an archive into a relative path without `..`.
pub fn safe_relative(path: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => return None,
            _ => out.push(part),
        }
    }
    Some(out)
}

/// A link to create, with its path relative to the root.
pub struct Link {
    pub path: PathBuf,
    pub target: String,
}

/// Creates the links under `root` and returns the ones that were refused.
///
/// `root` must not contain any link yet.
pub fn create(root: &Path, links: Vec<Link>) -> Result<Vec<PathBuf>> {
    let mut created = Vec::new();
    let mut refused = Vec::new();
    let mut times: BTreeMap<PathBuf, SystemTime> = BTreeMap::new();
    for link in links {
        let path = root.join(&link.path);
        let usable = !link.target.is_empty()
            && !link.target.starts_with('/')
            && !link.target.contains('\0')
            && link.target.len() as u64 <= MAX_TARGET;
        let parent = link.path.parent().unwrap_or(Path::new(""));
        if !usable || !make_real_folder(root, parent, &mut times)? {
            refused.push(link.path);
            continue;
        }
        match symlink(&link.target, &path) {
            Ok(()) => created.push(link.path),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => refused.push(link.path),
            Err(error) => return Err(Error::Io(path, error)),
        }
    }
    // Removing a link can change where another one leads, so repeat until nothing changes.
    loop {
        let before = created.len();
        let mut kept = Vec::with_capacity(before);
        for path in created {
            if stays_inside(root, &path) {
                kept.push(path);
            } else {
                let full = root.join(&path);
                fs::remove_file(&full).map_err(Error::io(&full))?;
                refused.push(path);
            }
        }
        created = kept;
        if created.len() == before {
            break;
        }
    }
    for (folder, time) in times {
        // The date of a folder is not worth an error.
        let _ = File::open(&folder)
            .and_then(|file| file.set_times(FileTimes::new().set_modified(time)));
    }
    Ok(refused)
}

/// Makes sure that `relative` is a folder under `root` that is reached without any link, and
/// remembers its date. Returns `false` if something else is in the way.
fn make_real_folder(
    root: &Path,
    relative: &Path,
    times: &mut BTreeMap<PathBuf, SystemTime>,
) -> Result<bool> {
    let mut folder = root.to_owned();
    for part in std::iter::once(None).chain(relative.components().map(Some)) {
        if let Some(part) = part {
            folder.push(part);
        }
        match fs::symlink_metadata(&folder) {
            Ok(data) if data.is_dir() => {
                if !times.contains_key(&folder)
                    && let Ok(time) = data.modified()
                {
                    times.insert(folder.clone(), time);
                }
            }
            Ok(_) => return Ok(false),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&folder).map_err(Error::io(&folder))?;
            }
            Err(error) => return Err(Error::Io(folder, error)),
        }
    }
    Ok(true)
}

/// Follows the link at `root/link` in the way the system does, one name at a time, and checks
/// that no step goes above `root`.
fn stays_inside(root: &Path, link: &Path) -> bool {
    const MAX_LINKS: usize = 32; // The same limit as in macOS.
    let mut place: Vec<OsString> = Vec::new();
    let mut todo: Vec<OsString> = Vec::new();
    let push_reversed = |todo: &mut Vec<OsString>, path: &Path| -> bool {
        let start = todo.len();
        for part in path.components() {
            match part {
                Component::Normal(name) => todo.push(name.into()),
                Component::ParentDir => todo.push("..".into()),
                Component::CurDir => {}
                Component::RootDir | Component::Prefix(_) => return false,
            }
        }
        todo[start..].reverse();
        true
    };
    if !push_reversed(&mut todo, link) {
        return false;
    }
    let mut followed = 0;
    while let Some(name) = todo.pop() {
        if name == ".." {
            if place.pop().is_none() {
                return false;
            }
            continue;
        }
        place.push(name);
        let path = root.join(place.iter().collect::<PathBuf>());
        match fs::read_link(&path) {
            Ok(target) => {
                followed += 1;
                place.pop();
                if followed > MAX_LINKS || !push_reversed(&mut todo, &target) {
                    return false;
                }
            }
            // Not a link, or there is nothing at this place.
            Err(error) => {
                let normal = [io::ErrorKind::InvalidInput, io::ErrorKind::NotFound];
                if !normal.contains(&error.kind()) && error.kind() != io::ErrorKind::NotADirectory {
                    return false;
                }
            }
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::staging::Staging;

    fn check(folders: &[&str], links: &[(&str, &str)]) -> (Staging, Vec<String>) {
        let staging = Staging::near(&std::env::temp_dir()).unwrap();
        let root = staging.data();
        fs::create_dir(&root).unwrap();
        for folder in folders {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let links = links
            .iter()
            .map(|(path, target)| Link { path: path.into(), target: (*target).into() })
            .collect();
        let refused = create(&root, links).unwrap();
        (staging, refused.iter().map(|path| path.display().to_string()).collect())
    }

    #[test]
    fn a_framework_is_complete() {
        let (staging, refused) = check(
            &["F.framework/Versions/A/Resources"],
            &[
                ("F.framework/Resources", "Versions/Current/Resources"),
                ("F.framework/Versions/Current", "A"),
                ("F.framework/Versions/A/up", "../../Versions/A"),
            ],
        );
        assert!(refused.is_empty());
        assert!(staging.data().join("F.framework/Resources").is_dir());
    }

    #[test]
    fn links_that_leave_are_refused() {
        let (staging, refused) = check(
            &["a/b"],
            &[
                ("absolute", "/etc"),
                ("up", ".."),
                ("a/up", "../../x"),
                ("a/b/deep", "../../../x"),
                ("a/ok", "../a/b"),
                ("missing", "not/there/../../../x"),
                ("empty", ""),
            ],
        );
        assert_eq!(refused, ["absolute", "empty", "up", "a/up", "a/b/deep", "missing"]);
        assert_eq!(fs::read_dir(staging.data()).unwrap().count(), 1);
    }

    #[test]
    fn a_link_that_leaves_through_another_one_is_refused() {
        // "a/b/x" is the root itself, so "x/.." is above it although the text looks harmless.
        let (_staging, refused) =
            check(&["a/b"], &[("a/b/x", "../.."), ("y", "a/b/x/../secret"), ("z", "y")]);
        assert_eq!(refused, ["y"]);
        // Without "one", "two" leads to nothing, which is harmless.
        let (_staging, refused) = check(&[], &[("one", "two"), ("two", "one")]);
        assert_eq!(refused, ["one"]);
    }

    #[test]
    fn nothing_is_created_through_a_link() {
        let (staging, refused) = check(&["real"], &[("dir", "real"), ("dir/inside", "x")]);
        assert_eq!(refused, ["dir/inside"]);
        assert_eq!(fs::read_dir(staging.data().join("real")).unwrap().count(), 0);
    }

    #[test]
    fn relative_paths() {
        assert_eq!(safe_relative("/a//./b"), Some("a/b".into()));
        assert_eq!(safe_relative("a/../b"), None);
    }
}
