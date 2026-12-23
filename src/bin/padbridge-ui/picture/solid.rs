//! Draws the controller as a real body, with the graphics card. Nothing of it stays in memory
//! while it is not on the window.

use super::form::{Form, Moves, Paint};
use super::Look;
use eframe::egui::{Color32, PaintCallback, PaintCallbackInfo, Painter, Rect};
use eframe::egui_glow::{CallbackFn, ShaderVersion};
use eframe::glow::{self, HasContext};
use padbridge::report::{Button, Model};
use padbridge::tilt::Turn;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

const MIDDLE: [f32; 3] = [320.0, 192.0, -14.0];
/// How far away the eye is.
const EYE: f32 = 1500.0;
/// How far above the controller the eye is, as an angle: the player looks down on it.
const ABOVE: f32 = 62.0;
/// Where the shadow falls.
const GROUND: f32 = -190.0;

/// This computer cannot do it.
static FAILED: AtomicBool = AtomicBool::new(false);
static SEEN: AtomicBool = AtomicBool::new(false);
static GPU: Mutex<Option<Gpu>> = Mutex::new(None);

type Matrix = [f32; 9];
const STILL: Matrix = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

/// One part as it is now.
struct Piece {
    from: i32,
    count: i32,
    color: [f32; 3],
    /// 1 is lit from inside.
    glow: f32,
    own: Matrix,
    around: [f32; 3],
    shift: [f32; 3],
}

/// Draws the controller into the middle of `rect`; it is `scale` as big as the flat picture.
/// Returns false if this computer cannot do that.
pub fn draw(p: &Painter, rect: Rect, scale: f32, turn: Turn, look: &Look) -> bool {
    if FAILED.load(Ordering::Relaxed) {
        return false;
    }
    SEEN.store(true, Ordering::Relaxed);
    let form = form(look.model);
    let pieces = pieces(&form, look);
    let model = look.model;
    let callback = CallbackFn::new(move |info, painter| {
        let mut gpu = GPU.lock().unwrap_or_else(PoisonError::into_inner);
        let gl = painter.gl();
        // SAFETY: the context is current while egui draws, and all names are from it.
        let done = unsafe {
            if gpu.as_ref().is_some_and(|g| g.model != model) {
                gpu.take().into_iter().for_each(|old| old.delete(gl));
            }
            let ready = match gpu.take() {
                Some(ready) => Ok(ready),
                None => Gpu::new(gl, model, &form),
            };
            ready.and_then(|ready| gpu.insert(ready).draw(gl, &info, painter.intermediate_fbo(), scale, turn, &pieces))
        };
        if done.is_err() {
            FAILED.store(true, Ordering::Relaxed);
        }
    });
    p.add(PaintCallback { rect, callback: Arc::new(callback) });
    true
}

/// Gives everything back once the controller is no longer shown. For every picture of the window.
pub fn tidy(gl: &glow::Context) {
    if !SEEN.swap(false, Ordering::Relaxed) {
        let old = GPU.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(old) = old {
            *FORM.lock().unwrap_or_else(PoisonError::into_inner) = None;
            // SAFETY: eframe makes the context current before it updates the window.
            unsafe { old.delete(gl) };
        }
    }
}

static FORM: Mutex<Option<(Model, Arc<Form>)>> = Mutex::new(None);

fn form(model: Model) -> Arc<Form> {
    let mut known = FORM.lock().unwrap_or_else(PoisonError::into_inner);
    match &*known {
        Some((of, form)) if *of == model => Arc::clone(form),
        _ => {
            let form = Arc::new(Form::new(model));
            *known = Some((model, Arc::clone(&form)));
            form
        }
    }
}

fn pieces(form: &Form, look: &Look) -> Vec<Piece> {
    let input = look.input;
    let far = |b: Button| -> f32 {
        let Some(s) = input else { return 0.0 };
        match b {
            Button::L2 => f32::from(s.l2) / 255.0,
            Button::R2 => f32::from(s.r2) / 255.0,
            _ => f32::from(u8::from(s.buttons.contains(b))),
        }
    };
    let rgb = |c: Color32| [c.r(), c.g(), c.b()].map(|v| f32::from(v) / 255.0);
    let light = rgb(look.light);
    let mut all = Vec::with_capacity(form.parts.len());
    for part in &form.parts {
        let (color, glow) = match part.paint {
            Paint::Plain(color) => (rgb(color), 0.0),
            Paint::Light => (light, 1.0),
            Paint::Button(b, color) => {
                let (far, color) = (far(b), rgb(color));
                ([0, 1, 2].map(|i| color[i] + (light[i] - color[i]) * far), far * 0.75)
            }
        };
        let (mut own, mut around, mut shift) = (STILL, [0.0; 3], [0.0; 3]);
        match part.moves {
            Moves::No => {}
            Moves::Press(b @ (Button::L2 | Button::R2)) => shift = [0.0, far(b) * 12.0, far(b) * -5.0],
            Moves::Press(b @ (Button::L1 | Button::R1)) => shift[1] = far(b) * 4.0,
            Moves::Press(b) => shift[2] = far(b) * -4.0,
            Moves::Lean(b, at) => {
                let Some(s) = input else { continue };
                let (x, y) = if b == Button::L3 { (s.left_x, s.left_y) } else { (s.right_x, s.right_y) };
                let [x, y] = [x, y].map(|v| ((f32::from(v) - 128.0) / 127.0).clamp(-1.0, 1.0) * 0.36);
                own = lean(x, y);
                around = at;
                shift[2] = far(b) * -4.0;
            }
            Moves::Finger(i) => {
                let Some(finger) = input.and_then(|s| s.touch).and_then(|t| t[i]) else { continue };
                shift = [238.0 + f32::from(finger.x) / 1920.0 * 164.0, 94.0 + f32::from(finger.y) / 1080.0 * 68.0, 0.0];
            }
        }
        all.push(Piece { from: part.from as i32, count: part.count as i32, color, glow, own, around, shift });
    }
    all
}

/// Turns what points out of the face to the right and towards the player, by angles.
fn lean(x: f32, y: f32) -> Matrix {
    let ((sx, cx), (sy, cy)) = (x.sin_cos(), y.sin_cos());
    // First towards the player, then to the right; columns after each other.
    [cx, 0.0, -sx, -sx * sy, cy, -cx * sy, sx * cy, sy, cx * cy]
}

/// From the controller to the eye: to the right, up and closer, in columns.
fn seen(turn: Turn) -> Matrix {
    let (sin, cos) = ABOVE.to_radians().sin_cos();
    let [right, face, near] = turn;
    let column = |v: [f32; 3]| [v[0], v[1] * cos - v[2] * sin, v[1] * sin + v[2] * cos];
    let mut all = [0.0; 9];
    for (i, v) in [right, near, face].into_iter().enumerate() {
        all[i * 3..i * 3 + 3].copy_from_slice(&column(v));
    }
    all
}

const CORNERS: &str = "
in vec3 place; in vec3 facing;
uniform mat3 turn, own; uniform vec3 around, shift, middle; uniform vec4 frame; uniform float eye;
out vec3 normal; out vec3 at; out vec2 flat_at;
void main() {
    vec3 e = turn * (own * (place - around) + around + shift - middle);
    normal = turn * own * facing;
    at = e; flat_at = facing.xy;
    float w = 1.0 - e.z / eye;
    float near = 1.0 - 600.0 / eye, far = 1.0 + 600.0 / eye;
    float b = 2.0 / (1.0 / far - 1.0 / near), a = 1.0 - b / far;
    gl_Position = vec4(e.x * frame.x + frame.z * w, e.y * frame.y + frame.w * w, a * w + b, w);
}";

const COLORS: &str = "
in vec3 normal; in vec3 at; in vec2 flat_at; out vec4 result;
uniform vec3 color; uniform float glow, eye, shadow;
void main() {
    if (shadow > 0.0) {
        float r = clamp(length(flat_at), 0.0, 1.0);
        float dark = shadow * (1.0 - smoothstep(0.0, 1.0, r));
        result = vec4(vec3(1.0 - dark), 1.0);
        return;
    }
    vec3 n = normalize(normal), view = normalize(vec3(0.0, 0.0, eye) - at);
    vec3 own = pow(color, vec3(2.2));
    vec3 key = normalize(vec3(-0.45, 0.75, 0.75)), fill = normalize(vec3(0.8, 0.1, 0.5));
    float light = 0.30 + 0.18 * n.y + 0.85 * max(dot(n, key), 0.0) + 0.22 * max(dot(n, fill), 0.0);
    float wide = pow(max(dot(n, normalize(key + view)), 0.0), 9.0), small = pow(max(dot(n, normalize(key + view)), 0.0), 60.0);
    float rim = pow(1.0 - max(dot(n, view), 0.0), 3.0) * (0.5 + 0.5 * n.y);
    vec3 lit = own * light + vec3(0.045 * wide + 0.07 * small + 0.10 * rim);
    lit = mix(lit, own * (0.85 + 0.15 * light) + 0.05 * small, glow);
    result = vec4(pow(clamp(lit, 0.0, 1.0), vec3(1.0 / 2.2)), 1.0);
}";

const UNIFORMS: [&str; 10] = ["turn", "own", "around", "shift", "middle", "frame", "eye", "color", "glow", "shadow"];

struct Gpu {
    model: Model,
    program: glow::Program,
    places: [Option<glow::UniformLocation>; UNIFORMS.len()],
    vao: glow::VertexArray,
    buffers: [glow::Buffer; 2],
    ground: i32,
    canvas: Option<Canvas>,
}

/// Where it is drawn first, with smooth edges, and then without them.
struct Canvas {
    size: (i32, i32),
    frames: [glow::Framebuffer; 2],
    layers: [glow::Renderbuffer; 3],
}

fn bytes<T: Copy, const N: usize>(all: impl Iterator<Item = T>, to: fn(T) -> [u8; N]) -> Vec<u8> {
    all.flat_map(to).collect()
}

impl Gpu {
    unsafe fn new(gl: &glow::Context, model: Model, form: &Form) -> Result<Gpu, String> {
        let version = ShaderVersion::get(gl);
        if !version.is_new_shader_interface() {
            return Err("too old".into());
        }
        let head = format!("{}\n{}", version.version_declaration(), if version.is_embedded() { "precision highp float;" } else { "" });
        let program = gl.create_program()?;
        for (kind, source) in [(glow::VERTEX_SHADER, CORNERS), (glow::FRAGMENT_SHADER, COLORS)] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, &format!("{head}\n{source}"));
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            gl.delete_shader(shader);
        }
        gl.bind_attrib_location(program, 0, "place");
        gl.bind_attrib_location(program, 1, "facing");
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        let (mut corners, mut order) = (form.corners.clone(), form.order.clone());
        // The shadow: how far from its middle is in the place of where it faces to.
        let first = corners.len() as u32;
        for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            corners.push([MIDDLE[0] + x * 330.0, MIDDLE[1] + y * 205.0, GROUND, x, y, 0.0]);
        }
        let ground = order.len() as i32;
        order.extend([0, 1, 2, 0, 2, 3].map(|i| first + i));
        let vao = gl.create_vertex_array()?;
        gl.bind_vertex_array(Some(vao));
        let buffers = [gl.create_buffer()?, gl.create_buffer()?];
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(buffers[0]));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes(corners.into_iter().flatten(), f32::to_ne_bytes), glow::STATIC_DRAW);
        gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(buffers[1]));
        gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, &bytes(order.into_iter(), u32::to_ne_bytes), glow::STATIC_DRAW);
        for i in 0..2 {
            gl.enable_vertex_attrib_array(i);
            gl.vertex_attrib_pointer_f32(i, 3, glow::FLOAT, false, 24, 12 * i as i32);
        }
        let places = UNIFORMS.map(|name| gl.get_uniform_location(program, name));
        Ok(Gpu { model, program, places, vao, buffers, ground, canvas: None })
    }

    unsafe fn draw(&mut self, gl: &glow::Context, info: &PaintCallbackInfo, window: Option<glow::Framebuffer>, scale: f32, turn: Turn, pieces: &[Piece]) -> Result<(), String> {
        let to = info.viewport_in_pixels();
        let size = (to.width_px, to.height_px);
        if size.0 <= 0 || size.1 <= 0 {
            return Ok(());
        }
        if self.canvas.as_ref().map(|c| c.size) != Some(size) {
            self.canvas.take().into_iter().for_each(|old| old.delete(gl));
            self.canvas = Some(match Canvas::new(gl, size) {
                Ok(canvas) => canvas,
                Err(e) => {
                    gl.bind_framebuffer(glow::FRAMEBUFFER, window);
                    return Err(e);
                }
            });
        }
        let Some(canvas) = &self.canvas else { return Ok(()) };
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(canvas.frames[0]));
        gl.viewport(0, 0, size.0, size.1);
        gl.disable(glow::SCISSOR_TEST);
        gl.disable(glow::BLEND);
        gl.enable(glow::DEPTH_TEST);
        gl.depth_func(glow::LEQUAL);
        gl.depth_mask(true);
        gl.clear_color(1.0, 1.0, 1.0, 1.0);
        gl.clear_depth_f32(1.0);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);

        gl.use_program(Some(self.program));
        gl.bind_vertex_array(Some(self.vao));
        let place = |name: &str| UNIFORMS.iter().position(|n| *n == name).and_then(|i| self.places[i].as_ref());
        let vector = |name: &str, v: [f32; 3]| gl.uniform_3_f32(place(name), v[0], v[1], v[2]);
        let matrix = |name: &str, m: &Matrix| gl.uniform_matrix_3_f32_slice(place(name), false, m);
        let points = info.pixels_per_point * scale * 2.0;
        gl.uniform_4_f32(place("frame"), points / size.0 as f32, points / size.1 as f32, 0.0, 0.0);
        gl.uniform_1_f32(place("eye"), EYE);
        vector("middle", MIDDLE);

        // The shadow stays on the ground.
        matrix("turn", &seen([[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]));
        matrix("own", &STILL);
        vector("around", [0.0; 3]);
        vector("shift", [0.0; 3]);
        gl.uniform_1_f32(place("shadow"), 0.20);
        gl.depth_mask(false);
        gl.draw_elements(glow::TRIANGLES, 6, glow::UNSIGNED_INT, self.ground * 4);
        gl.depth_mask(true);

        gl.uniform_1_f32(place("shadow"), 0.0);
        matrix("turn", &seen(turn));
        for piece in pieces {
            matrix("own", &piece.own);
            vector("around", piece.around);
            vector("shift", piece.shift);
            vector("color", piece.color);
            gl.uniform_1_f32(place("glow"), piece.glow);
            gl.draw_elements(glow::TRIANGLES, piece.count, glow::UNSIGNED_INT, piece.from * 4);
        }

        // All samples become one, and then it goes to the window.
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(canvas.frames[0]));
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(canvas.frames[1]));
        gl.blit_framebuffer(0, 0, size.0, size.1, 0, 0, size.0, size.1, glow::COLOR_BUFFER_BIT, glow::NEAREST);
        gl.enable(glow::SCISSOR_TEST);
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(canvas.frames[1]));
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, window);
        let (x, y) = (to.left_px, to.from_bottom_px);
        gl.blit_framebuffer(0, 0, size.0, size.1, x, y, x + size.0, y + size.1, glow::COLOR_BUFFER_BIT, glow::NEAREST);
        gl.bind_framebuffer(glow::FRAMEBUFFER, window);
        gl.disable(glow::DEPTH_TEST);
        Ok(())
    }

    unsafe fn delete(self, gl: &glow::Context) {
        self.canvas.into_iter().for_each(|c| c.delete(gl));
        self.buffers.into_iter().for_each(|b| gl.delete_buffer(b));
        gl.delete_vertex_array(self.vao);
        gl.delete_program(self.program);
    }
}

impl Canvas {
    unsafe fn new(gl: &glow::Context, size: (i32, i32)) -> Result<Canvas, String> {
        let samples = gl.get_parameter_i32(glow::MAX_SAMPLES).clamp(0, 8);
        let frames = [gl.create_framebuffer()?, gl.create_framebuffer()?];
        let layers = [gl.create_renderbuffer()?, gl.create_renderbuffer()?, gl.create_renderbuffer()?];
        let plan = [
            (0, samples, glow::RGBA8, glow::COLOR_ATTACHMENT0),
            (0, samples, glow::DEPTH_COMPONENT24, glow::DEPTH_ATTACHMENT),
            (1, 0, glow::RGBA8, glow::COLOR_ATTACHMENT0),
        ];
        for ((frame, samples, format, part), layer) in plan.into_iter().zip(layers) {
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(layer));
            gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples, format, size.0, size.1);
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(frames[frame]));
            gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, part, glow::RENDERBUFFER, Some(layer));
        }
        gl.bind_renderbuffer(glow::RENDERBUFFER, None);
        let canvas = Canvas { size, frames, layers };
        for frame in frames {
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(frame));
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                canvas.delete(gl);
                return Err("no canvas".into());
            }
        }
        Ok(canvas)
    }

    unsafe fn delete(self, gl: &glow::Context) {
        self.frames.into_iter().for_each(|f| gl.delete_framebuffer(f));
        self.layers.into_iter().for_each(|l| gl.delete_renderbuffer(l));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turned(m: Matrix, v: [f32; 3]) -> [f32; 3] {
        [0, 1, 2].map(|i| m[i] * v[0] + m[3 + i] * v[1] + m[6 + i] * v[2])
    }

    #[test]
    fn it_moves_like_the_hand() {
        let edge = |moves: &[(usize, f32)], v| turned(seen(padbridge::tilt::sample(moves).0.turn()), v);
        let (far, right, face) = ([0.0, -100.0, 0.0], [100.0, 0.0, 0.0], [0.0, 0.0, 100.0]);
        assert!(edge(&[], far)[1] > 80.0 && edge(&[], right)[0] > 99.0 && edge(&[], face)[2] > 80.0);
        assert!(edge(&[(0, 40.0)], far)[2] > edge(&[], far)[2] + 40.0, "tilted up, the far edge comes closer");
        assert!(edge(&[(0, -40.0)], face)[2] < 45.0, "tilted down, the face turns away");
        assert!(edge(&[(2, 40.0)], right)[2] > 50.0, "tilted left, the right side comes up");
        assert!(edge(&[(2, -40.0)], right)[2] < -50.0);
        assert!(edge(&[(1, 40.0)], right)[1] > 50.0, "turned left, the right side goes away");
    }

    #[test]
    fn sticks_lean_where_they_are_pushed() {
        let top = [0.0, 0.0, 10.0];
        assert!(turned(lean(0.3, 0.0), top)[0] > 2.0);
        assert!(turned(lean(0.0, 0.3), top)[1] > 2.0);
        assert!(turned(lean(-0.3, -0.3), top)[..2].iter().all(|v| *v < -2.0));
    }
}
