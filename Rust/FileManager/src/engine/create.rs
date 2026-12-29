// engine/create.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Creates and tests archives.

use std::collections::HashSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::process::{self, CancelToken};
use super::progress::{Progress, ProgressParser};
use super::staging::{Staging, rename_new};
use super::{Archive, Engine, Error, Password, Result, command};

/// The formats that this program creates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    SevenZip,
    Zip,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::SevenZip => "7z",
            Self::Zip => "zip",
        }
    }
}

/// The compression levels of `7zz`, from no compression to the strongest.
pub const LEVELS: [u8; 6] = [0, 1, 3, 5, 7, 9];

#[derive(Clone, Debug)]
pub struct CreateRequest {
    pub sources: Vec<PathBuf>,
    pub output: PathBuf,
    pub format: Format,
    pub level: u8,
    pub password: Option<Password>,
    /// Encrypt the names as well. Only the 7z format can do this.
    pub hide_names: bool,
    /// The user agreed to replace an existing file.
    pub replace: bool,
}

impl CreateRequest {
    /// Finds the problems that can be known before the work starts.
    pub fn check(&self) -> Result<()> {
        if let (Format::Zip, Some(password)) = (self.format, &self.password)
            && (!password.as_str().is_ascii() || password.as_str().len() > 99)
        {
            return Err(Error::InvalidZipPassword);
        }
        // An archive has each source at its top level, so the names must be different. Most
        // Mac volumes do not distinguish upper and lower case.
        let mut names = HashSet::new();
        for source in &self.sources {
            let name = source.file_name().unwrap_or_default().to_string_lossy();
            if !names.insert(name.to_lowercase()) {
                return Err(Error::DuplicateName(name.into_owned()));
            }
        }
        let folder = self.output.parent().unwrap_or(Path::new("/"));
        let folder = folder.canonicalize().map_err(Error::io(folder))?;
        for source in &self.sources {
            let is_real_folder = fs::symlink_metadata(source).map_err(Error::io(source))?.is_dir();
            if is_real_folder
                && folder.starts_with(source.canonicalize().map_err(Error::io(source))?)
            {
                return Err(Error::OutputInsideSource(source.clone()));
            }
        }
        if !self.replace && fs::symlink_metadata(&self.output).is_ok() {
            return Err(Error::OutputExists(self.output.clone()));
        }
        Ok(())
    }
}

impl Engine {
    /// Creates an archive and returns the warnings of `7zz`, such as files it could not read.
    ///
    /// The archive gets its final name only when it is complete.
    pub fn create(
        &self,
        request: &CreateRequest,
        cancel: &CancelToken,
        on_progress: impl FnMut(Progress),
    ) -> Result<String> {
        request.check()?;
        let folder = request.output.parent().unwrap_or(Path::new("/"));
        let staging = Staging::near(folder)?;
        fs::create_dir(staging.data()).map_err(Error::io(staging.data()))?;
        let unfinished = staging.data().join("new").with_extension(request.format.extension());
        let args = command::create(request, &unfinished, &staging.list_file(0))?;
        let warnings =
            self.run(&args, request.password.as_ref(), cancel, on_progress)?.into_result()?;
        let output = &request.output;
        if request.replace {
            fs::rename(&unfinished, output).map_err(Error::io(output))?;
        } else {
            rename_new(&unfinished, output).map_err(|error| match error.kind() {
                io::ErrorKind::AlreadyExists => Error::OutputExists(output.clone()),
                _ => Error::Io(output.clone(), error),
            })?;
        }
        Ok(warnings)
    }

    /// Reads the whole archive and compares the checksums. Returns warnings.
    pub fn test(
        &self,
        archive: &Archive,
        password: Option<&Password>,
        cancel: &CancelToken,
        on_progress: impl FnMut(Progress),
    ) -> Result<String> {
        self.run(&command::test(&archive.path), password, cancel, on_progress)?
            .into_items_result(archive.entries.iter())
    }

    fn run(
        &self,
        args: &[std::ffi::OsString],
        password: Option<&Password>,
        cancel: &CancelToken,
        mut on_progress: impl FnMut(Progress),
    ) -> Result<process::Outcome> {
        let mut parser = ProgressParser::default();
        process::run(&self.program, args, password, cancel, |bytes| {
            if let Some(progress) = parser.feed(bytes) {
                on_progress(progress);
            }
        })
    }
}
