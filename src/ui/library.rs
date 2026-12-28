use eframe::egui::{
    self, Align2, Color32, FontId, Id, Key, Rect, RichText, ScrollArea, Sense, Shape, Stroke, Ui, UiBuilder, lerp,
    pos2, vec2,
};

use super::theme::*;
use super::{Tone, body, button, chamfer, decode, fill, hint, lean, long_date, picture, playtime, size, tilted};
use crate::app::{App, GameState};
use crate::catalog::Game;
use crate::net::Phase;

const STRIP: f32 = 178.0;
const MARGIN: f32 = 48.0;

pub fn show(app: &mut App, ui: &mut Ui) {
    let full = ui.max_rect();
    let Some(game) = app.current() else {
        return empty(app, ui);
    };
    let strip = Rect::from_min_max(pos2(full.left(), full.bottom() - STRIP), full.max);
    let stage = Rect::from_min_max(full.min + vec2(MARGIN, 24.0), pos2(full.right() - MARGIN, strip.top() - 10.0));
    title_block(app, ui, stage, &game);
    if !game.songs.is_empty() {
        music_chip(app, ui, stage);
    }
    cards(app, ui, strip);
    dossier(app, ui, full, &game);
}

// ---------------------------------------------------------------- the chosen game

fn title_block(app: &mut App, ui: &mut Ui, stage: Rect, game: &Game) {
    let state = app.state_of(&game.id);
    // Kept clear of the striped edge of the left-hand door.
    let width = ((stage.width() + MARGIN * 2.0) * 0.47 - 155.0).clamp(360.0, 640.0);
    let age = app.since_selected();

    // Laid out from the bottom up, so the buttons never move between games.
    let foot =
        Rect::from_min_max(pos2(stage.left(), stage.bottom() - 100.0), pos2(stage.left() + width, stage.bottom()));
    ui.scope_builder(UiBuilder::new().max_rect(foot), |ui| actions(app, ui, game, &state));

    let mut y = foot.top() - 18.0;
    let about = if game.tagline.is_empty() { first_line(&game.description) } else { game.tagline.clone() };
    if !about.is_empty() {
        // Uncovered from the left, like a shutter opening.
        let seen = ((age - 0.12) / 0.35).clamp(0.0, 1.0);
        let galley = ui.painter().layout(about, text(19.0), BONE, width);
        y -= galley.size().y;
        let at = pos2(stage.left(), y);
        let shutter = Rect::from_min_size(at, vec2(width * seen, galley.size().y));
        ui.painter().with_clip_rect(shutter).galley(at, galley, BONE);
        y -= 26.0;
    }

    let name = game.name.to_uppercase();
    let longest = name.split(' ').map(|w| w.chars().count()).max().unwrap_or(1) as f32;
    let lines = if name.chars().count() > 26 { 3.0 } else { 2.0 };
    let point = (width / (longest * 0.47)).min((y - stage.top()) / lines / 0.95).clamp(34.0, 124.0);
    let mut job = egui::text::LayoutJob::default();
    job.wrap.max_width = width;
    job.append(
        &decode(&name, age),
        0.0,
        egui::TextFormat {
            font_id: sign(point),
            color: Color32::PLACEHOLDER,
            line_height: Some(point * 0.92),
            ..Default::default()
        },
    );
    let galley = ui.fonts_mut(|f| f.layout_job(job));
    let rect = Rect::from_min_size(pos2(stage.left() - 2.0, y - galley.size().y), galley.size());
    let response = ui.interact(rect, Id::new("title"), Sense::hover());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &game.name));
    // The signal splits for a moment while the letters settle.
    let slip = (1.0 - age / 0.42).max(0.0) * 9.0;
    let painter = ui.painter();
    if slip > 0.1 {
        let off = vec2(slip, 1.0);
        painter.galley_with_override_text_color(rect.min + off, galley.clone(), RED.gamma_multiply(0.85));
        painter.galley_with_override_text_color(rect.min - off, galley.clone(), BONE.gamma_multiply(0.35));
    }
    painter.galley_with_override_text_color(rect.min, galley, BONE);
}

/// What is playing, at the lower right. A click turns the music off or on.
fn music_chip(app: &mut App, ui: &mut Ui, stage: Rect) {
    let on = app.settings.music;
    let playing = app.now_playing().map(str::to_owned);
    let words = match (&playing, on) {
        (_, false) => "Music off".to_owned(),
        (Some(title), _) => elide(ui, title, label(17.0), 230.0),
        _ if app.no_sound() => "No sound device".to_owned(),
        (None, _) => "Loading music".to_owned(),
    };
    let galley = ui.painter().layout_no_wrap(words, label(17.0), Color32::PLACEHOLDER);
    let size = vec2(galley.size().x + 58.0, 36.0);
    let rect = Rect::from_min_size(stage.right_bottom() - size, size);
    let response = ui.interact(rect, Id::new("music"), Sense::click());
    let name = if on { "Turn music off" } else { "Turn music on" };
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, name));
    let hot = ui.ctx().animate_bool_with_time(response.id, response.hovered() || response.has_focus(), 0.12);
    let painter = ui.painter();
    painter.add(Shape::convex_polygon(chamfer(rect, 9.0), glass(0.86).lerp_to_gamma(BONE, hot), Stroke::NONE));
    painter.add(Shape::closed_line(chamfer(rect.shrink(0.5), 9.0), Stroke::new(1.0, EDGE.lerp_to_gamma(BONE, hot))));
    let moving = playing.is_some() && on && !app.settings.reduce_motion;
    for i in 0..4u8 {
        let n = f32::from(i);
        let tall = if moving {
            let t = app.uptime();
            5.0 + 12.0 * (0.5 + 0.5 * (t * (4.1 + n * 1.7) + n * 2.0).sin()) * (0.6 + 0.4 * (t * 1.3 + n).cos())
        } else {
            4.0
        };
        let x = rect.left() + 15.0 + n * 6.0;
        let bar = Rect::from_min_max(pos2(x, rect.center().y + 8.0 - tall), pos2(x + 4.0, rect.center().y + 8.0));
        painter.rect_filled(bar, 0.0, if on { RED } else { EDGE });
    }
    painter.galley(
        pos2(rect.left() + 46.0, rect.center().y - galley.size().y * 0.5),
        galley,
        BONE.lerp_to_gamma(BLACK, hot),
    );
    if response.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(name).clicked() {
        app.settings.music = !on;
        app.save_soon();
    }
}

/// How big the game is. Shown until it is installed.
fn how_big(ui: &mut Ui, game: &Game) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        let download = size(game.download_size());
        if game.installed_size == 0 {
            return hint(ui, &format!("{download} to download"));
        }
        ui.label(RichText::new(size(game.installed_size)).font(bold(19.0)).color(BONE));
        hint(ui, &format!("on your PC, {download} to download"));
    });
}

fn first_line(words: &str) -> String {
    let line = words.lines().next().unwrap_or_default();
    if line.chars().count() <= 140 {
        return line.to_owned();
    }
    let cut: String = line.chars().take(137).collect();
    format!("{}…", cut.rsplit_once(' ').map_or(cut.as_str(), |(a, _)| a))
}

fn actions(app: &mut App, ui: &mut Ui, game: &Game, state: &GameState) {
    let id = game.id.as_str();
    ui.spacing_mut().item_spacing = vec2(14.0, 8.0);
    match state {
        GameState::Working(progress) => {
            let part = progress.fraction();
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("{:.0}%", part * 100.0)).font(sign(52.0)).color(BONE));
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.add_space(8.0);
                    let (what, more) = match progress.phase() {
                        Phase::Unpacking => ("Unpacking", String::new()),
                        Phase::Waiting => ("Starting", String::new()),
                        _ if progress.stalled() => {
                            ("Connection dropped", "Trying again, and going on from where it stopped".into())
                        }
                        _ => ("Downloading", app.speed_text(progress)),
                    };
                    ui.label(RichText::new(what).font(label(19.0)).color(RED_INK));
                    hint(ui, &more);
                });
            });
            ui.horizontal(|ui| {
                if button(ui, "Cancel", Tone::Plain).clicked() {
                    app.cancel(id);
                }
                if !app.library.installed.contains_key(id) {
                    how_big(ui, game);
                }
            });
            return;
        }
        GameState::Running => {
            ui.label(RichText::new("Playing now").font(sign(40.0)).color(BONE));
            return;
        }
        _ => {}
    }
    ui.horizontal(|ui| {
        match state {
            GameState::Missing => {
                if button(ui, "Install", Tone::Primary).clicked() {
                    app.install(id);
                }
            }
            GameState::Queued => {
                if button(ui, "Cancel", Tone::Plain).clicked() {
                    app.cancel(id);
                }
            }
            GameState::Ready { update } => {
                if button(ui, "Play", Tone::Primary).clicked() {
                    app.play(id);
                }
                if *update && button(ui, &format!("Update to {}", game.version), Tone::Plain).clicked() {
                    app.install(id);
                }
            }
            _ => {}
        }
        if button(ui, "Open file", Tone::Plain).clicked() {
            app.file_open = !app.file_open;
        }
    });
    let note = match state {
        GameState::Missing => return how_big(ui, game),
        GameState::Queued => {
            if !app.library.installed.contains_key(id) {
                how_big(ui, game);
            }
            "Waiting for the current download".into()
        }
        _ => match app.library.played.get(id) {
            Some(record) => {
                format!("Version {}. Played for {}", installed_version(app, game), playtime(record.seconds))
            }
            None => format!("Version {}. Not played yet", installed_version(app, game)),
        },
    };
    hint(ui, &note);
}

fn installed_version(app: &App, game: &Game) -> String {
    app.library.installed.get(&game.id).map_or_else(|| game.version.clone(), |i| i.version.clone())
}

// ---------------------------------------------------------------- the row of games

fn cards(app: &mut App, ui: &mut Ui, strip: Rect) {
    let shelf = app.shelf();
    let card = vec2(188.0, 106.0);
    let step = card.x + 16.0;
    let still = app.settings.reduce_motion;
    ui.scope_builder(UiBuilder::new().max_rect(strip), |ui| {
        ScrollArea::horizontal()
            .id_salt("cards")
            .auto_shrink([false, false])
            .scroll_source(egui::scroll_area::ScrollSource::ALL)
            .show(ui, |ui| {
                let total = MARGIN * 2.0 + step * shelf.len() as f32;
                let (row, _) =
                    ui.allocate_exact_size(vec2(total.max(strip.width()), strip.height() - 6.0), Sense::hover());
                // An ordinary wheel moves the row sideways.
                if ui.rect_contains_pointer(strip) {
                    let wheel = ui.input(|i| i.smooth_scroll_delta().y);
                    if wheel != 0.0 {
                        ui.scroll_with_delta(vec2(wheel, 0.0));
                    }
                }
                for (index, game) in shelf.iter().enumerate() {
                    let since = app.uptime() - 1.7 - index as f32 * 0.07;
                    let enter = if still { 1.0 } else { 1.0 - (1.0 - (since / 0.45).clamp(0.0, 1.0)).powi(3) };
                    let at = pos2(row.left() + MARGIN + step * index as f32, row.top() + 18.0 + (1.0 - enter) * 180.0);
                    one_card(app, ui, Rect::from_min_size(at, card), game);
                }
                if let Some(index) = shelf.iter().position(|g| Some(&g.id) == app.selected.as_ref()) {
                    let left = row.left() + MARGIN + step * index as f32;
                    let x = if still {
                        left
                    } else {
                        ui.ctx().animate_value_with_time(Id::new("under"), left - row.left(), 0.2) + row.left()
                    };
                    let bar = Rect::from_min_size(pos2(x, row.top() + 18.0 + card.y + 8.0), vec2(card.x, 4.0));
                    ui.painter().rect_filled(bar, 0.0, RED);
                    if app.scroll_to_selected {
                        app.scroll_to_selected = false;
                        let seen =
                            Rect::from_min_size(pos2(left - MARGIN, row.top()), vec2(card.x + MARGIN * 2.0, 10.0));
                        ui.scroll_to_rect(seen, None);
                    }
                }
            });
    });
}

fn one_card(app: &mut App, ui: &mut Ui, rect: Rect, game: &Game) {
    let chosen = app.selected.as_deref() == Some(&game.id);
    let response = ui.interact(rect, Id::new(("card", &game.id)), Sense::click());
    response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, chosen, &game.name));
    let state = app.state_of(&game.id);
    let hot = ui.ctx().animate_bool_with_time(response.id, response.hovered() || response.has_focus(), 0.14);
    let up = ui.ctx().animate_bool_with_time(response.id.with("up"), chosen, 0.2);
    let plate = rect.translate(vec2(0.0, -6.0 * hot.max(up * 0.5))).expand(hot * 4.0);
    let away = lean(ui, rect, if app.settings.reduce_motion { 0.0 } else { hot });

    let mut shapes: Vec<Shape> = Vec::new();
    shapes.push(Shape::rect_filled(
        plate.translate(vec2(0.0, 5.0 + 5.0 * hot)).expand(1.0),
        0.0,
        Color32::from_black_alpha(150),
    ));
    let light = lerp(0.52..=1.0, hot.max(up));
    match game.cover.as_deref().and_then(|url| app.cover(url)) {
        Some(texture) => {
            let uv = fill(texture.size_vec2(), plate.size());
            shapes.push(picture(texture.id(), plate, uv, Color32::from_gray((light * 255.0) as u8)));
        }
        None => blank_plate(ui, &mut shapes, plate, &game.name, light),
    }
    // Name and state on a dark foot, so they read over any artwork.
    let foot = Rect::from_min_max(pos2(plate.left(), plate.bottom() - 42.0), plate.max);
    shapes.push(Shape::rect_filled(foot, 0.0, glass(0.84)));
    let name = elide(ui, &game.name, bold(14.0), plate.width() - 22.0);
    let line = |words: String, font: FontId, color: Color32| ui.painter().layout_no_wrap(words, font, color);
    shapes.push(Shape::galley(foot.min + vec2(10.0, 3.0), line(name, bold(14.0), BONE), BONE));
    let (status, color) = match &state {
        GameState::Missing => ("Not installed".to_owned(), ASH),
        GameState::Queued => ("Waiting".to_owned(), ASH),
        GameState::Working(p) => (format!("Installing {:.0}%", p.fraction() * 100.0), RED_INK),
        GameState::Running => ("Playing now".to_owned(), RED_INK),
        GameState::Ready { update: true } => ("Update ready".to_owned(), RED_INK),
        GameState::Ready { .. } => ("Ready".to_owned(), BONE),
    };
    shapes.push(Shape::galley(foot.min + vec2(10.0, 19.0), line(status, text(12.5), color), color));
    if let GameState::Working(p) = &state {
        let bar = Rect::from_min_size(plate.left_bottom() - vec2(0.0, 4.0), vec2(plate.width() * p.fraction(), 4.0));
        shapes.push(Shape::rect_filled(bar, 0.0, RED));
    }
    let edge = if chosen { BONE } else { EDGE.lerp_to_gamma(BONE, hot) };
    let thick = if chosen { 2.0 } else { 1.0 };
    shapes.push(Shape::rect_stroke(plate, 0.0, Stroke::new(thick, edge), egui::StrokeKind::Inside));
    if hot > 0.01 {
        // Light slides over the glass with the pointer.
        let x = plate.left() + plate.width() * (0.5 + away.x * 0.45);
        let sheen = vec![
            pos2(x - 10.0, plate.top()),
            pos2(x + 26.0, plate.top()),
            pos2(x - 4.0, plate.bottom()),
            pos2(x - 40.0, plate.bottom()),
        ];
        shapes.push(Shape::convex_polygon(sheen, Color32::from_white_alpha((hot * 16.0) as u8), Stroke::NONE));
    }
    let painter = ui.painter().with_clip_rect(ui.clip_rect().expand2(vec2(0.0, 40.0)));
    tilted(&painter, plate, away, shapes);

    let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
    if response.clicked() {
        app.select(&game.id);
    }
    if response.double_clicked() && matches!(state, GameState::Ready { .. }) {
        app.play(&game.id);
    }
}

/// A steel plate with the game's initials, for games without artwork.
fn blank_plate(ui: &Ui, shapes: &mut Vec<Shape>, plate: Rect, name: &str, light: f32) {
    shapes.push(Shape::rect_filled(plate, 0.0, PLATE.gamma_multiply(light).to_opaque()));
    let initials: String =
        name.split_whitespace().filter_map(|w| w.chars().next()).take(3).collect::<String>().to_uppercase();
    let galley = ui.painter().layout_no_wrap(initials, sign(78.0), EDGE);
    let at = pos2(plate.right() - galley.size().x - 10.0, plate.top() - 14.0);
    shapes.push(Shape::galley(at, galley, EDGE));
    let cut = vec![plate.left_top(), plate.left_top() + vec2(34.0, 0.0), plate.left_top() + vec2(0.0, 34.0)];
    shapes.push(Shape::convex_polygon(cut, RED.gamma_multiply(light).to_opaque(), Stroke::NONE));
}

pub fn elide(ui: &Ui, words: &str, font: FontId, room: f32) -> String {
    let wide = |t: &str| ui.painter().layout_no_wrap(t.to_owned(), font.clone(), BONE).size().x;
    if wide(words) <= room {
        return words.to_owned();
    }
    let mut cut: Vec<char> = words.chars().collect();
    while !cut.is_empty() && wide(&format!("{}…", cut.iter().collect::<String>())) > room {
        cut.pop();
    }
    format!("{}…", cut.iter().collect::<String>().trim_end())
}

// ---------------------------------------------------------------- the paper file

/// Everything about a game, on a sheet that slides in from the right.
fn dossier(app: &mut App, ui: &mut Ui, full: Rect, game: &Game) {
    let time = if app.settings.reduce_motion { 0.0 } else { 0.26 };
    let t = ui.ctx().animate_bool_with_time(Id::new("file"), app.file_open, time);
    if t <= 0.0 {
        return;
    }
    let slide = 1.0 - (1.0 - t).powi(3);
    let width = 430.0;
    let sheet = Rect::from_min_size(pos2(full.right() - width * slide, full.top()), vec2(width, full.height()));
    let away = ui.interact(Rect::from_min_max(full.min, sheet.left_bottom()), Id::new("file-away"), Sense::click());
    ui.painter().rect_filled(full, 0.0, Color32::from_black_alpha((slide * 120.0) as u8));
    if away.clicked() || ui.input(|i| i.key_pressed(Key::Escape)) {
        app.file_open = false;
    }
    // Paper is opaque to the pointer too.
    ui.interact(sheet, Id::new("file-sheet"), Sense::click_and_drag());
    ui.painter().rect_filled(sheet, 0.0, BONE);
    ui.painter().rect_filled(Rect::from_min_size(sheet.min, vec2(10.0, sheet.height())), 0.0, RED);

    ui.scope_builder(UiBuilder::new().max_rect(sheet).sense(Sense::hover()), |ui| {
        ui.set_clip_rect(sheet);
        ScrollArea::vertical().id_salt(("file", &game.id)).auto_shrink([false, false]).show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin { left: 38, right: 28, top: 26, bottom: 30 }).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                paper(ui, &game.name.to_uppercase(), sign(40.0), BLACK, 38.0);
                if !game.description.is_empty() {
                    ui.add_space(4.0);
                    paper(ui, &game.description, text(16.0), BLACK, 24.0);
                }
                if !game.notes.is_empty() {
                    ui.add_space(12.0);
                    paper(ui, &format!("What's new in {}", game.version), bold(17.0), BLACK, 24.0);
                    paper(ui, &game.notes, text(16.0), BLACK, 24.0);
                }
                ui.add_space(14.0);
                facts(app, ui, game);
                ui.add_space(18.0);
                care(app, ui, game);
            });
        });
    });
}

fn paper(ui: &mut Ui, words: &str, font: FontId, color: Color32, line: f32) {
    ui.add(egui::Label::new(RichText::new(words).font(font).color(color).line_height(Some(line))).wrap());
}

fn facts(app: &App, ui: &mut Ui, game: &Game) {
    let mut rows: Vec<(&str, String)> = Vec::new();
    if let Some(installed) = app.library.installed.get(&game.id) {
        rows.push(("Installed", installed.version.clone()));
    } else if app.is_listed(&game.id) {
        if game.installed_size > 0 {
            rows.push(("Size on your PC", size(game.installed_size)));
        }
        rows.push(("Download", size(game.download_size())));
    }
    if !app.is_listed(&game.id) {
        rows.push(("Status", "No longer offered".into()));
    } else if app.library.installed.get(&game.id).is_none_or(|i| i.version != game.version) {
        rows.push(("Newest version", game.version.clone()));
    }
    if !game.released.is_empty() {
        rows.push(("Released", long_date(&game.released)));
    }
    if !game.engine.is_empty() {
        rows.push(("Made with", game.engine.clone()));
    }
    if let Some(record) = app.library.played.get(&game.id) {
        rows.push(("Played for", playtime(record.seconds)));
    }
    let soft = Color32::from_rgb(0x5C, 0x5A, 0x55);
    for (name, value) in rows {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
        let painter = ui.painter();
        painter.hline(rect.x_range(), rect.top(), Stroke::new(1.0, Color32::from_rgb(0xBD, 0xBA, 0xB1)));
        painter.text(rect.left_center(), Align2::LEFT_CENTER, name, text(15.0), soft);
        painter.text(rect.right_center(), Align2::RIGHT_CENTER, value, bold(15.0), BLACK);
    }
}

fn care(app: &mut App, ui: &mut Ui, game: &Game) {
    let id = game.id.as_str();
    let GameState::Ready { update } = app.state_of(id) else { return };
    if app.confirm_remove.as_deref() == Some(id) {
        paper(ui, "Remove it from this PC? You can install it again later.", text(16.0), BLACK, 24.0);
        ui.horizontal(|ui| {
            if button(ui, "Remove game", Tone::Danger).clicked() {
                app.remove(id);
            }
            if button(ui, "Keep it", Tone::Plain).clicked() {
                app.confirm_remove = None;
            }
        });
        return;
    }
    ui.horizontal_wrapped(|ui| {
        if button(ui, "Open folder", Tone::Plain).clicked() {
            app.open_folder(id);
        }
        if app.is_listed(id) && !update && button(ui, "Repair", Tone::Plain).clicked() {
            app.file_open = false;
            app.install(id);
        }
        if button(ui, "Remove", Tone::Danger).clicked() {
            app.confirm_remove = Some(id.to_owned());
        }
    });
}

// ---------------------------------------------------------------- nothing to show

fn empty(app: &mut App, ui: &mut Ui) {
    let area = ui.max_rect().shrink2(vec2(MARGIN, 0.0));
    let area = Rect::from_min_size(pos2(area.left(), area.top() + area.height() * 0.30), vec2(520.0, 360.0));
    ui.scope_builder(UiBuilder::new().max_rect(area), |ui| {
        let title = |ui: &mut Ui, words: &str| {
            ui.label(RichText::new(words).font(sign(84.0)).color(BONE).line_height(Some(80.0)));
        };
        if app.catalog_loading && !app.catalog_fetched && app.catalog_problem.is_none() {
            return title(ui, "CONNECTING");
        }
        if let Some(problem) = app.catalog_problem.clone() {
            title(ui, "NO SIGNAL");
            body(
                ui,
                &format!("The game list could not be loaded: {problem}. Games you install stay playable offline."),
            );
            ui.add_space(10.0);
            if button(ui, "Try again", Tone::Primary).clicked() {
                app.refresh(true);
            }
            return;
        }
        title(ui, "NOTHING IN HERE YET");
        body(ui, "The first game appears by itself as soon as it is published.");
        if app.settings.developer {
            ui.add_space(10.0);
            if button(ui, "Publish a game", Tone::Primary).clicked() {
                app.open_publish();
            }
        }
    });
}
