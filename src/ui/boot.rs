//! Power coming on: the letters of the name light one after another, then
//! the shutters part. Any key or click skips it.

use eframe::egui::{Align2, Color32, Painter, Rect, Shape, Stroke, lerp, pos2, vec2};

use super::chamber::mark;
use super::theme::*;

pub const LENGTH: f32 = 2.3;
const PART: f32 = 1.55;

/// Returns false once it is over.
pub fn paint(painter: &Painter, rect: Rect, t: f32) -> bool {
    if t >= LENGTH {
        return false;
    }
    let open = ((t - PART) / (LENGTH - PART)).clamp(0.0, 1.0);
    let open = open * open * (3.0 - 2.0 * open);
    let travel = open * (rect.height() * 0.5 + 40.0);
    let middle = rect.center().y;
    let top = Rect::from_min_max(rect.min, pos2(rect.right(), middle)).translate(vec2(0.0, -travel));
    let bottom = Rect::from_min_max(pos2(rect.left(), middle), rect.max).translate(vec2(0.0, travel));
    for half in [top, bottom] {
        painter.rect_filled(half, 0.0, BLACK);
    }
    for (edge, sign_of) in [(top.bottom(), -1.0), (bottom.top(), 1.0)] {
        if open > 0.0 {
            stripes(painter, Rect::from_two_pos(pos2(rect.left(), edge), pos2(rect.right(), edge + 16.0 * sign_of)));
        }
        painter.hline(rect.x_range(), edge, Stroke::new(2.0, RED));
    }
    let line = ((t - 0.15) / 0.5).clamp(0.0, 1.0);
    let reach = rect.width() * 0.5 * (1.0 - (1.0 - line).powi(3));
    if open == 0.0 {
        let glow = Rect::from_center_size(rect.center(), vec2(reach * 2.0, 2.0));
        painter.rect_filled(glow.expand2(vec2(0.0, 3.0)), 0.0, RED.gamma_multiply(0.35));
        painter.rect_filled(glow, 0.0, RED_HOT);
    }

    // Name on the upper shutter, sitting on the line.
    let fade = 1.0 - (open * 1.6).min(1.0);
    let size = 148.0_f32.min(rect.width() * 0.15);
    let word: Vec<char> = "STRATOS".chars().collect();
    let widths: Vec<f32> = word
        .iter()
        .map(|c| painter.layout_no_wrap(c.to_string(), sign(size), Color32::WHITE).size().x + size * 0.035)
        .collect();
    let total: f32 = widths.iter().sum();
    let mut x = rect.center().x - total * 0.5;
    let base = top.bottom() - 6.0;
    let badge = Rect::from_min_size(pos2(x, base - size * 1.55), vec2(38.0, 38.0));
    if t > 0.35 && fade > 0.0 {
        mark(painter, badge, fade);
    }
    for (i, c) in word.iter().enumerate() {
        let since = t - 0.40 - i as f32 * 0.10;
        // Each letter stutters twice before it holds.
        let light = match since {
            s if s < 0.0 => 0.0,
            s if s < 0.05 => 0.8,
            s if s < 0.10 => 0.15,
            s => lerp(0.5..=1.0, ((s - 0.10) / 0.25).min(1.0)),
        } * fade;
        if light > 0.0 {
            painter.text(pos2(x, base), Align2::LEFT_BOTTOM, c, sign(size), BONE.gamma_multiply(light));
        }
        x += widths[i];
    }
    true
}

pub fn stripes(painter: &Painter, rect: Rect) {
    let painter = painter.with_clip_rect(rect.intersect(painter.clip_rect()));
    painter.rect_filled(rect, 0.0, BLACK);
    let (step, h) = (30.0, rect.height());
    let mut x = rect.left() - h;
    while x < rect.right() {
        let bar = vec![
            pos2(x + h, rect.top()),
            pos2(x + h + step * 0.5, rect.top()),
            pos2(x + step * 0.5, rect.bottom()),
            pos2(x, rect.bottom()),
        ];
        painter.add(Shape::convex_polygon(bar, RED, Stroke::NONE));
        x += step;
    }
}
