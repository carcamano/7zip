// ui/mod.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! The window. It starts operations of the `engine` module in the background and shows
//! their results.

mod app;
mod browser;
mod dialogs;
mod job;
mod menu;
mod open;
mod settings;
mod style;
pub mod text;

pub use app::App;
pub use menu::MenuBar;
pub use open::{OpenHandler, OpenQueue};
