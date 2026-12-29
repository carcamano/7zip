// engine/mod.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! Everything that talks to the `7zz` program or to the file system.
//! Nothing here depends on the window, so all of it can be tested without one.

mod command;
mod create;
mod error;
mod extract;
mod links;
mod listing;
mod locate;
mod merge;
mod process;
mod progress;
mod quarantine;
mod staging;
mod tree;

use std::path::PathBuf;

pub use create::{CreateRequest, Format, LEVELS};
pub use error::{Error, Result};
pub use extract::{Decisions, ExtractRequest, ExtractSummary, Selection};
pub use listing::{Archive, Entry};
pub use locate::{find_installed, verify};
pub use merge::{ConflictPolicy, MergeReport, is_bundle};
pub use process::CancelToken;
pub use progress::Progress;
pub use quarantine::QUARANTINE;
pub use tree::{NodeId, ROOT, Tree};

/// An installed `7zz` program.
#[derive(Clone, Debug)]
pub struct Engine {
    pub program: PathBuf,
}

/// A password. It never appears in `Debug` output, so it cannot reach a log by accident.
#[derive(Clone, PartialEq, Eq)]
pub struct Password(String);

impl Password {
    /// `7zz` reads the password as one line, so a line break or a NUL cannot be part of it.
    pub fn new(text: &str) -> Result<Self> {
        if text.is_empty() || text.contains(['\n', '\0']) {
            return Err(Error::InvalidPassword);
        }
        Ok(Self(text.to_owned()))
    }

    fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Debug for Password {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Password(hidden)")
    }
}
