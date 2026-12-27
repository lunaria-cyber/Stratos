//! Messages that slide in at the top right and leave by themselves.

use eframe::egui::{self, Id, Order, Rect, RichText, Shape, Stroke, Ui, pos2, vec2};

use super::theme::*;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Level {
    /// Only written to the activity list.
    Info,
    Good,
    Bad,
}

pub struct Notice {
    pub level: Level,
    pub text: String,
    age: f32,
    serial: u64,
}

#[derive(Default)]
pub struct Notices {
    pub history: Vec<(Level, String)>,
    live: Vec<Notice>,
    serial: u64,
}

impl Notices {
    pub fn push(&mut self, level: Level, text: &str) {
        let text = super::sentence(text);
        if self.history.len() >= 200 {
            self.history.remove(0);
        }
        self.history.push((level, text.clone()));
        if level != Level::Info {
            self.live.retain(|n| n.text != text);
            if self.live.len() >= 4 {
                self.live.remove(0);
            }
            self.serial += 1;
            self.live.push(Notice { level, text, age: 0.0, serial: self.serial });
        }
    }

    pub fn active(&self) -> bool {
        !self.live.is_empty()
    }

    pub fn show(&mut self, ui: &Ui, dt: f32, still: bool) {
        let screen = ui.ctx().content_rect();
        let mut y = screen.top() + 84.0;
        for notice in &mut self.live {
            let life = if notice.level == Level::Bad { 10.0 } else { 5.0 };
            let slide = if still { 1.0 } else { 1.0 - (1.0 - (notice.age / 0.28).min(1.0)).powi(3) };
            let leave = if still { 0.0 } else { ((notice.age - life + 0.22) / 0.22).clamp(0.0, 1.0) };
            let shift = (1.0 - slide + leave) * 400.0;
            let area = egui::Area::new(Id::new(("notice", notice.serial)))
                .order(Order::Foreground)
                .fixed_pos(pos2(screen.right() - 384.0 + shift, y))
                .constrain(false);
            let response = area
                .show(ui.ctx(), |ui| {
                    let background = ui.painter().add(Shape::Noop);
                    let inner = egui::Frame::new()
                        .inner_margin(egui::Margin { left: 26, right: 16, top: 12, bottom: 14 })
                        .show(ui, |ui| {
                            ui.set_width(318.0);
                            ui.add(egui::Label::new(RichText::new(&notice.text).font(text(15.5)).color(BONE)).wrap());
                        })
                        .response
                        .rect;
                    let bar = if notice.level == Level::Bad { RED } else { BONE };
                    let left = Rect::from_min_size(inner.min, vec2(8.0, inner.height()));
                    let time = (1.0 - notice.age / life).clamp(0.0, 1.0);
                    let clock = Rect::from_min_size(
                        pos2(inner.left() + 8.0, inner.bottom() - 2.0),
                        vec2((inner.width() - 8.0) * time, 2.0),
                    );
                    ui.painter().set(
                        background,
                        Shape::Vec(vec![
                            Shape::rect_filled(inner, 0.0, STEEL),
                            Shape::rect_stroke(inner, 0.0, Stroke::new(1.0, EDGE), egui::StrokeKind::Inside),
                            Shape::rect_filled(left, 0.0, bar),
                            Shape::rect_filled(clock, 0.0, bar.gamma_multiply(0.7)),
                        ]),
                    );
                    ui.interact(inner, Id::new(("dismiss", notice.serial)), egui::Sense::click())
                })
                .inner;
            y += response.rect.height() + 10.0;
            // Reading it holds it in place.
            if !response.hovered() {
                notice.age += dt;
            }
            if response.on_hover_text("Click to dismiss").clicked() {
                notice.age = notice.age.max(life - 0.22);
            }
        }
        self.live.retain(|n| n.age < if n.level == Level::Bad { 10.0 } else { 5.0 });
    }
}
