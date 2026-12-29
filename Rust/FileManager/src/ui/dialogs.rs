// ui/dialogs.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

//! The dialogs of the window. Each one keeps its own input and returns what the user chose.

use std::path::{Path, PathBuf};

use eframe::egui::{self, Key, Modal, RichText, ScrollArea, TextEdit, Ui};

use super::job::{Answer, Job, Question};
use super::text;
use crate::engine::{ConflictPolicy, CreateRequest, Error, Format, LEVELS, Password, is_bundle};

const WIDTH: f32 = 420.0;

/// Shows a dialog in front of the window. Returns `true` as the second value if the user
/// pressed Escape.
fn modal<T>(ctx: &egui::Context, id: &str, content: impl FnOnce(&mut Ui) -> T) -> (T, bool) {
    let response = Modal::new(egui::Id::unique(id))
        .frame(egui::Frame::window(&ctx.global_style()).inner_margin(18))
        .show(ctx, |ui| {
            ui.set_width(WIDTH);
            content(ui)
        });
    let escape = ctx.input_mut(|input| input.consume_key(egui::Modifiers::NONE, Key::Escape));
    (response.inner, escape)
}

/// Shows buttons at the right side. The last one is the main button.
fn buttons<const N: usize>(ui: &mut Ui, labels: [(&str, bool); N]) -> Option<usize> {
    let mut clicked = None;
    ui.add_space(8.0);
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        for (index, (label, enabled)) in labels.into_iter().enumerate().rev() {
            let main = index == N - 1;
            let mut button = egui::Button::new(label).min_size(egui::vec2(76.0, 0.0));
            if main && enabled {
                let visuals = ui.visuals();
                button =
                    egui::Button::new(RichText::new(label).color(visuals.selection.stroke.color))
                        .min_size(egui::vec2(76.0, 0.0))
                        .fill(visuals.selection.bg_fill);
            }
            if ui.add_enabled(enabled, button).clicked() {
                clicked = Some(index);
            }
        }
    });
    clicked
}

fn password_field(
    ui: &mut Ui,
    value: &mut String,
    label: &str,
    hint: &str,
    show: bool,
) -> egui::Response {
    let response = ui.add(
        TextEdit::singleline(value)
            .password(!show)
            .hint_text(hint.to_owned())
            .desired_width(f32::INFINITY),
    );
    name_field(&response, label);
    response
}

/// Gives a field a name for screen readers.
fn name_field(response: &egui::Response, label: &str) {
    response.ctx.accesskit_node_builder(response.id, |node| node.set_label(label.to_owned()));
}

/// Whether the Return key should press the main button. With the focus on another button, the
/// key belongs to that button. A text field gives up the focus when it gets the key.
fn enter_pressed(ui: &Ui) -> bool {
    ui.input(|input| input.key_pressed(Key::Enter))
        && ui.memory(|memory| memory.focused().is_none())
}

fn detail(ui: &mut Ui, id: &str, content: &str) {
    ScrollArea::vertical().id_salt(id).max_height(220.0).show(ui, |ui| {
        ui.add(egui::Label::new(text::printable(content)).wrap());
    });
}

pub fn message(ctx: &egui::Context, title: &str, body: &str) -> bool {
    let (close, escape) = modal(ctx, "message", |ui| {
        ui.heading(title);
        detail(ui, "message text", body);
        buttons(ui, [(text::OK, true)]).is_some() || enter_pressed(ui)
    });
    close || escape
}

/// Shows the progress of an operation, or its question. The operation continues with the
/// answer.
pub fn progress(ctx: &egui::Context, job: &mut Job) {
    if let Some(question) = &job.question {
        let answer = match question {
            Question::Conflicts(paths) => conflicts(ctx, paths),
            Question::KeepDamaged { detail, password_in_doubt } => {
                keep_damaged(ctx, detail, *password_in_doubt)
            }
        };
        if let Some(answer) = answer {
            job.answer(answer);
        }
        return;
    }
    // Most archives open at once. A dialog for a moment would only disturb.
    let delay = std::time::Duration::from_millis(250);
    if let Some(rest) = delay.checked_sub(job.started.elapsed()) {
        ctx.request_repaint_after(rest);
        return;
    }
    let cancelling = job.cancel.is_cancelled();
    let (cancel, escape) = modal(ctx, "progress", |ui| {
        ui.heading(text::printable(&job.title));
        let progress = &job.progress;
        let bar = match progress.percent {
            Some(percent) => egui::ProgressBar::new(f32::from(percent) / 100.0),
            None => egui::ProgressBar::new(0.0).animate(true),
        };
        ui.add(bar.desired_height(10.0));
        ui.label(text::percent(progress.percent, progress.files));
        ui.add(egui::Label::new(RichText::new(text::printable(&progress.name)).weak()).truncate());
        let label = if cancelling { text::CANCELLING } else { text::CANCEL };
        buttons(ui, [(label, !cancelling)]).is_some()
    });
    if cancel || escape {
        job.cancel.cancel();
    }
}

fn conflicts(ctx: &egui::Context, paths: &[PathBuf]) -> Option<Answer> {
    const SHOWN: usize = 100;
    let (clicked, escape) = modal(ctx, "conflicts", |ui| {
        ui.heading(text::CONFLICT_TITLE);
        ui.label(text::conflicts(paths.len()));
        ScrollArea::vertical().max_height(150.0).show(ui, |ui| {
            for path in paths.iter().take(SHOWN) {
                let name = text::printable(&path.display().to_string());
                ui.add(egui::Label::new(RichText::new(name).weak()).truncate());
            }
            if paths.len() > SHOWN {
                ui.weak(text::more(paths.len() - SHOWN));
            }
        });
        ui.label(text::CONFLICT_HINT);
        let labels = [text::CANCEL, text::REPLACE, text::SKIP, text::KEEP_BOTH];
        buttons(ui, labels.map(|label| (label, true)))
    });
    let policy = match clicked {
        Some(1) => Some(ConflictPolicy::Replace),
        Some(2) => Some(ConflictPolicy::Skip),
        Some(3) => Some(ConflictPolicy::Rename),
        Some(_) => None,
        None if escape => None,
        None => return None,
    };
    Some(Answer::Conflicts(policy))
}

fn keep_damaged(ctx: &egui::Context, problems: &str, password_in_doubt: bool) -> Option<Answer> {
    let title = if password_in_doubt { text::PASSWORD_OR_DAMAGED } else { text::DAMAGED_TITLE };
    let (clicked, escape) = modal(ctx, "damaged", |ui| {
        ui.heading(title);
        ui.label(text::DAMAGED_TEXT);
        detail(ui, "damaged text", problems);
        buttons(ui, [(text::KEEP_FILES, true), (text::DISCARD, true)])
    });
    match clicked {
        Some(index) => Some(Answer::KeepDamaged(index == 0)),
        None if escape => Some(Answer::KeepDamaged(false)),
        None => None,
    }
}

/// What a dialog with input returns.
pub enum Reply<T> {
    /// It stays open.
    Wait,
    Cancel,
    Done(T),
}

pub struct PasswordDialog {
    archive: String,
    /// The last password was wrong.
    pub wrong: bool,
    value: String,
    show: bool,
    has_focus: bool,
}

impl PasswordDialog {
    pub fn new(archive: String, wrong: bool) -> Self {
        Self { archive, wrong, value: String::new(), show: false, has_focus: false }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Reply<Password> {
        let password = Password::new(&self.value).ok();
        let (clicked, escape) = modal(ctx, "password", |ui| {
            ui.heading(text::PASSWORD_TITLE);
            ui.label(text::printable(&text::password_for(&self.archive)));
            let field = password_field(ui, &mut self.value, text::PASSWORD, "", self.show);
            if !std::mem::replace(&mut self.has_focus, true) {
                field.request_focus();
            }
            ui.checkbox(&mut self.show, text::PASSWORD_SHOW);
            if self.wrong {
                ui.colored_label(ui.visuals().error_fg_color, text::PASSWORD_WRONG);
            }
            let clicked = buttons(ui, [(text::CANCEL, true), (text::OK, password.is_some())]);
            clicked.or(enter_pressed(ui).then_some(1))
        });
        match (clicked, password) {
            (Some(1), Some(password)) => Reply::Done(password),
            (Some(0), _) => Reply::Cancel,
            _ if escape => Reply::Cancel,
            _ => Reply::Wait,
        }
    }
}

/// A folder with a button to choose another one.
fn folder_row(ui: &mut Ui, label: &str, folder: &mut PathBuf) {
    ui.label(label);
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.button(text::CHOOSE_FOLDER).clicked() {
                let dialog = rfd::FileDialog::new().set_directory(&*folder);
                if let Some(chosen) = dialog.set_can_create_directories(true).pick_folder() {
                    *folder = chosen;
                }
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let label = egui::Label::new(text::short_path(folder)).truncate();
                ui.add(label).on_hover_text(folder.display().to_string());
            });
        });
    });
    ui.end_row();
}

fn is_file_name(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

pub struct ExtractDialog {
    pub only_selected: bool,
    folder: PathBuf,
    use_new_folder: bool,
    new_folder: String,
}

impl ExtractDialog {
    pub fn new(archive: &Path, only_selected: bool) -> Self {
        let name = archive.file_name().unwrap_or_default().to_string_lossy();
        Self {
            only_selected,
            folder: archive.parent().unwrap_or(Path::new("/")).to_owned(),
            use_new_folder: !only_selected,
            new_folder: new_folder_name(&name),
        }
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Reply<PathBuf> {
        let good = !self.use_new_folder || is_file_name(&self.new_folder);
        let (clicked, escape) = modal(ctx, "extract", |ui| {
            let title = if self.only_selected { text::EXTRACT_SELECTED } else { text::EXTRACT_ALL };
            ui.heading(title.trim_end_matches('…'));
            egui::Grid::new("extract grid").num_columns(2).min_row_height(28.0).show(ui, |ui| {
                folder_row(ui, text::EXTRACT_TO, &mut self.folder);
                ui.checkbox(&mut self.use_new_folder, text::IN_NEW_FOLDER);
                let field = ui.add_enabled(
                    self.use_new_folder,
                    TextEdit::singleline(&mut self.new_folder).desired_width(f32::INFINITY),
                );
                name_field(&field, text::IN_NEW_FOLDER);
                ui.end_row();
            });
            if !good {
                ui.colored_label(ui.visuals().error_fg_color, text::INVALID_NAME);
            }
            let clicked = buttons(ui, [(text::CANCEL, true), (text::EXTRACT, good)]);
            clicked.or((good && enter_pressed(ui)).then_some(1))
        });
        match clicked {
            Some(1) if self.use_new_folder => Reply::Done(self.folder.join(&self.new_folder)),
            Some(1) => Reply::Done(self.folder.clone()),
            Some(_) => Reply::Cancel,
            None if escape => Reply::Cancel,
            None => Reply::Wait,
        }
    }
}

/// A name for an ordinary folder next to the archive.
fn new_folder_name(archive: &str) -> String {
    let mut name = name_without_extensions(archive);
    while is_bundle(Path::new(name))
        && let Some((stem, _)) = name.rsplit_once('.')
    {
        name = stem;
    }
    if name == archive { format!("{name} 2") } else { name.to_owned() }
}

/// Removes `.zip`, `.tar.gz`, `.7z.001` and similar endings.
fn name_without_extensions(name: &str) -> &str {
    let cut = |name: &str| name.rfind('.').filter(|dot| *dot > 0);
    let Some(mut end) = cut(name) else { return name };
    let extension = name[end + 1..].to_lowercase();
    if let Some(second) = cut(&name[..end]) {
        let inner = name[second + 1..end].to_lowercase();
        let is_number = extension.len() >= 3 && extension.bytes().all(|b| b.is_ascii_digit());
        if inner == "tar" || is_number || (extension == "rar" && inner.starts_with("part")) {
            end = second;
        }
    }
    &name[..end]
}

pub struct CreateDialog {
    sources: Vec<PathBuf>,
    name: String,
    folder: PathBuf,
    format: Format,
    level: u8,
    password: String,
    repeated: String,
    show_password: bool,
    hide_names: bool,
    error: String,
    /// The file exists and the dialog asks whether to replace it.
    confirm_replace: bool,
}

impl CreateDialog {
    pub fn new(sources: Vec<PathBuf>) -> Self {
        let mut dialog = Self {
            sources: Vec::new(),
            name: String::new(),
            folder: std::env::home_dir().unwrap_or("/".into()),
            format: Format::SevenZip,
            level: 5,
            password: String::new(),
            repeated: String::new(),
            show_password: false,
            hide_names: false,
            error: String::new(),
            confirm_replace: false,
        };
        dialog.add(sources);
        dialog
    }

    /// Adds files. The first ones also give the archive its name and place.
    pub fn add(&mut self, paths: Vec<PathBuf>) {
        if self.sources.is_empty()
            && let Some(first) = paths.first()
        {
            let folder = first.parent().unwrap_or(Path::new("/"));
            folder.clone_into(&mut self.folder);
            let name = match &paths[..] {
                [only] if only.is_dir() => only.file_name(),
                [only] => only.file_stem(),
                _ => folder.file_name(),
            };
            self.name = name.unwrap_or_default().to_string_lossy().into_owned();
        }
        for path in paths {
            if !self.sources.contains(&path) {
                self.sources.push(path);
            }
        }
        self.error.clear();
    }

    fn output(&self) -> PathBuf {
        let extension = self.format.extension();
        let name = self.name.trim();
        let has_extension =
            name.rsplit_once('.').is_some_and(|(_, end)| end.eq_ignore_ascii_case(extension));
        self.folder.join(if has_extension { name.into() } else { format!("{name}.{extension}") })
    }

    fn request(&self) -> Result<CreateRequest, String> {
        if !is_file_name(self.name.trim()) {
            return Err(text::INVALID_NAME.into());
        }
        if self.password != self.repeated && !self.show_password {
            return Err(text::PASSWORD_DIFFERENT.into());
        }
        let password = match self.password.as_str() {
            "" => None,
            password => Some(Password::new(password).map_err(|error| text::error(&error))?),
        };
        Ok(CreateRequest {
            sources: self.sources.clone(),
            output: self.output(),
            format: self.format,
            level: self.level,
            password,
            hide_names: self.hide_names,
            replace: self.confirm_replace,
        })
    }

    pub fn show(&mut self, ctx: &egui::Context) -> Reply<CreateRequest> {
        let (clicked, escape) = modal(ctx, "create", |ui| {
            if self.confirm_replace {
                let output = self.output();
                let name = output.file_name().unwrap_or_default().to_string_lossy();
                ui.label(text::printable(&text::replace_archive(&name)));
                return buttons(ui, [(text::CANCEL, true), (text::REPLACE, true)]);
            }
            ui.heading(text::CREATE_TITLE);
            self.source_list(ui);
            ui.separator();
            self.options(ui);
            if !self.error.is_empty() {
                let color = ui.visuals().error_fg_color;
                ui.add(egui::Label::new(RichText::new(&self.error).color(color)).wrap());
            }
            let ready = !self.sources.is_empty();
            let clicked = buttons(ui, [(text::CANCEL, true), (text::CREATE, ready)]);
            clicked.or((ready && enter_pressed(ui)).then_some(1))
        });
        if clicked == Some(1) {
            match self.request() {
                Ok(request) => match request.check() {
                    Ok(()) => return Reply::Done(request),
                    Err(Error::OutputExists(_)) => self.confirm_replace = true,
                    Err(error) => {
                        self.confirm_replace = false;
                        self.error = text::error(&error);
                    }
                },
                Err(error) => self.error = error,
            }
        } else if (clicked == Some(0) || escape) && !std::mem::take(&mut self.confirm_replace) {
            // Cancelling the question about the existing file only goes back to the input.
            return Reply::Cancel;
        }
        Reply::Wait
    }

    fn source_list(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label(format!("{}: {}", text::ITEMS, self.sources.len()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button(text::ADD_FILES).clicked()
                    && let Some(paths) = rfd::FileDialog::new().pick_files_or_folders()
                {
                    self.add(paths);
                }
            });
        });
        let mut removed = None;
        egui::Frame::new().fill(ui.visuals().extreme_bg_color).inner_margin(6).show(ui, |ui| {
            let row = ui.spacing().interact_size.y;
            ui.set_width(ui.available_width());
            if self.sources.is_empty() {
                ui.weak(text::NO_ITEMS);
            }
            let area = ScrollArea::vertical().max_height(110.0).auto_shrink([false, true]);
            area.show_rows(ui, row, self.sources.len(), |ui, range| {
                for index in range {
                    ui.horizontal(|ui| {
                        let name = self.sources[index].file_name().unwrap_or_default();
                        let name = text::printable(&name.to_string_lossy());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let button = ui.add(egui::Button::new("×").small().frame(false));
                            let label = format!("{} {name}", text::REMOVE);
                            let button = button.on_hover_text(text::REMOVE);
                            button.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::Role::Button, true, &label)
                            });
                            if button.clicked() {
                                removed = Some(index);
                            }
                            ui.with_layout(
                                egui::Layout::left_to_right(egui::Align::Center),
                                |ui| ui.add(egui::Label::new(name).truncate()),
                            );
                        });
                    });
                }
            });
        });
        if let Some(index) = removed {
            self.sources.remove(index);
        }
    }

    fn options(&mut self, ui: &mut Ui) {
        egui::Grid::new("create grid").num_columns(2).min_row_height(26.0).show(ui, |ui| {
            ui.label(text::ARCHIVE_NAME);
            let field = ui.add(TextEdit::singleline(&mut self.name).desired_width(f32::INFINITY));
            name_field(&field, text::ARCHIVE_NAME);
            ui.end_row();
            folder_row(ui, text::SAVE_IN, &mut self.folder);

            ui.label(text::FORMAT);
            ui.horizontal(|ui| {
                for format in [Format::SevenZip, Format::Zip] {
                    ui.radio_value(&mut self.format, format, text::format_name(format));
                }
            });
            ui.end_row();

            ui.label(text::LEVEL);
            let combo = egui::ComboBox::from_id_salt("level")
                .selected_text(text::level_name(self.level))
                .show_ui(ui, |ui| {
                    for level in LEVELS {
                        ui.selectable_value(&mut self.level, level, text::level_name(level));
                    }
                });
            name_field(&combo.response, text::LEVEL);
            ui.end_row();

            ui.label(text::PASSWORD);
            let show = self.show_password;
            password_field(ui, &mut self.password, text::PASSWORD, text::OPTIONAL, show);
            ui.end_row();
            if !show {
                ui.label(text::PASSWORD_REPEAT);
                password_field(ui, &mut self.repeated, text::PASSWORD_REPEAT, "", show);
                ui.end_row();
            }
            ui.label("");
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.show_password, text::PASSWORD_SHOW);
                if self.format == Format::SevenZip {
                    let has_password = !self.password.is_empty();
                    ui.add_enabled(
                        has_password,
                        egui::Checkbox::new(&mut self.hide_names, text::HIDE_NAMES),
                    );
                }
            });
            ui.end_row();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names() {
        for (name, expected) in [
            ("a.zip", "a"),
            ("a.b.7z", "a.b"),
            ("a.tar.gz", "a"),
            ("a.7z.001", "a"),
            ("a.part1.rar", "a"),
            ("Name.app.zip", "Name"),
            ("Name.APP.tar.gz", "Name"),
            ("Some.framework.7z", "Some"),
            // The archive itself has the name without an ending.
            (".hidden", ".hidden 2"),
            ("plain", "plain 2"),
        ] {
            assert_eq!(new_folder_name(name), expected);
        }
    }

    #[test]
    fn create_request() {
        let mut dialog = CreateDialog::new(vec!["/x/photos/a.txt".into(), "/x/photos/b".into()]);
        assert_eq!(dialog.output(), Path::new("/x/photos/photos.7z"));
        dialog.format = Format::Zip;
        dialog.name = "My.ZIP".into();
        assert_eq!(dialog.output(), Path::new("/x/photos/My.ZIP"));
        dialog.password = "a".into();
        assert_eq!(dialog.request().unwrap_err(), text::PASSWORD_DIFFERENT);
        dialog.repeated = "a".into();
        assert!(dialog.request().unwrap().password.is_some());
        dialog.name = "../a".into();
        assert_eq!(dialog.request().unwrap_err(), text::INVALID_NAME);
    }
}
