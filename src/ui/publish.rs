use eframe::egui::{self, Color32, Frame, Margin, RichText, Sense, Shape, Stroke, StrokeKind, TextEdit, Ui, vec2};

use super::theme::*;
use super::{Tone, body, button, caption, fill, heading, hint, picture, tabs};
use crate::app::{App, Pick, TokenState};
use crate::catalog;
use crate::net::Phase;
use crate::publish::{Source, check_draft};

pub fn show(app: &mut App, ui: &mut Ui) {
    super::settings::page(app, ui, "Publish", |app, ui| {
        if !matches!(app.token, TokenState::Good(_)) {
            heading(ui, "Connect to GitHub first");
            body(ui, "Your games are stored in your GitHub repository. Stratos needs a token to put them there.");
            ui.add_space(8.0);
            super::settings::token(app, ui);
            return;
        }
        if let Some(progress) = app.publishing.clone() {
            running(app, ui, &progress);
            return;
        }
        if let Some(why) = &app.publish_error {
            Frame::new().fill(BLACK).stroke(Stroke::new(1.0, RED)).inner_margin(14).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(RichText::new("Nothing was published").font(bold(16.0)).color(RED_INK));
                body(ui, why);
            });
            ui.add_space(14.0);
        }
        picker(app, ui);
        form(app, ui);
    });
}

fn picker(app: &mut App, ui: &mut Ui) {
    if app.settings.drafts.is_empty() {
        return;
    }
    let drafts = app.settings.drafts.clone();
    let mut options: Vec<(usize, &str)> = drafts.iter().map(|d| d.name.as_str()).enumerate().collect();
    options.push((usize::MAX, "New game"));
    let chosen = drafts.iter().position(|d| d.id == app.draft.id).unwrap_or(usize::MAX);
    egui::ScrollArea::horizontal().id_salt("drafts").show(ui, |ui| {
        if let Some(pick) = tabs(ui, "drafts", &options, Some(chosen), 19.0) {
            app.edit_draft(drafts.get(pick).cloned().unwrap_or_default());
        }
    });
    ui.add_space(18.0);
}

fn running(app: &mut App, ui: &mut Ui, progress: &crate::net::Progress) {
    let phase = progress.phase();
    ui.label(RichText::new(format!("Publishing {}", app.draft.name)).font(sign(46.0)).color(BONE));
    ui.add_space(12.0);
    for (step, label) in [
        (Phase::Exporting, "Export the game from Godot"),
        (Phase::Packing, "Pack the files"),
        (Phase::Uploading, "Upload to GitHub"),
    ] {
        let godot = matches!(&app.source, Some(Ok(Source::Godot(_))));
        if step == Phase::Exporting && !godot {
            continue;
        }
        let (now, at) = (phase as u8, step as u8);
        let (note, color) = if now > at {
            ("Done".to_owned(), ASH)
        } else if now == at {
            (format!("{:.0}%", progress.fraction() * 100.0), RED_INK)
        } else {
            (String::new(), ASH)
        };
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(66.0, 30.0), Sense::hover());
            ui.painter().text(rect.left_center(), egui::Align2::LEFT_CENTER, note, sign(26.0), color);
            ui.label(RichText::new(label).font(text(17.0)).color(if now == at { BONE } else { ASH }));
        });
    }
    ui.add_space(12.0);
    if button(ui, "Cancel", Tone::Plain).clicked() {
        progress.cancel();
    }
}

fn line(ui: &mut Ui, value: &mut String, example: &str, width: f32) {
    ui.add(TextEdit::singleline(value).hint_text(example).desired_width(width).margin(Margin::symmetric(8, 6)));
}

fn form(app: &mut App, ui: &mut Ui) {
    heading(ui, if app.draft.name.is_empty() { "Which game?" } else { "The game" });

    caption(ui, "Game folder");
    ui.horizontal(|ui| {
        if button(ui, "Choose folder", Tone::Plain).clicked() {
            app.pick(Pick::Source);
        }
        if !app.draft.source.as_os_str().is_empty() {
            hint(ui, &app.draft.source.display().to_string());
        }
    });
    match &app.source {
        None => {
            hint(
                ui,
                "A Godot 4 project, which Stratos exports for you, or a finished Windows build from Unity, Unreal or anything else.",
            );
            return;
        }
        Some(Err(why)) => {
            ui.label(RichText::new(why).font(text(15.0)).color(RED_INK));
            return;
        }
        Some(Ok(source)) => {
            let kind = match source {
                Source::Godot(p) => match &p.engine_version {
                    Some(v) => format!("Godot {v} project"),
                    None => "Godot project".into(),
                },
                Source::Build { engine: "", .. } => "Windows build".into(),
                Source::Build { engine, .. } => format!("{engine} build for Windows"),
            };
            ui.label(RichText::new(kind).font(text(15.0)).color(RED_INK));
        }
    }

    if let Some(Ok(Source::Build { programs, .. })) = &app.source
        && programs.len() > 1
    {
        caption(ui, "Program that starts the game");
        if app.draft.exe.is_empty() {
            app.draft.exe = programs[0].clone();
        }
        egui::ComboBox::from_id_salt("exe").width(300.0).selected_text(&app.draft.exe).show_ui(ui, |ui| {
            for program in programs {
                ui.selectable_value(&mut app.draft.exe, program.clone(), program);
            }
        });
    }
    let needs_godot = matches!(&app.source, Some(Ok(Source::Godot(_))));
    if needs_godot && app.godot().is_none() {
        ui.add_space(6.0);
        super::settings::godot(app, ui);
    }

    let already = app.settings.drafts.iter().any(|d| d.id == app.draft.id);
    ui.add_space(8.0);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(390.0);
            caption(ui, "Name");
            let old = app.draft.name.clone();
            line(ui, &mut app.draft.name, "Signal Drift", 370.0);
            // The id follows the name until the game has been published once.
            if old != app.draft.name && !already {
                app.draft.id = catalog::slug(&app.draft.name);
            }
            ui.horizontal_top(|ui| {
                ui.vertical(|ui| {
                    caption(ui, "Version");
                    line(ui, &mut app.draft.version, "1.0.0", 120.0);
                });
                ui.add_space(10.0);
                ui.vertical(|ui| {
                    caption(ui, "Id");
                    ui.add_enabled_ui(!already, |ui| line(ui, &mut app.draft.id, "signal-drift", 216.0));
                });
            });
            caption(ui, "One line about it");
            line(ui, &mut app.draft.tagline, "", 370.0);
        });
        ui.vertical(|ui| {
            caption(ui, "Cover");
            cover(app, ui);
        });
    });
    caption(ui, "Description");
    ui.add(
        TextEdit::multiline(&mut app.draft.description)
            .desired_rows(4)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(8, 6)),
    );
    caption(ui, "What's new in this version");
    ui.add(
        TextEdit::multiline(&mut app.draft.notes)
            .desired_rows(3)
            .desired_width(f32::INFINITY)
            .margin(Margin::symmetric(8, 6)),
    );

    ui.add_space(14.0);
    let live = app.catalog.games.iter().find(|g| g.id == app.draft.id).map(|g| g.version.clone());
    let problem = check_draft(&app.draft).err().map(|e| e.to_string()).or_else(|| {
        (live.as_deref() == Some(&app.draft.version))
            .then(|| format!("{} is already live. Raise the version to publish an update", app.draft.version))
    });
    let problem =
        problem.or_else(|| (needs_godot && app.godot().is_none()).then(|| "choose the Godot editor first".into()));
    ui.horizontal(|ui| {
        let text = if live.is_some() { "Publish update" } else { "Publish" };
        ui.add_enabled_ui(problem.is_none(), |ui| {
            if button(ui, text, Tone::Primary).clicked() {
                app.publish();
            }
        });
        match &problem {
            Some(why) => hint(ui, &super::sentence(why)),
            None => hint(ui, "Everyone with Stratos will be able to install it."),
        }
    });

    if live.is_some() {
        ui.add_space(20.0);
        if app.confirm_unpublish {
            body(
                ui,
                "Take this game off Stratos? People who installed it can keep playing. Its files stay in your GitHub releases.",
            );
            ui.horizontal(|ui| {
                if button(ui, "Take it off", Tone::Danger).clicked() {
                    app.unpublish();
                }
                if button(ui, "Leave it up", Tone::Plain).clicked() {
                    app.confirm_unpublish = false;
                }
            });
        } else if button(ui, "Take off Stratos", Tone::Danger).clicked() {
            app.confirm_unpublish = true;
        }
    }
}

fn cover(app: &mut App, ui: &mut Ui) {
    let (rect, response) = ui.allocate_exact_size(vec2(304.0, 171.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Choose a cover image"));
    let edge = if response.hovered() || response.has_focus() { BONE } else { EDGE };
    ui.painter().rect_filled(rect, 0.0, BLACK);
    let texture = match app.draft.cover.clone() {
        Some(path) => app.cover(&format!("file:{}", path.display())),
        None => None,
    };
    match texture {
        Some(texture) => {
            ui.painter().add(picture(texture.id(), rect, fill(texture.size_vec2(), rect.size()), Color32::WHITE));
        }
        None => {
            let words = "Choose an image. 16:9 fits best";
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, words, text(14.5), ASH);
        }
    }
    ui.painter().add(Shape::rect_stroke(rect, 0.0, Stroke::new(1.0, edge), StrokeKind::Inside));
    if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        app.pick(Pick::Cover);
    }
}
