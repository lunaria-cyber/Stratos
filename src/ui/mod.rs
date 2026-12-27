pub mod boot;
pub mod chamber;
pub mod library;
pub mod notices;
pub mod pass;
pub mod publish;
pub mod settings;
pub mod theme;

use eframe::egui::{
    self, Color32, Painter, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, Ui, Vec2,
    epaint::{ClippedShape, Primitive},
    lerp, pos2, vec2,
};
use theme::*;

pub fn size(bytes: u64) -> String {
    let b = bytes as f64;
    if b >= 1e9 {
        format!("{:.2} GB", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.0} MB", b / 1e6)
    } else {
        format!("{:.0} KB", (b / 1e3).max(1.0))
    }
}

/// Turns "the file is gone" into "The file is gone."
pub fn sentence(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => format!("{}{}.", first.to_uppercase(), chars.as_str().trim_end_matches('.')),
        None => String::new(),
    }
}

pub fn playtime(seconds: u64) -> String {
    match seconds {
        0..60 => "less than a minute".into(),
        60..3600 => format!("{} min", seconds / 60),
        _ => format!("{:.1} hours", seconds as f64 / 3600.0),
    }
}

/// "27 December 2026" from "2026-12-27"
pub fn long_date(iso: &str) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let mut parts = iso.split('-');
    let read = |p: Option<&str>| p.and_then(|p| p.parse::<usize>().ok());
    match (read(parts.next()), read(parts.next()), read(parts.next())) {
        (Some(y), Some(m @ 1..=12), Some(d)) => format!("{d} {} {y}", MONTHS[m - 1]),
        _ => iso.to_owned(),
    }
}

// ---------------------------------------------------------------- shapes

/// A plate with two opposite corners cut off.
pub fn chamfer(r: Rect, cut: f32) -> Vec<Pos2> {
    vec![
        pos2(r.left() + cut, r.top()),
        r.right_top(),
        pos2(r.right(), r.bottom() - cut),
        pos2(r.right() - cut, r.bottom()),
        r.left_bottom(),
        pos2(r.left(), r.top() + cut),
    ]
}

/// The part of a plate up to `t` of its width, cut on a slant.
fn wipe(r: Rect, cut: f32, t: f32) -> Vec<Pos2> {
    let slant = 14.0;
    let x = lerp(r.left()..=r.right() + slant + cut, t);
    let mut out: Vec<Pos2> = Vec::new();
    // Clip the plate against the moving slanted line.
    let points = chamfer(r, cut);
    let inside = |p: Pos2| p.x + slant * (p.y - r.top()) / r.height() - x;
    for i in 0..points.len() {
        let (a, b) = (points[i], points[(i + 1) % points.len()]);
        let (da, db) = (inside(a), inside(b));
        if da <= 0.0 {
            out.push(a);
        }
        if (da < 0.0 && db > 0.0) || (da > 0.0 && db < 0.0) {
            out.push(a + (b - a) * (da / (da - db)));
        }
    }
    out
}

/// Draws finished shapes as if they were printed on a card held at an angle.
/// `lean` runs from -1 to 1 on each axis.
pub fn tilted(painter: &Painter, rect: Rect, lean: Vec2, shapes: Vec<Shape>) {
    let ctx = painter.ctx();
    let everything = Rect::EVERYTHING;
    let shapes = shapes.into_iter().map(|shape| ClippedShape { clip_rect: everything, shape }).collect();
    let (ay, ax) = (lean.x * 0.20, -lean.y * 0.20);
    let (center, distance) = (rect.center(), 1100.0);
    for piece in ctx.tessellate(shapes, ctx.pixels_per_point()) {
        if let Primitive::Mesh(mut mesh) = piece.primitive {
            for vertex in &mut mesh.vertices {
                let d = vertex.pos - center;
                let (x, z) = (d.x * ay.cos(), -d.x * ay.sin());
                let (y, z) = (d.y * ax.cos() - z * ax.sin(), d.y * ax.sin() + z * ax.cos());
                vertex.pos = center + vec2(x, y) * (distance / (distance + z));
            }
            painter.add(Shape::mesh(mesh));
        }
    }
}

/// An image in small tiles, so that it bends correctly when tilted.
pub fn picture(texture: egui::TextureId, rect: Rect, uv: Rect, tint: Color32) -> Shape {
    let mut mesh = egui::Mesh::with_texture(texture);
    let (columns, rows) = (12u32, 8u32);
    for row in 0..=rows {
        for column in 0..=columns {
            let t = vec2(column as f32 / columns as f32, row as f32 / rows as f32);
            mesh.vertices.push(egui::epaint::Vertex {
                pos: rect.min + t * rect.size(),
                uv: uv.min + t * uv.size(),
                color: tint,
            });
        }
    }
    let stride = columns + 1;
    for row in 0..rows {
        for column in 0..columns {
            let i = row * stride + column;
            mesh.add_triangle(i, i + 1, i + stride);
            mesh.add_triangle(i + 1, i + stride, i + stride + 1);
        }
    }
    Shape::mesh(mesh)
}

/// The part of an image that fills a frame without stretching.
pub fn fill(image: Vec2, frame: Vec2) -> Rect {
    let scale = (frame.x / image.x).max(frame.y / image.y);
    Rect::from_center_size(pos2(0.5, 0.5), frame / (image * scale))
}

pub fn lean(ui: &Ui, rect: Rect, amount: f32) -> Vec2 {
    let Some(at) = ui.input(|i| i.pointer.hover_pos()) else { return Vec2::ZERO };
    let d = (at - rect.center()) / (rect.size() * 0.5);
    d.clamp(Vec2::splat(-1.0), Vec2::splat(1.0)) * amount
}

// ---------------------------------------------------------------- controls

#[derive(Clone, Copy, PartialEq)]
pub enum Tone {
    Primary,
    Plain,
    Danger,
}

pub fn button(ui: &mut Ui, name: &str, tone: Tone) -> Response {
    let primary = tone == Tone::Primary;
    let words = if primary { name.to_uppercase() } else { name.to_owned() };
    let font = if primary { sign(30.0) } else { label(17.0) };
    let pad = if primary { vec2(34.0, 9.0) } else { vec2(16.0, 8.0) };
    let galley = ui.painter().layout_no_wrap(words, font, Color32::PLACEHOLDER);
    let least = if primary { 150.0 } else { 0.0 };
    let area = vec2((galley.size().x + pad.x * 2.0).max(least), galley.size().y + pad.y * 2.0);
    let (rect, response) = ui.allocate_exact_size(area, Sense::click());
    response.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, ui.is_enabled(), name));
    if !ui.is_rect_visible(rect) {
        return response;
    }
    let lit = response.hovered() || response.has_focus();
    let hot = ui.ctx().animate_bool_with_time(response.id.with("hot"), lit, 0.16);
    let down = ui.ctx().animate_bool_with_time(response.id.with("down"), response.is_pointer_button_down_on(), 0.06);
    let plate = rect.shrink(down * 2.0);
    let cut = if primary { 14.0 } else { 9.0 };
    let painter = ui.painter();
    let ink = match tone {
        Tone::Primary => {
            let glow = rect.expand(3.0 + hot * 3.0);
            painter.add(Shape::convex_polygon(
                chamfer(glow, cut + 3.0),
                RED.gamma_multiply(0.18 + hot * 0.22),
                Stroke::NONE,
            ));
            painter.add(Shape::convex_polygon(chamfer(plate, cut), RED.lerp_to_gamma(RED_HOT, hot), Stroke::NONE));
            // Light runs across the plate once each time it is reached.
            if hot > 0.0 && hot < 1.0 && lit {
                let x = lerp(plate.left()..=plate.right() - 26.0, hot);
                let bar = vec![
                    pos2(x + 14.0, plate.top()),
                    pos2(x + 26.0, plate.top()),
                    pos2(x + 12.0, plate.bottom()),
                    pos2(x, plate.bottom()),
                ];
                painter.add(Shape::convex_polygon(bar, Color32::from_white_alpha(60), Stroke::NONE));
            }
            Color32::WHITE
        }
        Tone::Plain | Tone::Danger => {
            let (rest, flood) = if tone == Tone::Danger { (RED_INK, RED) } else { (BONE, BONE) };
            painter.add(Shape::convex_polygon(chamfer(plate, cut), glass(0.92), Stroke::NONE));
            if hot > 0.01 {
                painter.add(Shape::convex_polygon(wipe(plate, cut, hot), flood, Stroke::NONE));
            }
            let edge = if tone == Tone::Danger { RED } else { EDGE.lerp_to_gamma(BONE, hot) };
            painter.add(Shape::closed_line(chamfer(plate.shrink(0.5), cut), Stroke::new(1.0, edge)));
            let filled = if tone == Tone::Danger { Color32::WHITE } else { BLACK };
            if hot > 0.5 { filled } else { rest }
        }
    };
    if response.has_focus() {
        painter.add(Shape::closed_line(chamfer(rect.expand(4.0), cut + 3.0), Stroke::new(1.5, BONE)));
    }
    painter.galley(plate.center() - galley.size() * 0.5, galley, ink);
    response.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A row of choices with one red bar that slides to the chosen one.
pub fn tabs<T: Copy + PartialEq>(
    ui: &mut Ui,
    id: &str,
    options: &[(T, &str)],
    chosen: Option<T>,
    font: f32,
) -> Option<T> {
    const GAP: f32 = 26.0;
    let lay = |name: &str| ui.painter().layout_no_wrap(name.to_owned(), label(font), Color32::PLACEHOLDER);
    let names: Vec<_> = options.iter().map(|(_, name)| lay(name)).collect();
    let width = names.iter().map(|g| g.size().x + GAP).sum::<f32>() - GAP;
    let height = names.iter().map(|g| g.size().y).fold(0.0, f32::max) + 16.0;
    let (row, _) = ui.allocate_exact_size(vec2(width, height), Sense::hover());
    let key = ui.id().with(id);
    let mut clicked = None;
    let mut x = 0.0;
    for (index, ((value, name), galley)) in options.iter().zip(names).enumerate() {
        let rect = Rect::from_min_size(row.min + vec2(x, 0.0), vec2(galley.size().x, height));
        x += rect.width() + GAP;
        let response = ui.interact(rect.expand2(vec2(GAP * 0.4, 0.0)), key.with(index), Sense::click());
        let on = chosen == Some(*value);
        response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Button, true, on, *name));
        let lit = on || response.hovered() || response.has_focus();
        let hot = ui.ctx().animate_bool_with_time(response.id, lit, 0.12);
        ui.painter().galley(rect.center() - galley.size() * 0.5, galley, ASH.lerp_to_gamma(BONE, hot));
        if response.has_focus() {
            ui.painter().rect_stroke(rect.expand(5.0), 0.0, Stroke::new(1.0, BONE), egui::StrokeKind::Outside);
        }
        if on {
            let left = ui.ctx().animate_value_with_time(key.with("left"), rect.left() - row.left(), 0.18);
            let wide = ui.ctx().animate_value_with_time(key.with("wide"), rect.width(), 0.18);
            let bar = Rect::from_min_size(pos2(row.left() + left, rect.bottom() - 4.0), vec2(wide, 4.0));
            ui.painter().rect_filled(bar, 0.0, RED);
        }
        if response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            clicked = Some(*value);
        }
    }
    clicked
}

/// A lever switch.
pub fn toggle(ui: &mut Ui, on: &mut bool, name: &str, explain: &str) {
    let mut changed = false;
    ui.horizontal_top(|ui| {
        let (rect, response) = ui.allocate_exact_size(vec2(54.0, 26.0), Sense::click());
        response.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::Checkbox, true, *on, name));
        let t = ui.ctx().animate_bool_with_time(response.id, *on, 0.14);
        let edge = if response.hovered() || response.has_focus() { BONE } else { EDGE };
        let painter = ui.painter();
        painter.add(Shape::convex_polygon(chamfer(rect, 7.0), BLACK.lerp_to_gamma(RED, t), Stroke::new(1.0, edge)));
        let x = lerp(rect.left() + 4.0..=rect.right() - 26.0, t);
        let lever = Rect::from_min_size(pos2(x, rect.top() + 4.0), vec2(22.0, 18.0));
        painter.add(Shape::convex_polygon(chamfer(lever, 5.0), ASH.lerp_to_gamma(Color32::WHITE, t), Stroke::NONE));
        for i in 0..3 {
            let x = lever.center().x - 4.0 + i as f32 * 4.0;
            painter.vline(x, lever.y_range().shrink(5.0), Stroke::new(1.0, EDGE));
        }
        changed |= response.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
        ui.add_space(6.0);
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let words = egui::Label::new(RichText::new(name).font(bold(16.0)).color(BONE)).sense(Sense::click());
            changed |= ui.add(words).clicked();
            if !explain.is_empty() {
                hint(ui, explain);
            }
        });
    });
    if changed {
        *on = !*on;
    }
}

/// A fader from 0 to 1.
pub fn slider(ui: &mut Ui, value: &mut f32, name: &str) {
    let (rect, mut response) = ui.allocate_exact_size(vec2(240.0, 28.0), Sense::click_and_drag());
    let track = Rect::from_min_max(
        pos2(rect.left() + 9.0, rect.center().y - 3.0),
        pos2(rect.right() - 9.0, rect.center().y + 3.0),
    );
    let mut set = *value;
    if let Some(at) = response.interact_pointer_pos() {
        set = (at.x - track.left()) / track.width();
    }
    if response.has_focus() {
        ui.input(|i| {
            set += 0.05 * (i.num_presses(egui::Key::ArrowRight) as f32 - i.num_presses(egui::Key::ArrowLeft) as f32);
        });
    }
    let set = set.clamp(0.0, 1.0);
    if (set - *value).abs() > f32::EPSILON {
        *value = set;
        response.mark_changed();
    }
    response.widget_info(|| egui::WidgetInfo::slider(ui.is_enabled(), f64::from(set), name));
    let painter = ui.painter();
    let x = lerp(track.x_range(), set);
    painter.rect_filled(track, 0.0, EDGE);
    painter.rect_filled(Rect::from_min_max(track.min, pos2(x, track.bottom())), 0.0, RED);
    let lever = Rect::from_center_size(pos2(x, track.center().y), vec2(16.0, 26.0));
    let lit = response.hovered() || response.dragged() || response.has_focus();
    painter.add(Shape::convex_polygon(chamfer(lever, 4.0), if lit { Color32::WHITE } else { ASH }, Stroke::NONE));
    painter.vline(x, lever.y_range().shrink(7.0), Stroke::new(2.0, RED));
    response.on_hover_cursor(egui::CursorIcon::PointingHand);
}

pub fn heading(ui: &mut Ui, words: &str) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(10.0, 26.0), Sense::hover());
        ui.painter().rect_filled(rect.translate(vec2(0.0, 4.0)), 0.0, RED);
        ui.label(RichText::new(words).font(sign(30.0)).color(BONE));
    });
    ui.add_space(2.0);
}

pub fn body(ui: &mut Ui, words: &str) {
    ui.add(egui::Label::new(RichText::new(words).font(text(16.0)).color(BONE).line_height(Some(24.0))).wrap());
}

pub fn hint(ui: &mut Ui, words: &str) {
    ui.add(egui::Label::new(RichText::new(words).font(text(14.5)).color(ASH).line_height(Some(21.0))).wrap());
}

pub fn caption(ui: &mut Ui, words: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(words).font(bold(14.5)).color(BONE));
}

/// Words that settle out of noise when they change.
pub fn decode(words: &str, age: f32) -> String {
    const NOISE: &[u8] = b"ABCDEFGHKLMNPRSTUVXYZ0123456789";
    let count = words.chars().count().max(1) as f32;
    words
        .chars()
        .enumerate()
        .map(|(i, c)| {
            let settled = age > 0.10 + 0.34 * i as f32 / count;
            if settled || !c.is_alphanumeric() {
                return c;
            }
            let n = (i * 7 + (age * 40.0) as usize * 13) % NOISE.len();
            char::from(NOISE[n])
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting() {
        assert_eq!(sentence("élan is gone"), "Élan is gone.");
        assert_eq!(sentence(""), "");
        assert_eq!(size(500), "1 KB");
        assert_eq!(size(96_700_000), "97 MB");
        assert_eq!(size(2_340_000_000), "2.34 GB");
        assert_eq!(playtime(5400), "1.5 hours");
        assert_eq!(long_date("2026-12-27"), "27 December 2026");
        assert_eq!(long_date(""), "");
    }

    #[test]
    fn titles_settle_to_the_real_words() {
        assert_eq!(decode("SIGNAL DRIFT", 1.0), "SIGNAL DRIFT");
        assert_ne!(decode("SIGNAL DRIFT", 0.05), "SIGNAL DRIFT");
        assert_eq!(decode("SIGNAL DRIFT", 0.05).chars().nth(6), Some(' '));
    }

    #[test]
    fn wipe_grows_from_nothing_to_the_whole_plate() {
        let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 30.0));
        assert_eq!(wipe(r, 9.0, 1.0).len(), 6);
        assert!(wipe(r, 9.0, 0.5).iter().all(|p| p.x <= 70.0));
    }
}
