//! Drives the scene shader: which room is behind the doors, and how far the
//! doors stand open.

use std::sync::{Arc, OnceLock};

use eframe::egui::{Color32, PaintCallback, Painter, Rect, Shape, TextureHandle, Vec2, lerp, pos2};
use eframe::egui_glow::{self, CallbackFn, ShaderVersion};
use eframe::glow::{self, HasContext as _};

use super::theme::*;

#[derive(Clone, PartialEq, Debug, Default)]
pub enum Room {
    #[default]
    Empty,
    Game(String),
    Office,
}

/// What a game can have behind its page. The place in the list is the number
/// the shader knows it by.
pub const BACKDROPS: [(&str, &str); 10] = [
    ("cover", "Cover image"),
    ("rain", "Cover in the rain"),
    ("camera", "Security camera"),
    ("corridor", "Corridor"),
    ("flooded", "Flooded corridor"),
    ("servers", "Server room"),
    ("reactor", "Reactor"),
    ("forest", "Night forest"),
    ("embers", "Embers"),
    ("space", "Deep space"),
];

/// A name from a newer Stratos falls back to the cover.
pub fn backdrop(name: &str) -> usize {
    BACKDROPS.iter().position(|(key, _)| *key == name).unwrap_or(0)
}

#[derive(Default)]
pub struct Chamber {
    /// What is behind the doors right now. It only changes while they are shut.
    pub shown: Room,
    /// 0 = as open as the room allows, 1 = shut.
    shut: f32,
    closing: bool,
    open: f32,
    alarm: f32,
    office: f32,
    shake: f32,
    pub zoom: f32,
    mouse: Vec2,
    pub time: f64,
}

fn ease(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

impl Chamber {
    pub fn arrive(&mut self, room: Room, open: f32) {
        self.shown = room;
        self.open = open;
        self.shut = 1.0;
    }

    /// `open`: 0 stands ajar, 1 is wide open.
    pub fn step(&mut self, target: &Room, open: f32, alarm: bool, still: bool, dt: f32, mouse: Vec2) {
        let office = f32::from(u8::from(*target == Room::Office));
        if still {
            self.shown = target.clone();
            (self.shut, self.open, self.shake, self.office) = (0.0, open, 0.0, office);
            self.alarm = if alarm { 0.5 } else { 0.0 };
            self.mouse = Vec2::ZERO;
            return;
        }
        self.time += f64::from(dt);
        let toward = |from: f32, to: f32, rate: f32| from + (to - from) * (1.0 - (-rate * dt).exp());
        if self.shown != *target {
            self.closing = true;
        }
        if self.closing {
            self.shut += dt / 0.20;
            if self.shut >= 1.0 {
                self.shut = 1.0;
                self.closing = false;
                self.shake = 1.0;
                self.shown = target.clone();
                self.open = open;
            }
        } else {
            self.shut = (self.shut - dt / 0.75).max(0.0);
            self.open = toward(self.open, open, 3.2);
        }
        self.office = toward(self.office, office, 6.0);
        self.shake = toward(self.shake, 0.0, 14.0);
        self.alarm = toward(self.alarm, f32::from(u8::from(alarm)), 4.0);
        self.mouse += (mouse - self.mouse) * (1.0 - (-5.0 * dt).exp());
    }

    /// Where the two doors end, in points.
    fn edges(&self, width: f32) -> (f32, f32) {
        let seam = width * 0.62;
        let (ajar_left, ajar_right) =
            if self.shown == Room::Office { (-140.0, width + 140.0) } else { (width * 0.47, width * 0.94) };
        let open = ease(self.open);
        let left = lerp(ajar_left..=-140.0, open);
        let right = lerp(ajar_right..=width + 140.0, open);
        let shut = if self.closing { self.shut * self.shut } else { ease(self.shut) };
        (lerp(left..=seam, shut), lerp(right..=seam, shut))
    }

    pub fn paint(
        &self,
        painter: &Painter,
        rect: Rect,
        backdrop: usize,
        cover: Option<&TextureHandle>,
        progress: Option<f32>,
    ) {
        let (left, right) = self.edges(rect.width());
        let seed = match &self.shown {
            Room::Game(id) => id.bytes().fold(3u32, |h, b| h.wrapping_mul(31).wrapping_add(b.into())) % 97,
            _ => 5,
        };
        let cover = cover.map(|c| (c.id(), c.size_vec2()));
        let time = (self.time % 3600.0) as f32;
        let this = (self.mouse, self.alarm, self.zoom, self.shake, self.office);
        let callback = CallbackFn::new(move |info, painter| {
            let gl = painter.gl();
            let Some(programs) = programs(gl) else { return };
            let ((mouse, alarm, zoom, shake, office), program) = (this, programs.scene);
            let texture = cover.and_then(|(id, size)| painter.texture(id).map(|t| (t, size)));
            programs.draw(gl, program, &info, |set| {
                set("u_time", &[time]);
                set("u_mouse", &[mouse.x, mouse.y]);
                set("u_left", &[left]);
                set("u_right", &[right]);
                set("u_progress", &[progress.unwrap_or(-1.0)]);
                set("u_alarm", &[alarm]);
                set("u_zoom", &[zoom]);
                set("u_shake", &[shake]);
                set("u_seed", &[seed as f32]);
                set("u_office", &[office]);
                set("u_room", &[backdrop as f32]);
                set("u_sample", &[0.0]);
                set_cover(gl, set, texture);
            });
        });
        // Shows through only where the graphics driver cannot run the scene.
        painter.rect_filled(rect, 0.0, STEEL);
        painter.add(PaintCallback { rect, callback: Arc::new(callback) });
    }

    /// A small moving picture of one background.
    pub fn paint_sample(&self, painter: &Painter, rect: Rect, backdrop: usize, cover: Option<&TextureHandle>) {
        // Far enough in for the slow things to have started.
        let time = (self.time % 3600.0) as f32 + 4.0;
        let cover = cover.map(|c| (c.id(), c.size_vec2()));
        let callback = CallbackFn::new(move |info, painter| {
            let gl = painter.gl();
            let Some(programs) = programs(gl) else { return };
            let texture = cover.and_then(|(id, size)| painter.texture(id).map(|t| (t, size)));
            programs.draw(gl, programs.scene, &info, |set| {
                set("u_time", &[time]);
                set("u_mouse", &[0.0, 0.0]);
                for name in ["u_alarm", "u_zoom", "u_shake", "u_office"] {
                    set(name, &[0.0]);
                }
                set("u_seed", &[5.0]);
                set("u_room", &[backdrop as f32]);
                set("u_sample", &[1.0]);
                set_cover(gl, set, texture);
            });
        });
        painter.add(PaintCallback { rect, callback: Arc::new(callback) });
    }

    pub fn paint_screen(&self, painter: &Painter, rect: Rect) {
        let (time, glitch) = ((self.time % 3600.0) as f32, self.shake.max(self.zoom * 0.6));
        let callback = CallbackFn::new(move |info, painter| {
            let gl = painter.gl();
            let Some(programs) = programs(gl) else { return };
            programs.draw(gl, programs.screen, &info, |set| {
                set("u_time", &[time]);
                set("u_glitch", &[glitch]);
            });
        });
        painter.add(PaintCallback { rect, callback: Arc::new(callback) });
    }
}

fn set_cover(gl: &glow::Context, set: &dyn Fn(&str, &[f32]), texture: Option<(glow::Texture, Vec2)>) {
    let size = texture.map_or(Vec2::ZERO, |t| t.1);
    set("u_cover_size", &[size.x, size.y]);
    if let Some((texture, _)) = texture {
        unsafe {
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        }
    }
}

struct Programs {
    scene: glow::Program,
    screen: glow::Program,
    vertices: glow::VertexArray,
}

fn programs(gl: &glow::Context) -> Option<&'static Programs> {
    static CELL: OnceLock<Option<Programs>> = OnceLock::new();
    CELL.get_or_init(|| {
        let scene = compile(gl, include_str!("scene.glsl"));
        let screen = compile(gl, include_str!("screen.glsl"));
        match (scene, screen, unsafe { gl.create_vertex_array() }) {
            (Ok(scene), Ok(screen), Ok(vertices)) => Some(Programs { scene, screen, vertices }),
            (scene, screen, _) => {
                eprintln!("scene unavailable: {:?} {:?}", scene.err(), screen.err());
                None
            }
        }
    })
    .as_ref()
}

fn compile(gl: &glow::Context, fragment: &str) -> Result<glow::Program, String> {
    let version = ShaderVersion::get(gl);
    if !version.is_new_shader_interface() {
        return Err("OpenGL is too old".into());
    }
    let head = version.version_declaration();
    // One triangle that covers the window. No buffers needed.
    let vertex = "void main() { vec2 p = vec2(float((gl_VertexID << 1) & 2), float(gl_VertexID & 2)); gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0); }";
    unsafe {
        let program = gl.create_program()?;
        for (kind, source) in [(glow::VERTEX_SHADER, vertex), (glow::FRAGMENT_SHADER, fragment)] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(
                shader,
                &format!("{head}\n{}\n{source}", if version.is_embedded() { "precision highp float;" } else { "" }),
            );
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            gl.delete_shader(shader);
        }
        gl.link_program(program);
        if gl.get_program_link_status(program) { Ok(program) } else { Err(gl.get_program_info_log(program)) }
    }
}

impl Programs {
    fn draw(
        &self,
        gl: &glow::Context,
        program: glow::Program,
        info: &eframe::egui::PaintCallbackInfo,
        fill: impl FnOnce(&dyn Fn(&str, &[f32])),
    ) {
        let view = info.viewport_in_pixels();
        unsafe {
            gl.use_program(Some(program));
            let set = |name: &str, value: &[f32]| {
                let at = gl.get_uniform_location(program, name);
                match value {
                    [a] => gl.uniform_1_f32(at.as_ref(), *a),
                    [a, b] => gl.uniform_2_f32(at.as_ref(), *a, *b),
                    _ => {}
                }
            };
            set("u_origin", &[view.left_px as f32, view.from_bottom_px as f32]);
            set("u_size", &[info.viewport.width(), info.viewport.height()]);
            set("u_scale", &[info.pixels_per_point]);
            fill(&set);
            gl.bind_vertex_array(Some(self.vertices));
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            gl.bind_vertex_array(None);
        }
        egui_glow::check_for_gl_error!(gl, "scene");
    }
}

/// The Stratos mark: two door halves with an S of light between them.
pub fn mark(painter: &Painter, rect: Rect, light: f32) {
    let at = |x: f32, y: f32| pos2(rect.left() + rect.width() * x, rect.top() + rect.height() * y);
    painter.add(Shape::convex_polygon(super::chamfer(rect, rect.width() * 0.2), BONE, eframe::egui::Stroke::NONE));
    let red = RED.lerp_to_gamma(Color32::from_rgb(0x50, 0x08, 0x0C), 1.0 - light);
    let width = rect.width() * 0.15;
    painter.add(Shape::line(
        vec![
            at(0.74, 0.0),
            at(0.74, 0.20),
            at(0.30, 0.38),
            at(0.30, 0.46),
            at(0.70, 0.56),
            at(0.70, 0.64),
            at(0.26, 0.82),
            at(0.26, 1.0),
        ],
        eframe::egui::Stroke::new(width, red),
    ));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_background_has_its_own_number_in_the_shader() {
        let shader = include_str!("scene.glsl");
        for (index, (key, _)) in BACKDROPS.iter().enumerate() {
            assert_eq!(backdrop(key), index);
            // The corridor is what is left when nothing else fits.
            assert!(*key == "corridor" || shader.contains(&format!("room == {index}")), "{key}");
        }
        assert_eq!(backdrop(""), 0);
        assert_eq!(backdrop("from-the-future"), 0);
    }
}
