use eframe::egui::{self, Frame, Margin, Rect, RichText, ScrollArea, TextEdit, Ui, UiBuilder, pos2, vec2};

use super::notices::Level;
use super::theme::*;
use super::{Tone, body, button, heading, hint, toggle};
use crate::app::{App, Pick, TokenState, UpdateState};
use crate::{desktop, net, update};

/// A sheet of black glass with a large sign beside it.
pub fn page(app: &mut App, ui: &mut Ui, title: &str, contents: impl FnOnce(&mut App, &mut Ui)) {
    let full = ui.max_rect();
    let still = app.settings.reduce_motion;
    let t = if still { 1.0 } else { (app.since_view() / 0.45).clamp(0.0, 1.0) };
    let ease = 1.0 - (1.0 - t).powi(3);
    let side = (full.width() * 0.27).clamp(230.0, 340.0);
    ui.painter().text(
        full.left_bottom() + vec2(48.0 - (1.0 - ease) * 60.0, -30.0),
        egui::Align2::LEFT_BOTTOM,
        super::decode(&title.to_uppercase(), if still { 9.0 } else { app.since_view() }),
        sign((side / title.len() as f32 * 2.0).min(78.0)),
        BONE.gamma_multiply(ease),
    );
    let sheet = Rect::from_min_max(pos2(full.left() + side + 48.0, full.top()), full.max)
        .translate(vec2((1.0 - ease) * 90.0, 0.0));
    ui.painter().rect_filled(sheet, 0.0, glass(0.86 * ease));
    ui.painter().rect_filled(Rect::from_min_size(sheet.min, vec2(4.0, sheet.height() * ease)), 0.0, RED);
    ui.scope_builder(UiBuilder::new().max_rect(sheet), |ui| {
        ui.set_opacity(ease);
        ScrollArea::vertical().id_salt(title).auto_shrink([false, false]).show(ui, |ui| {
            Frame::new().inner_margin(Margin { left: 40, right: 40, top: 32, bottom: 48 }).show(ui, |ui| {
                ui.set_max_width(ui.available_width().min(780.0));
                contents(app, ui);
            });
        });
    });
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let before = app.settings.clone();
    page(app, ui, "Settings", |app, ui| {
        heading(ui, "Updates");
        toggle(
            ui,
            &mut app.settings.auto_update_launcher,
            "Keep Stratos up to date",
            "New versions download in the background and take over the next time Stratos starts.",
        );
        toggle(ui, &mut app.settings.auto_update_games, "Keep installed games up to date", "");
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if button(ui, "Check now", Tone::Plain).clicked() {
                app.refresh(true);
            }
            let state = match &app.update {
                UpdateState::Unknown => format!("Stratos {}", update::CURRENT),
                UpdateState::Checking => "Checking…".to_owned(),
                UpdateState::Current => format!("Stratos {} is the newest version", update::CURRENT),
                UpdateState::Available(m) => format!("Stratos {} is available", m.version),
                UpdateState::Fetching(m, p) => {
                    format!("Downloading Stratos {}, {:.0}%", m.version, p.fraction() * 100.0)
                }
                UpdateState::Ready(m) => format!("Stratos {} is ready. Restart to use it", m.version),
            };
            hint(ui, &state);
        });
        ui.add_space(26.0);

        heading(ui, "Games");
        hint(ui, "Games are installed in");
        body(ui, &app.settings.library(&app.paths).display().to_string());
        ui.horizontal(|ui| {
            if button(ui, "Change folder", Tone::Plain).clicked() {
                app.pick(Pick::Library);
            }
            if app.settings.library_dir.is_some() && button(ui, "Use the default", Tone::Plain).clicked() {
                app.settings.library_dir = None;
            }
        });
        hint(ui, "Games that are already installed stay where they are.");
        ui.add_space(26.0);

        heading(ui, "Window");
        toggle(ui, &mut app.settings.minimize_while_playing, "Minimize while a game is running", "");
        toggle(
            ui,
            &mut app.settings.reduce_motion,
            "Reduce motion",
            "Stops the moving background, screen flicker and door animations. Also easier on older PCs.",
        );
        if cfg!(windows) && !desktop::is_installed() {
            ui.add_space(6.0);
            if button(ui, "Add to Start menu and desktop", Tone::Plain).clicked() {
                app.install_to_pc();
            }
            hint(ui, "Copies Stratos to your programs folder and adds shortcuts, so this file can be deleted.");
        }
        ui.add_space(26.0);

        heading(ui, "Sound");
        toggle(
            ui,
            &mut app.settings.music,
            "Play a game's music on its page",
            "It stops while you play, and when you switch to another window.",
        );
        ui.add_enabled_ui(app.settings.music, |ui| {
            ui.horizontal(|ui| {
                super::slider(ui, &mut app.settings.volume, "Volume");
                hint(ui, &format!("Volume {:.0}%", app.settings.volume * 100.0));
            });
        });
        ui.add_space(26.0);

        heading(ui, "Publishing");
        toggle(
            ui,
            &mut app.settings.developer,
            "Show publishing tools",
            "For putting your own games on Stratos. Players do not need this.",
        );
        if app.settings.developer {
            app.start_developer();
            ui.add_space(8.0);
            token(app, ui);
            ui.add_space(14.0);
            godot(app, ui);
        }
        ui.add_space(26.0);

        heading(ui, "Recent activity");
        for (level, line) in app.notices.history.iter().rev().take(12) {
            let color = if *level == Level::Bad { RED_INK } else { ASH };
            ui.add(egui::Label::new(RichText::new(line).font(text(14.5)).color(color)).wrap().selectable(true));
        }
    });
    if app.settings != before {
        app.save_soon();
    }
}

pub fn token(app: &mut App, ui: &mut Ui) {
    ui.label(RichText::new("GitHub token").font(bold(16.0)).color(BONE));
    match &app.token {
        TokenState::Good(user) => {
            body(ui, &format!("Connected as {user}."));
            if button(ui, "Forget token", Tone::Plain).clicked() {
                app.forget_token();
            }
            return;
        }
        TokenState::Checking => {
            hint(ui, "Checking the token…");
            return;
        }
        TokenState::Bad(why) => {
            ui.label(RichText::new(why).font(text(15.0)).color(RED_INK));
            if app.token_unchecked && button(ui, "Try the saved token again", Tone::Plain).clicked() {
                app.check_saved_token();
                return;
            }
        }
        TokenState::None => {}
    }
    hint(
        ui,
        &format!(
            "Lets Stratos upload your games. On GitHub, pick \"Only select repositories\", choose {}, and set Contents to \"Read and write\". It is kept in Windows Credential Manager.",
            net::REPO
        ),
    );
    ui.horizontal(|ui| {
        if button(ui, "Create a token on GitHub", Tone::Plain).clicked() {
            let _ = open::that_detached(
                "https://github.com/settings/personal-access-tokens/new?name=Stratos&description=Publish+games+to+Stratos&contents=write",
            );
        }
    });
    ui.horizontal(|ui| {
        ui.add(
            TextEdit::singleline(&mut app.token_input)
                .password(true)
                .hint_text("Paste the token here")
                .margin(Margin::symmetric(9, 8))
                .desired_width(380.0),
        );
        if button(ui, "Save token", Tone::Plain).clicked() && !app.token_input.trim().is_empty() {
            app.save_token();
        }
    });
}

pub fn godot(app: &mut App, ui: &mut Ui) {
    ui.label(RichText::new("Godot editor").font(bold(16.0)).color(BONE));
    match app.godot() {
        Some(path) => body(ui, &path.display().to_string()),
        None if app.godot_searching => hint(ui, "Looking for Godot…"),
        None => hint(ui, "Not found. Choose the Godot 4 program you make your games with."),
    }
    ui.horizontal(|ui| {
        if button(ui, "Choose Godot", Tone::Plain).clicked() {
            app.pick(Pick::Godot);
        }
    });
}
