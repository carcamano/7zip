// engine/merge.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Moves finished items from the private directory to the folder that the user chose.
//!
//! An existing item is never replaced without an answer from the user. A link that is
//! already in the destination counts as an existing item and is never followed.

use std::ffi::OsStr;
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};

use super::staging::{Staging, rename_new};
use super::{Error, Result};

/// What to do with an item that already exists.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictPolicy {
    Replace,
    Skip,
    /// Keep both and give the new item another name.
    Rename,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct MergeReport {
    pub replaced: usize,
    pub renamed: usize,
    pub skipped: usize,
    /// Existing folders that a file would have replaced. They are always kept.
    pub kept_folders: Vec<PathBuf>,
}

/// Folders that the Finder shows as one item. Mixing the files of two versions would break
/// the code signature, so such a folder is replaced, skipped or renamed as a whole.
pub fn is_bundle(path: &Path) -> bool {
    const BUNDLES: [&str; 7] = ["app", "appex", "bundle", "framework", "kext", "plugin", "xpc"];
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|text| BUNDLES.iter().any(|name| text.eq_ignore_ascii_case(name)))
}

fn existing(path: &Path) -> Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(data) => Ok(Some(data)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(Error::Io(path.into(), error)),
    }
}

/// Refuses a destination that is a file, or that is a bundle or inside of one. New files would
/// break the signature of an app without a question.
pub fn check_destination(to: &Path) -> Result<()> {
    let Some(found) = to.ancestors().find(|path| fs::symlink_metadata(path).is_ok()) else {
        return Ok(());
    };
    let real = found.canonicalize().map_err(Error::io(found))?;
    if !real.is_dir() || real.ancestors().any(is_bundle) {
        return Err(Error::NotOrdinaryFolder(found.into()));
    }
    Ok(())
}

enum Step {
    /// Nothing is there.
    Move,
    /// Both are ordinary folders.
    Enter,
    Conflict {
        existing_is_dir: bool,
    },
}

/// Calls `visit` for each item of `from` that has to be moved to `to` on its own.
fn walk(
    from: &Path,
    to: &Path,
    visit: &mut impl FnMut(Step, &Path, &Path) -> Result<()>,
) -> Result<()> {
    for item in fs::read_dir(from).map_err(Error::io(from))? {
        let item = item.map_err(Error::io(from))?;
        let source = item.path();
        let target = to.join(item.file_name());
        let is_dir = item.file_type().map_err(Error::io(&source))?.is_dir();
        let step = match existing(&target)? {
            None => Step::Move,
            Some(data) if is_dir && data.is_dir() && !is_bundle(&target) => Step::Enter,
            Some(data) => Step::Conflict { existing_is_dir: data.is_dir() },
        };
        let enter = matches!(step, Step::Enter);
        visit(step, &source, &target)?;
        if enter {
            walk(&source, &target, visit)?;
        }
    }
    Ok(())
}

/// Lists the existing items that would be affected.
pub fn conflicts(from: &Path, to: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    if existing(to)?.is_some() {
        walk(from, to, &mut |step, _, target| {
            if let Step::Conflict { .. } = step {
                found.push(target.to_owned());
            }
            Ok(())
        })?;
    }
    found.sort();
    Ok(found)
}

/// Moves the contents of `from` into `to`, which is created if necessary.
pub fn merge(
    from: &Path,
    to: &Path,
    policy: ConflictPolicy,
    staging: &Staging,
) -> Result<MergeReport> {
    let mut report = MergeReport::default();
    fs::create_dir_all(to).map_err(Error::io(to))?;
    let mut number = 0;
    walk(from, to, &mut |step, source, target| {
        let existing_is_dir = match step {
            Step::Enter => return Ok(()),
            Step::Move => match rename_new(source, target) {
                Ok(()) => return Ok(()),
                // It appeared after the check. The answer of the user covers it as well.
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {
                    existing(target)?.is_some_and(|data| data.is_dir())
                }
                Err(error) => return Err(Error::Io(target.into(), error)),
            },
            Step::Conflict { existing_is_dir } => existing_is_dir,
        };
        match policy {
            ConflictPolicy::Skip => report.skipped += 1,
            ConflictPolicy::Rename => {
                rename_to_free_name(source, target)?;
                report.renamed += 1;
            }
            ConflictPolicy::Replace => {
                let source_is_dir = existing(source)?.is_some_and(|data| data.is_dir());
                if existing_is_dir && !source_is_dir {
                    report.kept_folders.push(target.to_owned());
                    return Ok(());
                }
                // Move the old item away first, so it can come back if the rename fails.
                number += 1;
                let old = staging.replaced(number);
                fs::rename(target, &old).map_err(Error::io(target))?;
                put_in_place(source, target, old, staging)?;
                report.replaced += 1;
            }
        }
        Ok(())
    })?;
    Ok(report)
}

/// Moves `source` to `target`, or puts the item that was there back from `old`.
fn put_in_place(source: &Path, target: &Path, old: PathBuf, staging: &Staging) -> Result<()> {
    let Err(error) = rename_new(source, target) else { return Ok(()) };
    if rename_new(&old, target).is_ok() {
        return Err(Error::Io(target.into(), error));
    }
    staging.keep();
    Err(Error::NotRestored { item: target.into(), kept: old, error })
}

/// Uses `name 2.ext`, `name 3.ext` and so on, like the Finder.
fn rename_to_free_name(source: &Path, target: &Path) -> Result<()> {
    let stem = target.file_stem().unwrap_or_default();
    for number in 2..u32::MAX {
        let mut name = stem.to_owned();
        name.push(format!(" {number}"));
        if let Some(extension) = target.extension() {
            name.push(".");
            name.push(extension);
        }
        match rename_new(source, &target.with_file_name(name)) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(Error::Io(target.into(), error)),
        }
    }
    Err(Error::Io(target.into(), io::ErrorKind::AlreadyExists.into()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    struct Setup {
        staging: Staging,
        from: PathBuf,
        to: PathBuf,
    }

    /// `new` goes to the source and `old` to the destination. A name with `/` at the end is a
    /// folder.
    fn setup(new: &[&str], old: &[&str]) -> Setup {
        let staging = Staging::near(&std::env::temp_dir()).unwrap();
        let (from, to) = (staging.data().join("from"), staging.data().join("to"));
        for (root, names, text) in [(&from, new, "new"), (&to, old, "old")] {
            fs::create_dir_all(root).unwrap();
            for name in names {
                let path = root.join(name);
                if name.ends_with('/') {
                    fs::create_dir_all(path).unwrap();
                } else {
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(path, text).unwrap();
                }
            }
        }
        Setup { staging, from, to }
    }

    impl Setup {
        fn merge(&self, policy: ConflictPolicy) -> MergeReport {
            merge(&self.from, &self.to, policy, &self.staging).unwrap()
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.to.join(name)).unwrap()
        }
    }

    #[test]
    fn no_conflict() {
        let s = setup(&["d/new", "e/x"], &["d/old"]);
        assert!(conflicts(&s.from, &s.to).unwrap().is_empty());
        assert_eq!(s.merge(ConflictPolicy::Skip), MergeReport::default());
        assert_eq!((s.read("d/new"), s.read("d/old"), s.read("e/x")).0, "new");
    }

    #[test]
    fn replace_skip_and_rename() {
        let names = ["d/a.txt", "b"];
        let s = setup(&names, &names);
        assert_eq!(conflicts(&s.from, &s.to).unwrap(), [s.to.join("b"), s.to.join("d/a.txt")]);
        assert_eq!(s.merge(ConflictPolicy::Replace).replaced, 2);
        assert_eq!(s.read("d/a.txt"), "new");

        let s = setup(&names, &names);
        assert_eq!(s.merge(ConflictPolicy::Skip).skipped, 2);
        assert_eq!(s.read("d/a.txt"), "old");

        let s = setup(&names, &["d/a.txt", "b", "b 2"]);
        assert_eq!(s.merge(ConflictPolicy::Rename).renamed, 2);
        assert_eq!((s.read("d/a.txt").as_str(), s.read("d/a 2.txt").as_str()), ("old", "new"));
        assert_eq!((s.read("b 2").as_str(), s.read("b 3").as_str()), ("old", "new"));
    }

    #[test]
    fn a_failed_replacement_puts_the_old_item_back() {
        let s = setup(&[], &[]);
        let (target, old) = (s.to.join("a"), s.staging.replaced(1));
        fs::write(&old, "old").unwrap();
        let result = put_in_place(&s.from.join("missing"), &target, old, &s.staging);
        assert!(matches!(result, Err(Error::Io(..))));
        assert_eq!(s.read("a"), "old");
        let dir = s.staging.dir().to_owned();
        drop(s);
        assert!(!dir.exists());
    }

    #[test]
    fn an_old_item_that_cannot_be_put_back_is_kept() {
        // Another program created the target again after the old item was moved away.
        let s = setup(&["a"], &["a"]);
        let (source, target) = (s.from.join("a"), s.to.join("a"));
        let old = s.staging.replaced(1);
        fs::write(&old, "original").unwrap();
        let result = put_in_place(&source, &target, old, &s.staging);
        assert_eq!(s.read("a"), "old");
        let dir = s.staging.dir().to_owned();
        drop(s);
        let Err(Error::NotRestored { item, kept, .. }) = result else { panic!("{result:?}") };
        let contents = fs::read_to_string(kept);
        fs::remove_dir_all(dir).unwrap();
        assert_eq!((item, contents.unwrap().as_str()), (target, "original"));
    }

    #[test]
    fn a_file_never_replaces_a_folder() {
        let s = setup(&["x"], &["x/keep"]);
        assert_eq!(s.merge(ConflictPolicy::Replace).kept_folders, [s.to.join("x")]);
        assert_eq!(s.read("x/keep"), "old");
    }

    #[test]
    fn a_bundle_is_replaced_as_a_whole() {
        let s = setup(&["A.app/Contents/new"], &["A.app/Contents/old"]);
        assert_eq!(conflicts(&s.from, &s.to).unwrap(), [s.to.join("A.app")]);
        s.merge(ConflictPolicy::Replace);
        assert!(!s.to.join("A.app/Contents/old").exists());
        assert_eq!(s.read("A.app/Contents/new"), "new");
    }

    #[test]
    fn a_link_in_the_destination_is_not_followed() {
        let s = setup(&["d/file"], &["outside/"]);
        let outside = s.to.join("outside");
        symlink(&outside, s.to.join("d")).unwrap();
        assert_eq!(conflicts(&s.from, &s.to).unwrap(), [s.to.join("d")]);
        s.merge(ConflictPolicy::Skip);
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        s.merge(ConflictPolicy::Replace);
        assert_eq!(fs::read_dir(&outside).unwrap().count(), 0);
        assert_eq!(s.read("d/file"), "new");
    }
}
