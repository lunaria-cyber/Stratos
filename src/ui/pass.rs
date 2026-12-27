//! The security pass: who is signed in, shown as a card you can tilt.

use eframe::egui::{
    self, Align2, Color32, FontId, Id, Key, Order, Rect, RichText, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2,
};

use super::library::elide;
use super::theme::*;
use super::{Tone, button, fill, picture, tilted};
use crate::app::{App, SignIn};

const SOFT: Color32 = Color32::from_rgb(0x5C, 0x5A, 0x55);

/// Rises with the hours played on Stratos.
pub fn clearance(seconds: u64) -> u8 {
    match seconds / 3600 {
        0 => 1,
        1..5 => 2,
        5..20 => 3,
        20..60 => 4,
        _ => 5,
    }
}

/// The button in the top bar.
pub fn chip(app: &mut App, ui: &mut Ui) {
    let profile = app.settings.discord.clone();
    let Some(profile) = profile else {
        let busy = matches!(app.sign_in, SignIn::Waiting(_));
        let words = if busy { "Waiting for Discord" } else { "Sign in with Discord" };
        if button(ui, words, Tone::Plain).clicked() {
            app.pass_open = true;
            if !busy {
                app.start_sign_in();
            }
        }
        return;
    };
    let name = elide(ui, &profile.name, label(18.0), 170.0);
    let galley = ui.painter().layout_no_wrap(name, label(18.0), Color32::PLACEHOLDER);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 58.0, 40.0), Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Your security pass"));
    let hot = ui.ctx().animate_bool_with_time(response.id, response.hovered() || response.has_focus(), 0.12);
    ui.painter().rect_filled(rect, 0.0, glass(0.7).lerp_to_gamma(BONE, hot));
    let photo = Rect::from_min_size(rect.right_top() - vec2(40.0, 0.0), vec2(40.0, 40.0));
    let mut shapes = Vec::new();
    portrait(app, ui, &mut shapes, photo, &profile.name);
    ui.painter().extend(shapes);
    ui.painter().galley(rect.min + vec2(10.0, 20.0 - galley.size().y * 0.5), galley, BONE.lerp_to_gamma(BLACK, hot));
    if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        app.pass_open = true;
    }
}

fn portrait(app: &mut App, ui: &Ui, shapes: &mut Vec<Shape>, rect: Rect, name: &str) {
    let key = format!("file:{}", app.paths.avatar().display());
    let texture = if app.settings.discord.is_some() && app.paths.avatar().is_file() { app.cover(&key) } else { None };
    match texture {
        Some(texture) => {
            shapes.push(picture(texture.id(), rect, fill(texture.size_vec2(), rect.size()), Color32::WHITE));
        }
        None => {
            shapes.push(Shape::rect_filled(rect, 0.0, PLATE));
            let initial = name.chars().next().unwrap_or('?').to_uppercase().to_string();
            let galley = ui.painter().layout_no_wrap(initial, sign(rect.height() * 0.74), BONE);
            shapes.push(Shape::galley(rect.center() - galley.size() * 0.5, galley, BONE));
        }
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let time = if app.settings.reduce_motion { 0.0 } else { 0.32 };
    let t = ui.ctx().animate_bool_with_time(Id::new("pass"), app.pass_open, time);
    if t <= 0.0 {
        return;
    }
    let ease = 1.0 - (1.0 - t).powi(3);
    let screen = ui.ctx().content_rect();
    let card = vec2(330.0, 500.0);
    let center = pos2(screen.center().x, screen.center().y - 44.0);
    // It drops in from above, swinging a little, as if on a lanyard.
    let rect = Rect::from_center_size(center - vec2(0.0, (1.0 - ease) * (screen.height() * 0.5 + 300.0)), card);

    egui::Area::new(Id::new("pass-area")).order(Order::Middle).fixed_pos(screen.min).show(ui.ctx(), |ui| {
        let (all, backdrop) = ui.allocate_exact_size(screen.size(), Sense::click());
        ui.painter().rect_filled(all, 0.0, Color32::from_black_alpha((ease * 205.0) as u8));
        let on_card = ui.interact(rect, Id::new("pass-card"), Sense::click());

        let sway = if app.settings.reduce_motion {
            Vec2::ZERO
        } else {
            let swing = (1.0 - ease) * 1.6 + 0.10 * (app.uptime() * 0.9).sin();
            super::lean(ui, rect, 0.8) + vec2(swing, 0.0)
        };
        // Lanyard
        let strap = |x: f32| {
            vec![
                pos2(center.x + x - 13.0, screen.top()),
                pos2(center.x + x + 13.0, screen.top()),
                rect.center_top() + vec2(12.0, 22.0),
                rect.center_top() + vec2(-12.0, 22.0),
            ]
        };
        for x in [-34.0, 34.0] {
            ui.painter().add(Shape::convex_polygon(strap(x), RED.gamma_multiply(0.92), Stroke::NONE));
        }
        let shapes = card_face(app, ui, rect);
        tilted(ui.painter(), rect, sway, shapes);

        let below = Rect::from_center_size(pos2(center.x, rect.bottom() + 52.0), vec2(470.0, 60.0));
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(below).layout(egui::Layout::top_down(egui::Align::Center)),
            |ui| {
                controls(app, ui);
            },
        );
        if (backdrop.clicked() && !on_card.hovered()) || ui.input(|i| i.key_pressed(Key::Escape)) {
            app.pass_open = false;
        }
    });
}

fn controls(app: &mut App, ui: &mut Ui) {
    let words = |ui: &mut Ui, t: &str, c: Color32| {
        ui.add(egui::Label::new(RichText::new(t).font(text(15.5)).color(c)).wrap());
    };
    if app.settings.discord.is_some() {
        if button(ui, "Sign out", Tone::Plain).clicked() {
            app.sign_out();
        }
        return;
    }
    match &app.sign_in {
        SignIn::Waiting(_) => {
            words(ui, "Finish signing in with Discord in your browser.", BONE);
            if button(ui, "Cancel", Tone::Plain).clicked() {
                app.stop_sign_in();
            }
        }
        SignIn::Failed(why) => {
            words(ui, &why.clone(), RED_INK);
            if button(ui, "Try again", Tone::Plain).clicked() {
                app.start_sign_in();
            }
        }
        SignIn::Idle => {
            if button(ui, "Sign in with Discord", Tone::Plain).clicked() {
                app.start_sign_in();
            }
            words(ui, "Stratos only sees your name and picture, and keeps them on this PC.", ASH);
        }
    }
}

fn card_face(app: &mut App, ui: &Ui, rect: Rect) -> Vec<Shape> {
    let mut shapes = Vec::new();
    let line = |words: &str, font: FontId, color: Color32| ui.painter().layout_no_wrap(words.to_owned(), font, color);
    let put = |shapes: &mut Vec<Shape>, x: f32, y: f32, anchor: Align2, words: &str, font: FontId, color: Color32| {
        let galley = line(words, font, color);
        let at = anchor.anchor_size(rect.min + vec2(x, y), galley.size()).min;
        shapes.push(Shape::galley(at, galley, color));
    };
    let profile = app.settings.discord.clone();
    let seconds: u64 = app.library.played.values().map(|r| r.seconds).sum();

    shapes.push(Shape::rect_filled(rect.translate(vec2(0.0, 14.0)).expand(2.0), 14.0, Color32::from_black_alpha(140)));
    shapes.push(Shape::rect_filled(rect, 14.0, BONE));
    let band = Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + 92.0));
    let round = egui::CornerRadius { nw: 14, ne: 14, sw: 0, se: 0 };
    shapes.push(Shape::rect_filled(band, round, RED));
    let slot = Rect::from_center_size(rect.center_top() + vec2(0.0, 18.0), vec2(58.0, 10.0));
    shapes.push(Shape::rect_filled(slot, 5.0, BLACK));
    put(&mut shapes, 26.0, 58.0, Align2::LEFT_CENTER, "STRATOS", sign(42.0), Color32::WHITE);

    let level = clearance(seconds);
    let photo = Rect::from_min_size(rect.min + vec2(26.0, 116.0), vec2(168.0, 168.0));
    let name = profile.as_ref().map_or("Visitor", |p| &p.name).to_owned();
    portrait(app, ui, &mut shapes, photo, if profile.is_some() { &name } else { "?" });
    shapes.push(Shape::rect_stroke(photo, 0.0, Stroke::new(3.0, BLACK), egui::StrokeKind::Outside));

    // Clearance, large, beside the photo.
    put(&mut shapes, 214.0, 116.0, Align2::LEFT_TOP, "Clearance", bold(14.0), SOFT);
    let shown = if profile.is_some() { level.to_string() } else { "0".into() };
    put(&mut shapes, 212.0, 118.0, Align2::LEFT_TOP, &shown, sign(124.0), RED);
    for i in 0..5u8 {
        let bar = Rect::from_min_size(rect.min + vec2(214.0 + f32::from(i) * 18.0, 262.0), vec2(13.0, 22.0));
        let on = profile.is_some() && i < level;
        shapes.push(Shape::rect_filled(bar, 0.0, if on { RED } else { Color32::from_rgb(0xCF, 0xCC, 0xC3) }));
    }

    let mut point = 46.0;
    while point > 22.0 && line(&name.to_uppercase(), sign(point), BLACK).size().x > 278.0 {
        point -= 2.0;
    }
    let fitted = elide(ui, &name.to_uppercase(), sign(point), 278.0);
    put(&mut shapes, 26.0, 326.0, Align2::LEFT_CENTER, &fitted, sign(point), BLACK);
    let handle = profile.as_ref().map_or_else(|| "Not signed in".to_owned(), |p| format!("@{}", p.username));
    put(&mut shapes, 26.0, 361.0, Align2::LEFT_CENTER, &handle, text(16.0), SOFT);

    let count = app.library.installed.len();
    for (x, title, value) in [
        (26.0, "Installed", format!("{count} {}", if count == 1 { "game" } else { "games" })),
        (166.0, "Played for", if seconds == 0 { "No time yet".into() } else { super::playtime(seconds) }),
    ] {
        put(&mut shapes, x, 388.0, Align2::LEFT_CENTER, title, text(13.5), SOFT);
        put(&mut shapes, x, 407.0, Align2::LEFT_CENTER, &value, bold(15.5), BLACK);
    }

    // The bars are made from the account's own number, so every card differs.
    let id = profile.as_ref().map_or("0", |p| &p.id);
    let mut seed = id.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
    let mut x = 26.0;
    while x < 300.0 {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        let thick = 1.5 + ((seed >> 33) % 4) as f32 * 1.4;
        let gap = 2.0 + ((seed >> 41) % 3) as f32 * 1.5;
        let bar = Rect::from_min_size(rect.min + vec2(x, 434.0), vec2(thick.min(304.0 - x), 42.0));
        shapes.push(Shape::rect_filled(bar, 0.0, BLACK));
        x += thick + gap;
    }
    shapes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clearance_rises_with_time_played() {
        assert_eq!(clearance(0), 1);
        assert_eq!(clearance(2 * 3600), 2);
        assert_eq!(clearance(19 * 3600), 3);
        assert_eq!(clearance(100 * 3600), 5);
    }
}
