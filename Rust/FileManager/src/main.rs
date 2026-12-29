// main.rs
// SPDX-License-Identifier: LGPL-2.1-or-later

use eframe::egui;
use sevenzip_mac_gui::ui::{App, MenuBar, OpenHandler, OpenQueue, text};

fn main() -> eframe::Result {
    let opened = OpenQueue::default();
    let _handler = OpenHandler::install(opened.clone());
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(text::APP_NAME)
            .with_inner_size([860.0, 560.0])
            .with_min_inner_size([620.0, 400.0])
            // Without this, eframe replaces the icon of the app in the Dock with its own logo.
            .with_icon(egui::IconData::default()),
        ..Default::default()
    };
    eframe::run_native(
        text::APP_NAME,
        options,
        Box::new(|context| {
            let menu = MenuBar::install(&context.egui_ctx)?;
            Ok(Box::new(App::new(&context.egui_ctx, Some(menu), opened)))
        }),
    )
}
