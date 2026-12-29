// ui/menu.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! The menu bar of macOS.

use std::cell::Cell;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui;
use muda::accelerator::{Accelerator, Code, Modifiers};
use muda::{AboutMetadata, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};

use super::text;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Open,
    NewArchive,
    ChooseProgram,
    ExtractAll,
    ExtractSelected,
    Test,
}

impl Command {
    const ALL: [Self; 6] = [
        Self::Open,
        Self::NewArchive,
        Self::ChooseProgram,
        Self::ExtractAll,
        Self::ExtractSelected,
        Self::Test,
    ];

    fn id(self) -> String {
        format!("{self:?}")
    }

    fn label(self) -> &'static str {
        match self {
            Self::Open => text::OPEN,
            Self::NewArchive => text::NEW_ARCHIVE,
            Self::ChooseProgram => text::CHOOSE_PROGRAM,
            Self::ExtractAll => text::EXTRACT_ALL,
            Self::ExtractSelected => text::EXTRACT_SELECTED,
            Self::Test => text::TEST,
        }
    }

    fn shortcut(self) -> Option<Accelerator> {
        let shift = Modifiers::META | Modifiers::SHIFT;
        let (modifiers, code) = match self {
            Self::Open => (Modifiers::META, Code::KeyO),
            Self::NewArchive => (Modifiers::META, Code::KeyN),
            Self::ChooseProgram => return None,
            Self::ExtractAll => (Modifiers::META, Code::KeyE),
            Self::ExtractSelected => (shift, Code::KeyE),
            Self::Test => (Modifiers::META, Code::KeyT),
        };
        Some(Accelerator::new(modifiers, code))
    }
}

/// Which commands can be used now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Available {
    /// No dialog is open and nothing is running.
    pub idle: bool,
    pub program: bool,
    pub archive: bool,
    pub selection: bool,
}

impl Available {
    pub fn allows(self, command: Command) -> bool {
        self.idle
            && match command {
                Command::ChooseProgram => true,
                Command::Open | Command::NewArchive => self.program,
                Command::ExtractAll | Command::Test => self.program && self.archive,
                Command::ExtractSelected => self.program && self.selection,
            }
    }
}

pub struct MenuBar {
    /// Removing it would remove the menu from the screen.
    _menu: Menu,
    items: Vec<(Command, MenuItem)>,
    commands: Receiver<Command>,
    shown: Cell<Option<Available>>,
}

impl MenuBar {
    /// Must be called in the main thread, after the application has started.
    pub fn install(ctx: &egui::Context) -> Result<Self, muda::Error> {
        let items = Command::ALL.map(|command| {
            (command, MenuItem::with_id(command.id(), command.label(), false, command.shortcut()))
        });
        let [open, new, choose, all, selected, test] = items.each_ref().map(|(_, item)| item);
        let line = PredefinedMenuItem::separator;
        let about = AboutMetadata {
            name: Some(text::APP_NAME.into()),
            version: Some(env!("CARGO_PKG_VERSION").into()),
            credits: Some(text::ABOUT.into()),
            ..AboutMetadata::default()
        };
        let menu = Menu::with_items(&[
            &Submenu::with_items(
                text::APP_NAME,
                true,
                &[
                    &PredefinedMenuItem::about(None, Some(about)),
                    &line(),
                    &PredefinedMenuItem::hide(None),
                    &PredefinedMenuItem::hide_others(None),
                    &PredefinedMenuItem::show_all(None),
                    &line(),
                    &PredefinedMenuItem::quit(None),
                ],
            )?,
            &Submenu::with_items(
                text::MENU_FILE,
                true,
                &[open, new, &line(), choose, &line(), &PredefinedMenuItem::close_window(None)],
            )?,
            &Submenu::with_items(text::MENU_ARCHIVE, true, &[all, selected, &line(), test])?,
            &Submenu::with_items(
                text::MENU_WINDOW,
                true,
                &[&PredefinedMenuItem::minimize(None), &PredefinedMenuItem::maximize(None)],
            )?,
        ])?;
        menu.init_for_nsapp();

        let (sender, commands) = channel();
        let ctx = ctx.clone();
        MenuEvent::set_event_handler(Some(Arc::new(move |event: MenuEvent| {
            let command = Command::ALL.into_iter().find(|command| *event.id() == command.id());
            if let Some(command) = command {
                let _ = sender.send(command);
                ctx.request_repaint();
            }
        })));
        Ok(Self { _menu: menu, items: items.into(), commands, shown: Cell::new(None) })
    }

    pub fn next(&self) -> Option<Command> {
        self.commands.try_recv().ok()
    }

    pub fn update(&self, available: Available) {
        if self.shown.replace(Some(available)) != Some(available) {
            for (command, item) in &self.items {
                item.set_enabled(available.allows(*command));
            }
        }
    }
}
