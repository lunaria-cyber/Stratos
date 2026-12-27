//! Black glass, bone white and warning red, with lettering taken from
//! industrial signs.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle, vec2,
};

pub const BLACK: Color32 = Color32::from_rgb(0x07, 0x08, 0x09);
pub const STEEL: Color32 = Color32::from_rgb(0x16, 0x18, 0x1B);
pub const PLATE: Color32 = Color32::from_rgb(0x22, 0x25, 0x29);
pub const EDGE: Color32 = Color32::from_rgb(0x4A, 0x4E, 0x53);
pub const ASH: Color32 = Color32::from_rgb(0xB4, 0xB3, 0xAE);
pub const BONE: Color32 = Color32::from_rgb(0xF0, 0xEE, 0xE8);
pub const RED: Color32 = Color32::from_rgb(0xD8, 0x12, 0x1B);
pub const RED_HOT: Color32 = Color32::from_rgb(0xF2, 0x2A, 0x32);
/// Red that stays readable as small text on black.
pub const RED_INK: Color32 = Color32::from_rgb(0xFF, 0x6B, 0x6B);

/// Black glass over the scene.
pub fn glass(strength: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(7, 8, 9, (strength * 255.0) as u8)
}

pub fn sign(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("sign".into()))
}
pub fn label(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("label".into()))
}
pub fn text(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn apply(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::empty();
    for (name, bytes) in [
        ("sign", include_bytes!("../../assets/fonts/BigShouldersDisplay-ExtraBold.ttf").as_slice()),
        ("label", include_bytes!("../../assets/fonts/BarlowCondensed-SemiBold.ttf").as_slice()),
        ("text", include_bytes!("../../assets/fonts/Barlow-Regular.ttf").as_slice()),
        ("bold", include_bytes!("../../assets/fonts/Barlow-SemiBold.ttf").as_slice()),
    ] {
        fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
    }
    let mut fallback = Vec::new();
    // Names can be in any script, so borrow whatever the system has.
    for (name, path) in [
        ("sys-ui", "C:\\Windows\\Fonts\\segoeui.ttf"),
        ("sys-symbols", "C:\\Windows\\Fonts\\seguisym.ttf"),
        ("sys-ja", "C:\\Windows\\Fonts\\YuGothR.ttc"),
        ("sys-ko", "C:\\Windows\\Fonts\\malgun.ttf"),
        ("sys-zh", "C:\\Windows\\Fonts\\msyh.ttc"),
    ] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(name.to_owned(), Arc::new(FontData::from_owned(bytes)));
            fallback.push(name.to_owned());
        }
    }
    for (family, first) in [
        (FontFamily::Proportional, "text"),
        (FontFamily::Monospace, "text"),
        (FontFamily::Name("sign".into()), "sign"),
        (FontFamily::Name("label".into()), "label"),
        (FontFamily::Name("bold".into()), "bold"),
    ] {
        let mut list = vec![first.to_owned(), "text".to_owned()];
        list.dedup();
        list.extend(fallback.iter().cloned());
        fonts.families.insert(family, list);
    }
    ctx.set_fonts(fonts);

    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        for kind in [TextStyle::Body, TextStyle::Button, TextStyle::Monospace] {
            style.text_styles.insert(kind, text(16.0));
        }
        style.text_styles.insert(TextStyle::Small, text(13.5));
        style.text_styles.insert(TextStyle::Heading, sign(30.0));
        style.spacing.item_spacing = vec2(10.0, 8.0);
        style.spacing.button_padding = vec2(12.0, 7.0);
        style.spacing.scroll = egui::style::ScrollStyle::thin();
        style.interaction.selectable_labels = false;

        let v = &mut style.visuals;
        v.override_text_color = None;
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = STEEL;
        v.window_stroke = Stroke::new(1.0, EDGE);
        v.window_corner_radius = CornerRadius::ZERO;
        v.menu_corner_radius = CornerRadius::ZERO;
        v.extreme_bg_color = BLACK;
        v.text_edit_bg_color = Some(BLACK);
        v.selection.bg_fill = RED;
        v.selection.stroke = Stroke::new(1.0, BONE);
        v.hyperlink_color = BONE;
        v.window_shadow = egui::Shadow::NONE;
        v.popup_shadow = egui::Shadow::NONE;
        v.text_cursor.stroke = Stroke::new(2.0, RED_HOT);
        for (w, fill, edge) in [
            (&mut v.widgets.noninteractive, STEEL, EDGE),
            (&mut v.widgets.inactive, PLATE, EDGE),
            (&mut v.widgets.hovered, PLATE, ASH),
            (&mut v.widgets.active, PLATE, BONE),
            (&mut v.widgets.open, PLATE, BONE),
        ] {
            w.corner_radius = CornerRadius::ZERO;
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::new(1.0, edge);
            w.fg_stroke = Stroke::new(1.0, BONE);
            w.expansion = 0.0;
        }
    });
}
