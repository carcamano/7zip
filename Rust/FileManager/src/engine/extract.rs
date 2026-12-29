// engine/extract.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Extracts an archive in steps, so that nothing unfinished or unsafe reaches the
//! destination:
//!
//! 1. `7zz` extracts to a private directory, without symbolic links;
//! 2. the links are added and checked;
//! 3. the quarantine mark of the archive is copied to the files;
//! 4. the user decides about existing items, and the result is moved into place.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::links::{self, Link, MAX_TARGET, safe_relative};
use super::merge::{self, ConflictPolicy, MergeReport};
use super::process::{self, CancelToken};
use super::progress::{Progress, ProgressParser};
use super::staging::{Staging, make_folders_writable};
use super::{Archive, Engine, Entry, Error, Password, Result, command, quarantine};

/// What to extract.
#[derive(Clone, Debug)]
pub enum Selection {
    Everything,
    /// Items in `folder`, which is empty for the top of the archive. The folder itself is
    /// not recreated in the destination.
    Items {
        folder: String,
        paths: Vec<String>,
    },
}

pub struct ExtractRequest<'a> {
    pub archive: &'a Archive,
    pub password: Option<Password>,
    pub selection: Selection,
    /// Created if it does not exist.
    pub destination: PathBuf,
}

/// Questions that come up during the work.
pub trait Decisions {
    /// These items exist in the destination, to which the paths are relative. `None` stops the
    /// extraction.
    fn conflicts(&mut self, paths: &[PathBuf]) -> Option<ConflictPolicy>;
    /// Some items are damaged, or the password is wrong if `password_in_doubt`. Returns whether
    /// to keep what could be extracted; if not, the extraction ends as cancelled.
    fn keep_damaged(&mut self, detail: &str, password_in_doubt: bool) -> bool;
}

/// The result of a finished extraction.
#[derive(Debug, Default)]
pub struct ExtractSummary {
    pub destination: PathBuf,
    pub merge: MergeReport,
    /// Links that point outside of the extracted items. They were not created.
    pub refused_links: Vec<String>,
    /// What was damaged, if the user kept the rest. With a password, that can be wrong too.
    pub damaged: String,
    pub warnings: String,
    /// The quarantine mark was copied from the archive.
    pub quarantined: bool,
}

impl Selection {
    fn names(&self) -> Vec<&str> {
        match self {
            Self::Everything => Vec::new(),
            Self::Items { paths, .. } => paths.iter().map(String::as_str).collect(),
        }
    }

    fn contains(&self, path: &str) -> bool {
        match self {
            Self::Everything => true,
            Self::Items { paths, .. } => paths.iter().any(|selected| {
                path.strip_prefix(selected.as_str())
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            }),
        }
    }

    fn folder(&self) -> &str {
        match self {
            Self::Everything => "",
            Self::Items { folder, .. } => folder,
        }
    }
}

impl Engine {
    pub fn extract(
        &self,
        request: &ExtractRequest,
        decisions: &mut dyn Decisions,
        cancel: &CancelToken,
        mut on_progress: impl FnMut(Progress),
    ) -> Result<ExtractSummary> {
        merge::check_destination(&request.destination)?;
        let archive = &request.archive.path;
        let password = request.password.as_ref();
        let mark = quarantine::read(archive).map_err(Error::io(archive))?;
        let staging = Staging::near(&request.destination)?;
        let data = staging.data();
        let names = request.selection.names();
        let args = command::extract(archive, &names, &staging.list_file(0))?;
        let mut parser = ProgressParser::default();
        let outcome = process::run_in(
            Some(staging.dir()),
            &self.program,
            &args,
            password,
            cancel,
            |bytes| {
                if let Some(progress) = parser.feed(bytes) {
                    on_progress(progress);
                }
            },
        )?;

        let mut summary = ExtractSummary {
            destination: request.destination.clone(),
            quarantined: mark.is_some(),
            ..ExtractSummary::default()
        };
        match outcome.into_result() {
            Ok(warnings) => summary.warnings = warnings,
            Err(error) => {
                let (detail, password_in_doubt) = match &error {
                    Error::Damaged(detail) => (detail, false),
                    Error::WrongPasswordOrDamaged(detail) => (detail, true),
                    _ => return Err(error),
                };
                if !has_files(&data) {
                    return Err(error);
                }
                if !decisions.keep_damaged(detail, password_in_doubt) {
                    return Err(Error::Cancelled);
                }
                summary.damaged = detail.clone();
            }
        }

        // 7zz does not create the directory if there was nothing to write.
        fs::create_dir_all(&data).map_err(Error::io(&data))?;
        make_folders_writable(&data).map_err(Error::io(&data))?;
        prepare(&data, mark.as_deref(), cancel)?;

        let folder = safe_relative(request.selection.folder())
            .ok_or_else(|| Error::SelectionNotFound(vec![request.selection.folder().into()]))?;
        let root = data.join(&folder);
        fs::create_dir_all(&root).map_err(Error::io(&root))?;
        summary.refused_links = self.add_links(request, &staging, &root, &folder, cancel)?;
        check_selection(&request.selection, &data, &summary)?;

        let conflicts = merge::conflicts(&root, &request.destination)?;
        let policy = if conflicts.is_empty() {
            ConflictPolicy::Skip // Only for an item that appears at the last moment.
        } else {
            let relative: Vec<PathBuf> = conflicts
                .iter()
                .filter_map(|path| path.strip_prefix(&request.destination).ok())
                .map(Path::to_owned)
                .collect();
            decisions.conflicts(&relative).ok_or(Error::Cancelled)?
        };
        cancel.check()?;
        summary.merge = merge::merge(&root, &request.destination, policy, &staging)?;
        Ok(summary)
    }

    fn add_links(
        &self,
        request: &ExtractRequest,
        staging: &Staging,
        root: &Path,
        folder: &Path,
        cancel: &CancelToken,
    ) -> Result<Vec<String>> {
        let entries: Vec<&Entry> = request
            .archive
            .entries
            .iter()
            .filter(|entry| entry.is_link && request.selection.contains(&entry.path))
            .collect();
        if entries.is_empty() {
            return Ok(Vec::new());
        }
        let targets = self.link_targets(request, &entries, staging, cancel)?;
        let mut refused = Vec::new();
        let mut wanted = Vec::new();
        for (entry, target) in entries.iter().zip(targets) {
            let path = safe_relative(&entry.path)
                .and_then(|path| Some(path.strip_prefix(folder).ok()?.to_owned()))
                .filter(|path| !path.as_os_str().is_empty());
            match (path, target) {
                (Some(path), Some(target)) => wanted.push(Link { path, target }),
                _ => refused.push(entry.path.clone()),
            }
        }
        let outside = links::create(root, wanted)?;
        refused.extend(outside.iter().map(|path| folder.join(path).display().to_string()));
        Ok(refused)
    }

    /// Finds where each link points. `None` means that the target could not be read.
    fn link_targets(
        &self,
        request: &ExtractRequest,
        entries: &[&Entry],
        staging: &Staging,
        cancel: &CancelToken,
    ) -> Result<Vec<Option<String>>> {
        let mut targets: Vec<Option<String>> =
            entries.iter().map(|entry| entry.link_target.clone()).collect();
        let stored: Vec<(usize, usize)> = entries
            .iter()
            .enumerate()
            .filter(|(index, _)| targets[*index].is_none())
            .filter_map(|(index, entry)| Some((index, entry.size?)))
            .filter(|(_, size)| (1..=MAX_TARGET).contains(size))
            .map(|(index, size)| (index, size as usize))
            .collect();
        if stored.is_empty() {
            return Ok(targets);
        }
        let mut list_number = 0;
        let mut read = |items: &[(usize, usize)]| -> Result<Option<Vec<u8>>> {
            let names: Vec<&str> =
                items.iter().map(|(index, _)| entries[*index].path.as_str()).collect();
            let expected: usize = items.iter().map(|(_, size)| size).sum();
            list_number += 1;
            let list_file = staging.list_file(list_number);
            let args = command::contents(&request.archive.path, &names, &list_file)?;
            let mut bytes = Vec::new();
            let password = request.password.as_ref();
            let outcome = process::run(&self.program, &args, password, cancel, |piece| {
                if bytes.len() <= expected {
                    bytes.extend_from_slice(piece);
                }
            })?;
            match outcome.into_result() {
                Ok(_) => Ok((bytes.len() == expected).then_some(bytes)),
                Err(Error::Damaged(_) | Error::WrongPasswordOrDamaged(_)) => Ok(None),
                Err(error) => Err(error),
            }
        };
        // 7zz writes the items in the order of the archive, one after the other. If the total
        // is not as expected, for example because a name is not unique, read them one by one.
        if let Some(bytes) = read(&stored)? {
            let mut rest = &bytes[..];
            for (index, size) in stored {
                let (target, after) = rest.split_at(size);
                targets[index] = String::from_utf8(target.to_vec()).ok();
                rest = after;
            }
        } else if stored.len() > 1 {
            for item in stored {
                let bytes = read(&[item])?;
                targets[item.0] = bytes.and_then(|bytes| String::from_utf8(bytes).ok());
            }
        }
        Ok(targets)
    }
}

/// Whether `dir` has anything other than empty folders.
fn has_files(dir: &Path) -> bool {
    fs::read_dir(dir).is_ok_and(|items| {
        items.flatten().any(|item| {
            !item.file_type().is_ok_and(|kind| kind.is_dir()) || has_files(&item.path())
        })
    })
}

/// Copies the quarantine mark, and checks that `7zz` really created no links.
fn prepare(dir: &Path, mark: Option<&[u8]>, cancel: &CancelToken) -> Result<()> {
    if let Some(mark) = mark {
        quarantine::apply(dir, mark).map_err(Error::io(dir))?;
    }
    for item in fs::read_dir(dir).map_err(Error::io(dir))? {
        cancel.check()?;
        let item = item.map_err(Error::io(dir))?;
        let path = item.path();
        let kind = item.file_type().map_err(Error::io(&path))?;
        if kind.is_symlink() {
            return Err(Error::Io(path, io::ErrorKind::InvalidData.into()));
        }
        if kind.is_dir() {
            prepare(&path, mark, cancel)?;
        } else if let Some(mark) = mark {
            quarantine::apply(&path, mark).map_err(Error::io(&path))?;
        }
    }
    Ok(())
}

/// `7zz` ends without an error when a name matches nothing. That happens if the name that it
/// lists is not the real one, for example because of a line break.
fn check_selection(selection: &Selection, data: &Path, summary: &ExtractSummary) -> Result<()> {
    let Selection::Items { paths, .. } = selection else { return Ok(()) };
    if !summary.damaged.is_empty() {
        return Ok(());
    }
    let missing: Vec<String> = paths
        .iter()
        .filter(|path| {
            let exists = safe_relative(path)
                .is_some_and(|path| fs::symlink_metadata(data.join(path)).is_ok());
            !exists && !summary.refused_links.contains(path)
        })
        .cloned()
        .collect();
    if missing.is_empty() { Ok(()) } else { Err(Error::SelectionNotFound(missing)) }
}
