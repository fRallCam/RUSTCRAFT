use std::error::Error;

use glow::HasContext;

use crate::inventory::{BLOCK_ICONS, decode_block_icon};
use crate::renderer::compile_shader;

// ---- In-window HUD text rendering: a built-in 5x7 bitmap font; draw text last, on top of the scene ----

const HUD_VERTEX_SHADER_SRC: &str = r#"#version 330 core
layout (location = 0) in vec2 a_pos;
layout (location = 1) in vec2 a_uv;
layout (location = 2) in vec4 a_color;

uniform vec2 u_offset;

out vec2 v_uv;
out vec4 v_color;

void main() {
    gl_Position = vec4(a_pos + u_offset, 0.0, 1.0);
    v_uv = a_uv;
    v_color = a_color;
}
"#;

const HUD_FRAGMENT_SHADER_SRC: &str = r#"#version 330 core
in vec2 v_uv;
in vec4 v_color;

uniform sampler2D u_font;

out vec4 frag_color;

void main() {
    vec4 texel = texture(u_font, v_uv);
    if (texel.a < 0.08) {
        discard;
    }
    frag_color = v_color * texel;
}
"#;

/// Character set of the HUD font, in the same order as HUD_FONT.
const HUD_FONT_CHARS: &str = " ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.:/-%()";

/// 5x7 bitmap font: each glyph is 7 rows of 5 characters, '#' is a lit pixel, rows split by '/'.
const HUD_FONT: [&str; 44] = [
    "...../...../...../...../...../...../.....",
    ".###./#...#/#...#/#####/#...#/#...#/#...#",
    "####./#...#/#...#/####./#...#/#...#/####.",
    ".###./#...#/#..../#..../#..../#...#/.###.",
    "####./#...#/#...#/#...#/#...#/#...#/####.",
    "#####/#..../#..../####./#..../#..../#####",
    "#####/#..../#..../####./#..../#..../#....",
    ".###./#...#/#..../#.###/#...#/#...#/.###.",
    "#...#/#...#/#...#/#####/#...#/#...#/#...#",
    ".###./..#../..#../..#../..#../..#../.###.",
    "..###/...#./...#./...#./...#./#..#./.##..",
    "#...#/#..#./#.#../##.../#.#../#..#./#...#",
    "#..../#..../#..../#..../#..../#..../#####",
    "#...#/##.##/#.#.#/#.#.#/#...#/#...#/#...#",
    "#...#/##..#/#.#.#/#..##/#...#/#...#/#...#",
    ".###./#...#/#...#/#...#/#...#/#...#/.###.",
    "####./#...#/#...#/####./#..../#..../#....",
    ".###./#...#/#...#/#...#/#.#.#/#..#./.##.#",
    "####./#...#/#...#/####./#.#../#..#./#...#",
    ".####/#..../#..../.###./....#/....#/####.",
    "#####/..#../..#../..#../..#../..#../..#..",
    "#...#/#...#/#...#/#...#/#...#/#...#/.###.",
    "#...#/#...#/#...#/#...#/#...#/.#.#./..#..",
    "#...#/#...#/#...#/#.#.#/#.#.#/##.##/#...#",
    "#...#/#...#/.#.#./..#../.#.#./#...#/#...#",
    "#...#/#...#/.#.#./..#../..#../..#../..#..",
    "#####/....#/...#./..#../.#.../#..../#####",
    ".###./#...#/#..##/#.#.#/##..#/#...#/.###.",
    "..#../.##../..#../..#../..#../..#../.###.",
    ".###./#...#/....#/...#./..#../.#.../#####",
    "####./....#/....#/.###./....#/....#/####.",
    "...#./..##./.#.#./#..#./#####/...#./...#.",
    "#####/#..../####./....#/....#/#...#/.###.",
    ".###./#..../#..../####./#...#/#...#/.###.",
    "#####/....#/...#./..#../.#.../.#.../.#...",
    ".###./#...#/#...#/.###./#...#/#...#/.###.",
    ".###./#...#/#...#/.####/....#/....#/.###.",
    "...../...../...../...../...../.##../.##..",
    "...../.##../.##../...../.##../.##../.....",
    "....#/....#/...#./..#../.#.../#..../#....",
    "...../...../...../#####/...../...../.....",
    "##..#/##.#./...#./..#../.#.../#.##./#.##.",
    "...#./..#../.#.../.#.../.#.../..#../...#.",
    ".#.../..#../...#./...#./...#./..#../.#...",
];

const HUD_GLYPH_W: usize = 5;
const HUD_GLYPH_H: usize = 7;
const HUD_CELL_W: usize = 6;
const HUD_CELL_H: usize = 8;
const HUD_ATLAS_COLS: usize = 8;
const HUD_ATLAS_ROWS: usize = 6;
const HUD_ATLAS_W: usize = 128;
const HUD_ATLAS_H: usize = 96;

/// Embedded block icons are 16x16 cells packed into the bottom part of the HUD atlas.
const HUD_ICON_SIZE: usize = 16;
const HUD_ICON_COLS: usize = 8;
const HUD_ICON_Y: usize = HUD_ATLAS_ROWS * HUD_CELL_H;

/// An all-white cell in the atlas (index 44; the character table only uses the first 44) serves solid GUI rectangles as the "white pixel".
const HUD_WHITE_CELL: usize = 44;

/// In-window HUD: one bitmap font atlas + one dynamic vertex buffer; text quads are rebuilt every frame.
pub(crate) struct Hud {
    pub(crate) program: glow::Program,
    pub(crate) vao: glow::VertexArray,
    pub(crate) vbo: glow::Buffer,
    pub(crate) texture: glow::Texture,
    pub(crate) u_offset: Option<glow::UniformLocation>,
    pub(crate) u_font: Option<glow::UniformLocation>,
}

pub(crate) fn create_hud(gl: &glow::Context) -> Result<Hud, Box<dyn Error>> {
    // Bake the bitmap font into an RGBA texture atlas
    let mut pixels = vec![0u8; HUD_ATLAS_W * HUD_ATLAS_H * 4];
    for (index, glyph) in HUD_FONT.iter().enumerate() {
        let cell_x = (index % HUD_ATLAS_COLS) * HUD_CELL_W;
        let cell_y = (index / HUD_ATLAS_COLS) * HUD_CELL_H;
        for (row, line) in glyph.split('/').enumerate() {
            for (col, ch) in line.chars().enumerate() {
                if ch != '#' || col >= HUD_GLYPH_W {
                    continue;
                }
                let px = cell_x + col;
                let py = cell_y + row;
                let offset = (py * HUD_ATLAS_W + px) * 4;
                pixels[offset] = 255;
                pixels[offset + 1] = 255;
                pixels[offset + 2] = 255;
                pixels[offset + 3] = 255;
            }
        }
    }

    // Paint cell 44 completely white: solid GUI rectangles use the same shader/texture path.
    let white_x = (HUD_WHITE_CELL % HUD_ATLAS_COLS) * HUD_CELL_W;
    let white_y = (HUD_WHITE_CELL / HUD_ATLAS_COLS) * HUD_CELL_H;
    for y in 0..HUD_CELL_H {
        for x in 0..HUD_CELL_W {
            let offset = ((white_y + y) * HUD_ATLAS_W + white_x + x) * 4;
            pixels[offset..offset + 4].copy_from_slice(&[255, 255, 255, 255]);
        }
    }

    // Pack the embedded 16x16 block textures below the font rows; GUI slots sample them directly.
    let icon_capacity = HUD_ICON_COLS * ((HUD_ATLAS_H - HUD_ICON_Y) / HUD_ICON_SIZE);
    assert!(BLOCK_ICONS.len() <= icon_capacity);
    for (index, icon) in BLOCK_ICONS.iter().enumerate() {
        let rgba = decode_block_icon(icon)?;
        let icon_x = (index % HUD_ICON_COLS) * HUD_ICON_SIZE;
        let icon_y = HUD_ICON_Y + (index / HUD_ICON_COLS) * HUD_ICON_SIZE;
        for y in 0..HUD_ICON_SIZE {
            let dst = ((icon_y + y) * HUD_ATLAS_W + icon_x) * 4;
            let src = y * HUD_ICON_SIZE * 4;
            pixels[dst..dst + HUD_ICON_SIZE * 4]
                .copy_from_slice(&rgba[src..src + HUD_ICON_SIZE * 4]);
        }
    }

    unsafe {
        let texture = gl.create_texture()?;
        gl.bind_texture(glow::TEXTURE_2D, Some(texture));
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MIN_FILTER,
            glow::NEAREST as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_MAG_FILTER,
            glow::NEAREST as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_S,
            glow::CLAMP_TO_EDGE as i32,
        );
        gl.tex_parameter_i32(
            glow::TEXTURE_2D,
            glow::TEXTURE_WRAP_T,
            glow::CLAMP_TO_EDGE as i32,
        );
        gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
        gl.tex_image_2d(
            glow::TEXTURE_2D,
            0,
            glow::RGBA8 as i32,
            HUD_ATLAS_W as i32,
            HUD_ATLAS_H as i32,
            0,
            glow::RGBA,
            glow::UNSIGNED_BYTE,
            glow::PixelUnpackData::Slice(Some(pixels.as_slice())),
        );
        gl.bind_texture(glow::TEXTURE_2D, None);

        let vs = compile_shader(gl, glow::VERTEX_SHADER, HUD_VERTEX_SHADER_SRC)?;
        let fs = compile_shader(gl, glow::FRAGMENT_SHADER, HUD_FRAGMENT_SHADER_SRC)?;
        let program = gl.create_program()?;
        gl.attach_shader(program, vs);
        gl.attach_shader(program, fs);
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(format!(
                "HUD program link error: {}",
                gl.get_program_info_log(program)
            )
            .into());
        }
        gl.detach_shader(program, vs);
        gl.detach_shader(program, fs);
        gl.delete_shader(vs);
        gl.delete_shader(fs);

        let vao = gl.create_vertex_array()?;
        gl.bind_vertex_array(Some(vao));
        let vbo = gl.create_buffer()?;
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        let f32_size = std::mem::size_of::<f32>() as i32;
        let stride = 8 * f32_size;
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, stride, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, stride, 2 * f32_size);
        gl.enable_vertex_attrib_array(2);
        gl.vertex_attrib_pointer_f32(2, 4, glow::FLOAT, false, stride, 4 * f32_size);
        gl.bind_vertex_array(None);
        gl.bind_buffer(glow::ARRAY_BUFFER, None);

        Ok(Hud {
            program,
            vao,
            vbo,
            texture,
            u_offset: gl.get_uniform_location(program, "u_offset"),
            u_font: gl.get_uniform_location(program, "u_font"),
        })
    }
}

/// UV coordinates of the all-white atlas cell (its centre; NEAREST sampling is guaranteed to land on a white pixel).
fn ui_white_uv() -> (f32, f32) {
    let cx = (HUD_WHITE_CELL % HUD_ATLAS_COLS) as f32 * HUD_CELL_W as f32;
    let cy = (HUD_WHITE_CELL / HUD_ATLAS_COLS) as f32 * HUD_CELL_H as f32;
    (
        (cx + HUD_CELL_W as f32 * 0.5) / HUD_ATLAS_W as f32,
        (cy + HUD_CELL_H as f32 * 0.5) / HUD_ATLAS_H as f32,
    )
}

/// Vertex builder for in-window GUI: solid rectangles and bitmap text go into the same vertex array.
/// Vertex layout: position xy (NDC) + uv + rgba, 8 f32s in total.
/// Coordinates are screen pixels with the origin at the top-left; 1 unit = 1 physical pixel.
pub(crate) struct Ui {
    pub(crate) verts: Vec<f32>,
    width: f32,
    height: f32,
}

impl Ui {
    pub(crate) fn new(width: u32, height: u32) -> Self {
        Self {
            verts: Vec::new(),
            width: width.max(1) as f32,
            height: height.max(1) as f32,
        }
    }

    /// Start a new frame in an existing builder, keeping its vertex-buffer allocation.
    pub(crate) fn reset(&mut self, width: u32, height: u32) {
        self.verts.clear();
        self.width = width.max(1) as f32;
        self.height = height.max(1) as f32;
    }

    pub(crate) fn quad(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        uv: (f32, f32, f32, f32),
        color: [f32; 4],
    ) {
        let nx = |x: f32| x / self.width * 2.0 - 1.0;
        let ny = |y: f32| 1.0 - y / self.height * 2.0;
        let (u0, v0, u1, v1) = uv;
        let ax = nx(x0);
        let ay = ny(y0);
        let bx = nx(x1);
        let by = ny(y1);
        let c = color;
        let v = [
            ax, ay, u0, v0, c[0], c[1], c[2], c[3], bx, ay, u1, v0, c[0], c[1], c[2], c[3], bx, by,
            u1, v1, c[0], c[1], c[2], c[3], ax, ay, u0, v0, c[0], c[1], c[2], c[3], bx, by, u1, v1,
            c[0], c[1], c[2], c[3], ax, by, u0, v1, c[0], c[1], c[2], c[3],
        ];
        self.verts.extend_from_slice(&v);
    }

    /// Solid rectangle (uses the white atlas cell as its texture).
    pub(crate) fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
        let (u, v) = ui_white_uv();
        self.quad(x, y, x + w, y + h, (u, v, u, v), color);
    }

    /// An embedded 16x16 block texture, drawn as a sharp square of the requested size.
    pub(crate) fn block_icon(&mut self, x: f32, y: f32, size: f32, icon_index: usize) {
        self.block_icon_tinted(x, y, size, icon_index, [1.0, 1.0, 1.0, 1.0]);
    }

    /// Same as `block_icon`, multiplied by a colour/alpha (used to dim empty HUD icons).
    pub(crate) fn block_icon_tinted(
        &mut self,
        x: f32,
        y: f32,
        size: f32,
        icon_index: usize,
        color: [f32; 4],
    ) {
        let col = (icon_index % HUD_ICON_COLS) as f32;
        let row = (icon_index / HUD_ICON_COLS) as f32;
        let s = HUD_ICON_SIZE as f32;
        let u0 = (col * s) / HUD_ATLAS_W as f32;
        let u1 = ((col + 1.0) * s) / HUD_ATLAS_W as f32;
        let v0 = (HUD_ICON_Y as f32 + row * s) / HUD_ATLAS_H as f32;
        let v1 = (HUD_ICON_Y as f32 + (row + 1.0) * s) / HUD_ATLAS_H as f32;
        self.quad(x, y, x + size, y + size, (u0, v0, u1, v1), color);
    }

    /// Rectangle outline (four borders, line width = thickness).
    pub(crate) fn frame(
        &mut self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        thickness: f32,
        color: [f32; 4],
    ) {
        self.rect(x, y, w, thickness, color);
        self.rect(x, y + h - thickness, w, thickness, color);
        self.rect(x, y + thickness, thickness, h - thickness * 2.0, color);
        self.rect(
            x + w - thickness,
            y + thickness,
            thickness,
            h - thickness * 2.0,
            color,
        );
    }

    /// Classic raised gray button: dark outline, light top/left bevel and a dark bottom/right bevel.
    /// Hovering brightens the face and turns the outline white.
    pub(crate) fn block_button(&mut self, x: f32, y: f32, w: f32, h: f32, hover: bool) {
        let border = if hover {
            [0.97, 0.97, 0.97, 0.98]
        } else {
            [0.035, 0.035, 0.045, 0.98]
        };
        let face = if hover {
            [0.58, 0.58, 0.59, 1.0]
        } else {
            [0.47, 0.47, 0.48, 1.0]
        };
        let highlight = if hover {
            [0.80, 0.80, 0.81, 1.0]
        } else {
            [0.72, 0.72, 0.73, 1.0]
        };
        let shadow = [0.27, 0.27, 0.28, 1.0];
        let edge = 2.0;
        let bevel = 2.0;
        self.rect(x, y, w, h, border);
        self.rect(x + edge, y + edge, w - edge * 2.0, h - edge * 2.0, face);
        self.rect(x + edge, y + edge, w - edge * 2.0, bevel, highlight);
        self.rect(x + edge, y + edge, bevel, h - edge * 2.0, highlight);
        self.rect(
            x + edge,
            y + h - edge - bevel,
            w - edge * 2.0,
            bevel,
            shadow,
        );
        self.rect(
            x + w - edge - bevel,
            y + edge,
            bevel,
            h - edge * 2.0,
            shadow,
        );
    }

    pub(crate) fn text_width(text: &str, scale: f32) -> f32 {
        text.chars().count() as f32 * HUD_CELL_W as f32 * scale
    }

    /// Bitmap text. Only uppercase ASCII letters, digits and a few symbols (see HUD_FONT_CHARS) are supported.
    pub(crate) fn text(&mut self, x: f32, y: f32, scale: f32, color: [f32; 4], text: &str) {
        let advance = HUD_CELL_W as f32 * scale;
        let mut pen_x = x;
        for ch in text.chars() {
            let Some(index) = HUD_FONT_CHARS.find(ch.to_ascii_uppercase()) else {
                pen_x += advance;
                continue;
            };
            if index != 0 {
                let cell_x = (index % HUD_ATLAS_COLS) as f32;
                let cell_y = (index / HUD_ATLAS_COLS) as f32;
                // Sample at the centre of each font pixel to avoid bleeding into neighbouring glyphs
                let u0 = (cell_x * HUD_CELL_W as f32 + 0.5) / HUD_ATLAS_W as f32;
                let u1 =
                    (cell_x * HUD_CELL_W as f32 + HUD_GLYPH_W as f32 - 0.5) / HUD_ATLAS_W as f32;
                let v0 = (cell_y * HUD_CELL_H as f32 + 0.5) / HUD_ATLAS_H as f32;
                let v1 =
                    (cell_y * HUD_CELL_H as f32 + HUD_GLYPH_H as f32 - 0.5) / HUD_ATLAS_H as f32;
                self.quad(
                    pen_x,
                    y,
                    pen_x + HUD_GLYPH_W as f32 * scale,
                    y + HUD_GLYPH_H as f32 * scale,
                    (u0, v0, u1, v1),
                    color,
                );
            }
            pen_x += advance;
        }
    }

    /// Text with a dark drop shadow, legible even on bright backgrounds.
    pub(crate) fn text_shadow(&mut self, x: f32, y: f32, scale: f32, color: [f32; 4], text: &str) {
        let d = scale.max(1.0);
        self.text(x + d, y + d, scale, [0.02, 0.03, 0.05, 0.9], text);
        self.text(x, y, scale, color, text);
    }

    /// Draw a shadowed line horizontally centred on center_x.
    pub(crate) fn text_centered(
        &mut self,
        center_x: f32,
        y: f32,
        scale: f32,
        color: [f32; 4],
        text: &str,
    ) {
        let tx = center_x - Self::text_width(text, scale) * 0.5;
        self.text_shadow(tx, y, scale, color, text);
    }
}
