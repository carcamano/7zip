// main.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

use std::path::PathBuf;

use eframe::egui;
use sevenzz_frontend::ui::{App, MenuBar, text};

fn main() -> eframe::Result {
    // `open -a <app> --args <file>` opens a file. The path is made absolute here because it
    // can be used after the current directory has changed.
    let paths: Vec<PathBuf> =
        std::env::args_os().skip(1).filter_map(|arg| std::path::absolute(arg).ok()).collect();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(text::APP_NAME)
            .with_inner_size([860.0, 560.0])
            .with_min_inner_size([620.0, 400.0])
            // Without this, eframe shows its own logo in the Dock.
            .with_icon(egui::IconData::default()),
        ..Default::default()
    };
    eframe::run_native(
        text::APP_NAME,
        options,
        Box::new(|context| {
            let menu = MenuBar::install(&context.egui_ctx)?;
            Ok(Box::new(App::new(&context.egui_ctx, Some(menu), paths)))
        }),
    )
}
