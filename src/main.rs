#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod catalog;
mod config;
mod desktop;
mod discord;
mod fetch;
mod icon;
mod install;
mod music;
mod net;
mod publish;
mod ui;
mod update;

use std::fs::File;
use std::time::Duration;

use anyhow::{Result, anyhow};
use eframe::egui;

fn main() {
    if let Err(error) = run() {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("Stratos could not start")
            .set_description(format!("{error:#}"))
            .show();
    }
}

/// Holds the lock for as long as Stratos runs, so two copies never write to
/// the same library. After a self-update the old copy needs a moment to go.
fn only_one(paths: &config::Paths, patient: bool) -> Result<Option<File>> {
    let file = File::options().create(true).write(true).truncate(false).open(paths.lock())?;
    for _ in 0..if patient { 50 } else { 1 } {
        if file.try_lock().is_ok() {
            return Ok(Some(file));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(None)
}

fn run() -> Result<()> {
    // Read before anything can replace the file on disk.
    let program = std::env::current_exe().ok();
    let restarted = std::env::args().any(|a| a == "--restarted");
    let paths = config::Paths::locate()?;

    let crash = paths.root.join("crash.txt");
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let _ = std::fs::write(&crash, format!("Stratos {}\n{info}\n", update::CURRENT));
        default(info);
    }));

    let Some(_lock) = only_one(&paths, restarted)? else {
        desktop::focus_running();
        return Ok(());
    };

    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png"))?;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(desktop::WINDOW_TITLE)
            .with_app_id("stratos")
            .with_icon(icon)
            .with_inner_size([1240.0, 800.0])
            .with_min_inner_size([1000.0, 640.0]),
        centered: true,
        ..Default::default()
    };
    eframe::run_native(
        desktop::WINDOW_TITLE,
        options,
        Box::new(move |cc| {
            cc.egui_ctx.send_viewport_cmd(egui::ViewportCommand::SetTheme(egui::SystemTheme::Dark));
            Ok(Box::new(app::App::new(&cc.egui_ctx, paths, program)))
        }),
    )
    .map_err(|error| anyhow!("{error}. Updating your graphics driver usually fixes this"))
}
