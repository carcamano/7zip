// ui/app.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! The state of the window and the flow from one step to the next.

use std::path::{Path, PathBuf};
use std::process::Command as Process;

use eframe::egui::{self, RichText, Ui};

use super::browser::Browser;
use super::dialogs::{self, CreateDialog, ExtractDialog, PasswordDialog, Reply};
use super::job::{Job, Outcome};
use super::menu::{Available, Command, MenuBar};
use super::open::OpenQueue;
use super::{settings, style, text};
use crate::engine::{
    self, Archive, Engine, Error, ExtractRequest, ExtractSummary, Password, Selection, Tree,
};

/// Dropping one file with such a name opens it. Other files start a new archive.
const ARCHIVE_EXTENSIONS: &str = "001 7z apfs apk ar arj bz2 cab chm cpio cramfs deb dmg epub ext \
    ext4 fat gz hfs ipa iso jar lha lzh lzma msi nsis ntfs pkg qcow2 r00 rar rpm squashfs swm tar \
    taz tbz tbz2 tgz txz tzst udf vdi vhd vhdx vmdk whl wim xar xip xz z zip zipx zst";

enum Dialog {
    Password(PasswordDialog, Protected),
    Extract(ExtractDialog),
    Create(CreateDialog),
    Message { title: String, body: String },
}

/// An operation that can need a password. It is repeated after the user has entered one.
#[derive(Clone)]
enum Protected {
    Open(PathBuf),
    Extract { selection: Selection, destination: PathBuf },
    Test,
}

/// A line above the list with the result of the last operation.
struct Notice {
    text: String,
    show_in_finder: Option<PathBuf>,
}

enum Program {
    Searching,
    Missing,
    Found(Engine, String),
}

pub struct App {
    program: Program,
    browser: Option<Browser>,
    /// The password of the open archive, once it is known to be right.
    password: Option<Password>,
    job: Option<Job>,
    /// The operation in `job`, if it can need a password.
    protected: Option<(Protected, Option<Password>)>,
    dialog: Option<Dialog>,
    notice: Option<Notice>,
    /// Files of a drop that may not be complete yet.
    dropped: Vec<PathBuf>,
    /// Files that macOS asked the app to open.
    opened: OpenQueue,
    menu: Option<MenuBar>,
    title: String,
}

impl App {
    pub fn new(ctx: &egui::Context, menu: Option<MenuBar>, opened: OpenQueue) -> Self {
        style::apply(ctx);
        opened.connect(ctx);
        let mut app = Self {
            program: Program::Searching,
            browser: None,
            password: None,
            job: None,
            protected: None,
            dialog: None,
            notice: None,
            dropped: Vec::new(),
            opened,
            menu,
            title: String::new(),
        };
        app.find_program(ctx, None);
        app
    }

    /// Checks the program that the user chose, now or earlier, or looks for an installed one.
    fn find_program(&mut self, ctx: &egui::Context, chosen: Option<PathBuf>) {
        if chosen.is_none() {
            self.program = Program::Searching;
        }
        self.job = Some(Job::start(ctx, text::SEARCHING.into(), move |_| {
            Outcome::Program(if let Some(path) = chosen {
                let result = engine::verify(&path);
                if result.is_ok() {
                    // Without the setting the user has to choose again next time.
                    let _ = settings::set_program(&path);
                }
                Some(result)
            } else {
                settings::program()
                    .and_then(|path| engine::verify(&path).ok())
                    .or_else(engine::find_installed)
                    .map(Ok)
            })
        }));
    }

    fn engine(&self) -> Option<&Engine> {
        match &self.program {
            Program::Found(engine, _) => Some(engine),
            _ => None,
        }
    }

    fn available(&self) -> Available {
        Available {
            idle: self.job.is_none() && self.dialog.is_none(),
            program: self.engine().is_some(),
            archive: self.browser.is_some(),
            selection: self.browser.as_ref().is_some_and(Browser::has_selection),
        }
    }

    fn command(&mut self, ctx: &egui::Context, command: Command) {
        if !self.available().allows(command) {
            return;
        }
        let archive = self.browser.as_ref().map(|browser| browser.archive.path.clone());
        match command {
            Command::Open => {
                if let Some(path) = rfd::FileDialog::new().pick_file() {
                    self.run(ctx, Protected::Open(path), None);
                }
            }
            Command::NewArchive => {
                self.dialog = Some(Dialog::Create(CreateDialog::new(Vec::new())));
            }
            Command::ChooseProgram => {
                if let Some(path) = rfd::FileDialog::new().pick_file() {
                    self.find_program(ctx, Some(path));
                }
            }
            Command::ExtractAll | Command::ExtractSelected => {
                let only_selected = command == Command::ExtractSelected;
                self.dialog =
                    archive.map(|path| Dialog::Extract(ExtractDialog::new(&path, only_selected)));
            }
            Command::Test => self.run_or_ask(ctx, Protected::Test),
        }
    }

    /// Handles files from a drop.
    fn take_files(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if let Some(Dialog::Create(dialog)) = &mut self.dialog {
            dialog.add(paths);
            return;
        }
        if self.dialog.is_some() || self.job.is_some() || self.engine().is_none() {
            return;
        }
        match &paths[..] {
            [path] if is_archive_name(path) && path.is_file() => {
                self.run(ctx, Protected::Open(path.clone()), None);
            }
            _ => self.dialog = Some(Dialog::Create(CreateDialog::new(paths))),
        }
    }

    /// Handles files that macOS asked the app to open. It is the same as a drop, but a single file
    /// is always opened as an archive: it is never added to a new one.
    fn open_files(&mut self, ctx: &egui::Context, paths: Vec<PathBuf>) {
        // egui does not know if the window is in the Dock. If it is not, this does nothing.
        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        match &paths[..] {
            [path] if path.is_file() => {
                if self.available().idle {
                    self.run(ctx, Protected::Open(path.clone()), None);
                }
            }
            _ => self.take_files(ctx, paths),
        }
    }

    /// Starts an operation on the open archive, after asking for a password if needed.
    fn run_or_ask(&mut self, ctx: &egui::Context, operation: Protected) {
        let encrypted = self.browser.as_ref().is_some_and(|b| b.archive.is_encrypted());
        if encrypted && self.password.is_none() {
            self.ask_password(operation, false);
        } else {
            let password = self.password.clone();
            self.run(ctx, operation, password);
        }
    }

    fn ask_password(&mut self, operation: Protected, wrong: bool) {
        let name = match &operation {
            Protected::Open(path) => file_name(path),
            _ => self.browser.as_ref().map(Browser::name).unwrap_or_default(),
        };
        self.dialog = Some(Dialog::Password(PasswordDialog::new(name, wrong), operation));
    }

    fn run(&mut self, ctx: &egui::Context, operation: Protected, password: Option<Password>) {
        let Some(engine) = self.engine().cloned() else { return };
        self.protected = Some((operation.clone(), password.clone()));
        self.notice = None;
        let archive = self.browser.as_ref().map(|browser| browser.archive.clone());
        let name = archive.as_ref().map(|archive| file_name(&archive.path)).unwrap_or_default();
        let job = match (operation, archive) {
            (Protected::Open(path), _) => {
                Job::start(ctx, text::opening(&file_name(&path)), move |job| {
                    let archive = engine.open(&path, password.as_ref(), &job.cancel);
                    Outcome::Opened(archive.map(|archive| {
                        let tree = Tree::new(&archive);
                        (archive, tree)
                    }))
                })
            }
            (Protected::Extract { selection, destination }, Some(archive)) => {
                Job::start(ctx, text::extracting(&name), move |job| {
                    let request =
                        ExtractRequest { archive: &archive, password, selection, destination };
                    let (mut decisions, progress) = (job, job.progress());
                    Outcome::Extracted(engine.extract(
                        &request,
                        &mut decisions,
                        &job.cancel,
                        progress,
                    ))
                })
            }
            (Protected::Test, Some(archive)) => Job::start(ctx, text::testing(&name), move |job| {
                let (password, progress) = (password.as_ref(), job.progress());
                Outcome::Tested(engine.test(&archive, password, &job.cancel, progress))
            }),
            (_, None) => return,
        };
        self.job = Some(job);
    }

    fn finish(&mut self, outcome: Outcome) {
        let protected = self.protected.take();
        let error = match outcome {
            Outcome::Program(result) => {
                self.program_found(result);
                return;
            }
            Outcome::Opened(Ok((archive, tree))) => {
                self.accept_password(protected);
                self.show_archive(archive, tree);
                return;
            }
            Outcome::Extracted(Ok(summary)) => {
                if summary.damaged.is_empty() {
                    self.accept_password(protected);
                }
                self.extracted(&summary);
                return;
            }
            Outcome::Tested(Ok(warnings)) => {
                self.accept_password(protected);
                self.dialog = Some(if warnings.is_empty() {
                    let name = self.browser.as_ref().map(Browser::name).unwrap_or_default();
                    Dialog::Message { title: name, body: text::TEST_GOOD.into() }
                } else {
                    Dialog::Message { title: text::DONE_WITH_NOTES.into(), body: warnings }
                });
                return;
            }
            Outcome::Created(Ok((path, warnings))) => {
                self.notice = Some(Notice {
                    text: text::created(&file_name(&path)),
                    show_in_finder: Some(path),
                });
                if !warnings.is_empty() {
                    self.dialog = Some(Dialog::Message {
                        title: text::DONE_WITH_NOTES.into(),
                        body: text::create_notes(&warnings),
                    });
                }
                return;
            }
            Outcome::Opened(Err(error))
            | Outcome::Extracted(Err(error))
            | Outcome::Tested(Err(error))
            | Outcome::Created(Err(error)) => error,
        };
        match (error, protected) {
            (Error::Cancelled, _) => {}
            (Error::PasswordRequired | Error::WrongPassword, Some((operation, password))) => {
                self.password = None;
                self.ask_password(operation, password.is_some());
            }
            (error, _) => {
                if matches!(error, Error::WrongPasswordOrDamaged(_)) {
                    self.password = None;
                }
                self.dialog = Some(Dialog::Message {
                    title: text::FAILED_TITLE.into(),
                    body: text::error(&error),
                });
            }
        }
    }

    fn accept_password(&mut self, protected: Option<(Protected, Option<Password>)>) {
        if let Some((_, password)) = protected {
            self.password = password;
        }
    }

    fn program_found(&mut self, result: Option<engine::Result<(Engine, String)>>) {
        match result {
            Some(Ok((engine, version))) => self.program = Program::Found(engine, version),
            Some(Err(error)) => {
                self.dialog = Some(Dialog::Message {
                    title: text::FAILED_TITLE.into(),
                    body: text::error(&error),
                });
            }
            None => self.program = Program::Missing,
        }
    }

    fn show_archive(&mut self, archive: Archive, tree: Tree) {
        self.browser = Some(Browser::new(archive, tree));
    }

    fn extracted(&mut self, summary: &ExtractSummary) {
        self.notice = Some(Notice {
            text: text::extracted_to(&summary.destination),
            show_in_finder: Some(summary.destination.clone()),
        });
        let notes = text::extract_notes(summary);
        if !notes.is_empty() {
            self.dialog =
                Some(Dialog::Message { title: text::DONE_WITH_NOTES.into(), body: notes });
        }
    }

    fn show_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dialog) = self.dialog.take() else { return };
        // The dialog is put back unless it is finished.
        match &mut dialog {
            Dialog::Message { title, body } => {
                if dialogs::message(ctx, title, body) {
                    return;
                }
            }
            Dialog::Password(input, operation) => match input.show(ctx) {
                Reply::Wait => {}
                Reply::Cancel => return,
                Reply::Done(password) => {
                    let operation = operation.clone();
                    self.run(ctx, operation, Some(password));
                    return;
                }
            },
            Dialog::Extract(input) => match input.show(ctx) {
                Reply::Wait => {}
                Reply::Cancel => return,
                Reply::Done(destination) => {
                    let selection = match &self.browser {
                        Some(browser) if input.only_selected => browser.selected(),
                        _ => Selection::Everything,
                    };
                    self.run_or_ask(ctx, Protected::Extract { selection, destination });
                    return;
                }
            },
            Dialog::Create(input) => match input.show(ctx) {
                Reply::Wait => {}
                Reply::Cancel => return,
                Reply::Done(request) => {
                    let Some(engine) = self.engine().cloned() else { return };
                    let title = text::creating(&file_name(&request.output));
                    self.notice = None;
                    self.job = Some(Job::start(ctx, title, move |job| {
                        let result = engine.create(&request, &job.cancel, job.progress());
                        Outcome::Created(result.map(|warnings| (request.output, warnings)))
                    }));
                    return;
                }
            },
        }
        self.dialog = Some(dialog);
    }

    /// Handles news from the job, the menu and macOS.
    pub fn update(&mut self, ctx: &egui::Context) {
        if let Some(outcome) = self.job.as_mut().and_then(Job::poll) {
            self.job = None;
            self.finish(outcome);
        }
        if self.job.as_ref().is_some_and(Job::doubts_password) {
            self.password = None;
        }
        while let Some(command) = self.menu.as_ref().and_then(MenuBar::next) {
            self.command(ctx, command);
        }
        // Until `7zz` is found, the files stay in the queue.
        while self.engine().is_some()
            && let Some(paths) = self.opened.next()
        {
            self.open_files(ctx, paths);
        }
        if let Some(menu) = &self.menu {
            menu.update(self.available());
        }
        let title = match &self.browser {
            Some(browser) => format!("{} – {}", text::printable(&browser.name()), text::APP_NAME),
            None => text::APP_NAME.into(),
        };
        if title != self.title {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            self.title = title;
        }
    }

    /// Draws the window.
    pub fn show(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let dropped: Vec<PathBuf> = ctx.input(|input| {
            input.raw.dropped_files.iter().map(|file| file.path().to_owned()).collect()
        });
        if dropped.is_empty() {
            let paths = std::mem::take(&mut self.dropped);
            self.take_files(&ctx, paths);
        } else {
            // The system reports each file on its own, so the next frame can have more.
            self.dropped.extend(dropped);
            ctx.request_repaint();
        }
        if self.available().idle
            && !ctx.text_edit_focused()
            && let Some(browser) = &mut self.browser
        {
            browser.keyboard(&ctx);
        }

        self.toolbar(ui);
        self.status_bar(ui);
        self.notices(ui);
        let frame = egui::Frame::new().fill(ui.visuals().extreme_bg_color);
        egui::CentralPanel::no_frame().frame(frame).show(ui, |ui| match &mut self.browser {
            Some(browser) => {
                egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                    browser.path_bar(ui);
                });
                browser.list(ui);
            }
            None => self.empty(ui),
        });

        if let Some(job) = &mut self.job {
            dialogs::progress(&ctx, job);
        } else {
            self.show_dialog(&ctx);
        }
        if ctx.input(|input| !input.raw.hovered_files.is_empty()) {
            drop_overlay(&ctx);
        }
    }

    fn toolbar(&mut self, ui: &mut Ui) {
        let available = self.available();
        let mut clicked = None;
        egui::Panel::top("toolbar")
            .frame(egui::Frame::side_top_panel(ui.style()).inner_margin(8))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (label, command) in [
                        (text::OPEN, Command::Open),
                        (text::NEW_ARCHIVE, Command::NewArchive),
                        (text::EXTRACT_ALL, Command::ExtractAll),
                        (text::EXTRACT_SELECTED, Command::ExtractSelected),
                        (text::TEST, Command::Test),
                    ] {
                        if command == Command::ExtractAll {
                            ui.separator();
                        }
                        let button = egui::Button::new(label);
                        if ui.add_enabled(available.allows(command), button).clicked() {
                            clicked = Some(command);
                        }
                    }
                });
            });
        if let Some(command) = clicked {
            self.command(&ui.ctx().clone(), command);
        }
    }

    fn status_bar(&self, ui: &mut Ui) {
        egui::Panel::bottom("status").show(ui, |ui| {
            ui.horizontal(|ui| {
                if let Some(browser) = &self.browser {
                    ui.label(browser.status());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if let Program::Found(engine, version) = &self.program {
                        ui.weak(text::program(version))
                            .on_hover_text(engine.program.display().to_string());
                    }
                    if let Some(browser) = &self.browser {
                        ui.weak(&browser.archive.format);
                    }
                });
            });
        });
    }

    fn notices(&mut self, ui: &mut Ui) {
        let problems =
            self.browser.as_ref().map(|browser| browser.archive.problems.as_str()).unwrap_or("");
        if !problems.is_empty() {
            egui::Panel::top("problems").show(ui, |ui| {
                let color = ui.visuals().warn_fg_color;
                ui.colored_label(color, text::PROBLEMS);
                ui.label(text::printable(problems));
            });
        }
        let mut close = false;
        if let Some(notice) = &self.notice {
            egui::Panel::top("notice").show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        close = ui.button(text::CLOSE).clicked();
                        if let Some(path) = &notice.show_in_finder
                            && ui.button(text::SHOW_IN_FINDER).clicked()
                        {
                            show_in_finder(path);
                        }
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let label = egui::Label::new(text::printable(&notice.text));
                            ui.add(label.truncate());
                        });
                    });
                });
            });
        }
        if close {
            self.notice = None;
        }
    }

    /// Shown while no archive is open.
    fn empty(&mut self, ui: &mut Ui) {
        let idle = self.available().idle;
        let mut look_again = false;
        let mut choose = false;
        ui.vertical_centered(|ui| {
            ui.add_space((ui.available_height() * 0.36).max(20.0));
            match &self.program {
                Program::Searching => {
                    ui.weak(text::SEARCHING);
                }
                Program::Found(..) => {
                    ui.heading(text::EMPTY_TITLE);
                    ui.weak(text::EMPTY_HINT);
                }
                Program::Missing => {
                    ui.set_max_width(440.0);
                    ui.heading(text::MISSING_TITLE);
                    ui.label(text::MISSING_TEXT);
                    ui.label(RichText::new(text::MISSING_COMMAND).strong());
                    ui.add_space(8.0);
                    ui.add_enabled_ui(idle, |ui| {
                        look_again = ui.button(text::LOOK_AGAIN).clicked();
                        choose = ui.button(text::CHOOSE_PROGRAM).clicked();
                    });
                }
            }
        });
        let ctx = ui.ctx().clone();
        if look_again {
            self.find_program(&ctx, None);
        }
        if choose {
            self.command(&ctx, Command::ChooseProgram);
        }
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.update(ctx);
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Stops 7zz and removes unfinished files.
        self.job = None;
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

fn is_archive_name(path: &Path) -> bool {
    let extension = path.extension().unwrap_or_default().to_string_lossy().to_lowercase();
    let is_part = extension.len() == 3 && extension.bytes().all(|byte| byte.is_ascii_digit());
    is_part || ARCHIVE_EXTENSIONS.split_whitespace().any(|known| known == extension)
}

/// Opens a folder, or shows a file in its folder.
fn show_in_finder(path: &Path) {
    let mut command = Process::new("/usr/bin/open");
    if !path.is_dir() {
        command.arg("-R");
    }
    // The path is absolute, so it cannot be taken for an option.
    let _ = command.arg(path).status();
}

fn drop_overlay(ctx: &egui::Context) {
    let layer = egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("drop"));
    let painter = ctx.layer_painter(layer);
    let rect = ctx.content_rect();
    let visuals = ctx.global_style().visuals.clone();
    painter.rect_filled(rect, 0, visuals.selection.bg_fill.gamma_multiply(0.88));
    let font = egui::TextStyle::Heading.resolve(&ctx.global_style());
    let color = visuals.selection.stroke.color;
    painter.text(rect.center(), egui::Align2::CENTER_CENTER, text::DROP_HINT, font, color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn archive_names() {
        for name in ["a.zip", "A.7Z", "a.7z.002", "a.tar.gz"] {
            assert!(is_archive_name(Path::new(name)), "{name}");
        }
        for name in ["a.txt", "zip", "photo.2024", "folder"] {
            assert!(!is_archive_name(Path::new(name)), "{name}");
        }
    }
}
