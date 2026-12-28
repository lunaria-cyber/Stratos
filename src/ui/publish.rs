use eframe::egui::{self, Color32, Frame, Margin, RichText, Sense, Shape, Stroke, StrokeKind, TextEdit, Ui, vec2};

use super::chamber;
use super::theme::*;
use super::{Tone, body, button, caption, fill, heading, hint, picture, tabs};
use crate::app::{App, Pick, TokenState, Work};
use crate::catalog;
use crate::music;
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
        unfinished(app, ui);
        if let Some(why) = &app.publish_error {
            Frame::new().fill(BLACK).stroke(Stroke::new(1.0, RED)).inner_margin(14).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(
                    RichText::new(if app.working_on == Work::Page { "Changes not saved" } else { "Not published yet" })
                        .font(bold(16.0))
                        .color(RED_INK),
                );
                body(ui, why);
            });
            ui.add_space(14.0);
        }
        picker(app, ui);
        form(app, ui);
    });
}

/// Offers to go on with uploads that stopped half way.
fn unfinished(app: &mut App, ui: &mut Ui) {
    for job in app.unfinished.clone() {
        let sure = app.confirm_discard.as_ref() == Some(&job.draft.id);
        Frame::new().fill(BLACK).stroke(Stroke::new(1.0, BONE)).inner_margin(16).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let title = format!("{} {} is not finished uploading", job.draft.name, job.draft.version);
            ui.label(RichText::new(title).font(bold(17.0)).color(BONE));
            if sure {
                body(ui, "Throw away the packed game and everything uploaded so far?");
            } else {
                body(ui, "What is already on GitHub is kept. Continue to send only the rest.");
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if sure {
                    if button(ui, "Throw it away", Tone::Danger).clicked() {
                        app.discard(job.clone());
                    }
                    if button(ui, "Keep it", Tone::Plain).clicked() {
                        app.confirm_discard = None;
                    }
                } else {
                    if button(ui, "Continue upload", Tone::Primary).clicked() {
                        app.publish(Work::Resume(Box::new(job.clone())));
                    }
                    if button(ui, "Discard", Tone::Danger).clicked() {
                        app.confirm_discard = Some(job.draft.id.clone());
                    }
                }
            });
        });
        ui.add_space(16.0);
    }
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
    ui.label(
        RichText::new(format!(
            "{} {}",
            if app.working_on == Work::Page { "Updating" } else { "Publishing" },
            app.draft.name
        ))
        .font(sign(46.0))
        .color(BONE),
    );
    ui.add_space(12.0);
    for (step, label) in [
        (Phase::Exporting, "Export the game from Godot"),
        (Phase::Packing, "Pack the files"),
        (Phase::Uploading, "Upload to GitHub"),
    ] {
        let godot = matches!(&app.source, Some(Ok(Source::Godot(_))));
        if step != Phase::Uploading && (app.working_on != Work::Whole || (step == Phase::Exporting && !godot)) {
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
    ui.add_space(8.0);
    if progress.stalled() {
        ui.label(RichText::new("The connection dropped").font(bold(16.0)).color(RED_INK));
        body(ui, "Stratos keeps trying, and goes on from the last piece that arrived.");
    } else if phase == Phase::Uploading {
        body(ui, &app.upload_text(progress));
    }
    if phase == Phase::Uploading {
        hint(
            ui,
            "The PC stays awake while this runs, as long as the lid is open. You can stop and continue another time.",
        );
    }
    ui.add_space(12.0);
    if button(ui, if phase == Phase::Uploading { "Stop" } else { "Cancel" }, Tone::Plain).clicked() {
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
    icon(app, ui);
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

    backdrops(app, ui);
    songs(app, ui);

    ui.add_space(14.0);
    let live = app.catalog.games.iter().find(|g| g.id == app.draft.id).map(|g| g.version.clone());
    // The same version means the game itself has not changed, only its page.
    let page_only = live.as_deref() == Some(&app.draft.version);
    let problem = check_draft(&app.draft).err().map(|e| e.to_string()).or_else(|| {
        (!page_only && needs_godot && app.godot().is_none()).then(|| "choose the Godot editor first".into())
    });
    ui.horizontal(|ui| {
        let text = match (&live, page_only) {
            (_, true) => "Save changes",
            (Some(_), _) => "Publish update",
            (None, _) => "Publish",
        };
        ui.add_enabled_ui(problem.is_none(), |ui| {
            if button(ui, text, Tone::Primary).clicked() {
                app.publish(if page_only { Work::Page } else { Work::Whole });
            }
        });
        match &problem {
            Some(why) => hint(ui, &super::sentence(why)),
            None if page_only => {
                hint(ui, "Changes the page, cover, background and songs. To send out a new build, raise the version.");
            }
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

fn icon(app: &mut App, ui: &mut Ui) {
    caption(ui, "Icon");
    ui.horizontal(|ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(72.0, 72.0), Sense::click());
        response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Choose an icon"));
        let edge = if response.hovered() || response.has_focus() { BONE } else { EDGE };
        ui.painter().rect_filled(rect, 0.0, BLACK);
        let texture = app.draft.icon.clone().and_then(|p| app.cover(&format!("file:{}", p.display())));
        match texture {
            Some(texture) => {
                // Shown whole, the way it goes into the icon.
                let size = texture.size_vec2();
                let inside = rect.shrink(6.0);
                let fitted = egui::Rect::from_center_size(rect.center(), size * (inside.width() / size.max_elem()));
                let whole = egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
                ui.painter().add(picture(texture.id(), fitted, whole, Color32::WHITE));
            }
            None => {
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, ".exe", bold(15.0), ASH);
            }
        }
        ui.painter().add(Shape::rect_stroke(rect, 0.0, Stroke::new(1.0, edge), StrokeKind::Inside));
        if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            app.pick(Pick::Icon);
        }
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                let chosen = app.draft.icon.is_some();
                if button(ui, if chosen { "Change icon" } else { "Choose icon" }, Tone::Plain).clicked() {
                    app.pick(Pick::Icon);
                }
                if chosen && button(ui, "Remove", Tone::Danger).clicked() {
                    app.draft.icon = None;
                }
            });
            hint(
                ui,
                "Replaces the icon of the game's .exe. It is part of the game, so a new icon needs a new version.",
            );
        });
    });
}

/// Every background as a small moving picture, to choose one from.
fn backdrops(app: &mut App, ui: &mut Ui) {
    caption(ui, "Background");
    hint(ui, "What players see behind the game's page, once the doors open.");
    let live = app.catalog.games.iter().find(|g| g.id == app.draft.id);
    let live_cover = live.and_then(|g| g.cover.clone());
    let now = app.draft.backdrop.clone().or_else(|| live.map(|g| g.backdrop.clone())).unwrap_or_default();
    let now = chamber::backdrop(&now);
    let cover = match app.draft.cover.clone() {
        Some(path) => app.cover(&format!("file:{}", path.display())),
        None => live_cover.and_then(|url| app.cover(&url)),
    };
    let across = 5;
    let gap = 12.0;
    let width = ((ui.available_width() - gap * (across - 1) as f32) / across as f32).floor();
    let picture = vec2(width, (width * 0.5625).round());
    ui.add_space(4.0);
    for (row, some) in chamber::BACKDROPS.chunks(across).enumerate() {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for (column, (key, name)) in some.iter().enumerate() {
                let index = row * across + column;
                let (rect, response) = ui.allocate_exact_size(picture + vec2(0.0, 26.0), Sense::click());
                let chosen = index == now;
                response.widget_info(|| {
                    egui::WidgetInfo::selected(egui::WidgetType::RadioButton, ui.is_enabled(), chosen, *name)
                });
                let frame = egui::Rect::from_min_size(rect.min, picture);
                let painter = ui.painter();
                painter.rect_filled(frame, 0.0, BLACK);
                if ui.is_rect_visible(frame) {
                    app.chamber.paint_sample(painter, frame, index, cover.as_ref());
                }
                let hot = response.hovered() || response.has_focus();
                let edge = match (chosen, hot) {
                    (true, _) => Stroke::new(3.0, RED),
                    (_, true) => Stroke::new(1.0, BONE),
                    _ => Stroke::new(1.0, EDGE),
                };
                painter.add(Shape::rect_stroke(frame, 0.0, edge, StrokeKind::Inside));
                let at = frame.left_bottom() + vec2(0.0, 13.0);
                let (font, color) = if chosen { (bold(14.5), BONE) } else { (text(14.5), ASH) };
                painter.text(at, egui::Align2::LEFT_CENTER, *name, font, if hot { BONE } else { color });
                if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    app.draft.backdrop = Some((*key).to_owned());
                }
            }
        });
        ui.add_space(4.0);
    }
}

fn songs(app: &mut App, ui: &mut Ui) {
    caption(ui, "Songs");
    hint(ui, "They play behind the game's page in the library. Only add music you made or have permission to share.");
    let live: Vec<String> = app
        .catalog
        .games
        .iter()
        .find(|g| g.id == app.draft.id)
        .map(|g| g.songs.iter().map(|s| s.title.clone()).collect())
        .unwrap_or_default();
    let untouched = app.draft.songs.is_none() && !live.is_empty();
    if untouched {
        body(ui, &format!("Published now: {}", live.join(", ")));
    }
    let mut remove = None;
    for (index, path) in app.draft.songs.clone().into_iter().flatten().enumerate() {
        ui.horizontal(|ui| {
            let heard = app.preview.as_ref() == Some(&path);
            if button(ui, if heard { "Stop" } else { "Listen" }, Tone::Plain).clicked() {
                app.preview = (!heard).then(|| path.clone());
            }
            let title = super::library::elide(ui, &music::title(&path), bold(16.0), 330.0);
            ui.label(RichText::new(title).font(bold(16.0)).color(BONE));
            if let Some(length) = app.song_lengths.get(&path) {
                hint(ui, &format!("{}:{:02}", length.as_secs() / 60, length.as_secs() % 60));
            }
            if button(ui, "Remove", Tone::Danger).clicked() {
                remove = Some(index);
            }
        });
    }
    if let (Some(index), Some(songs)) = (remove, &mut app.draft.songs) {
        songs.remove(index);
        app.preview = None;
    }
    ui.horizontal(|ui| {
        let label = if untouched { "Replace songs" } else { "Add songs" };
        if button(ui, label, Tone::Plain).clicked() {
            app.pick_songs();
        }
        if untouched && button(ui, "Remove all", Tone::Danger).clicked() {
            app.draft.songs = Some(Vec::new());
        }
    });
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
