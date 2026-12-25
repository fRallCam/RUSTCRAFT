use std::error::Error;
use std::num::NonZeroU32;

use glam::camera::rh::proj::opengl::perspective;
use glam::camera::rh::view::look_at_mat4;
use glam::{Mat4, Vec3, Vec4};
use glow::HasContext;
use glutin::config::ConfigTemplateBuilder;
use glutin::context::{ContextApi, ContextAttributesBuilder, PossiblyCurrentContext, Version};
use glutin::display::{Display, DisplayApiPreference};
use glutin::prelude::*;
use glutin::surface::{Surface, SurfaceAttributesBuilder, SwapInterval, WindowSurface};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::Window;

use crate::player::Camera;
use crate::ui::{Hud, Ui, create_hud};
use crate::world::{CHUNK_X, CHUNK_Y, CHUNK_Z, ChunkMesh, World};
const VERTEX_SHADER_SRC: &str = r#"#version 330 core
layout (location = 0) in vec3 a_pos;
layout (location = 1) in vec3 a_color;
layout (location = 2) in vec2 a_uv;

uniform mat4 u_view_proj;
uniform vec3 u_camera_pos;
uniform vec2 u_fog;

out vec3 v_color;
out vec2 v_uv;
out float v_fog;

void main() {
    gl_Position = u_view_proj * vec4(a_pos, 1.0);
    // The expensive smoothstep stays per vertex; the fragment shader only mixes in the sky.
    v_fog = smoothstep(u_fog.x, u_fog.y, length(a_pos - u_camera_pos));
    v_color = a_color;
    v_uv = a_uv;
}
"#;

const FRAGMENT_SHADER_SRC: &str = r#"#version 330 core
in vec3 v_color;
in vec2 v_uv;
in float v_fog;

uniform sampler2D u_atlas;

out vec4 frag_color;

const vec3 SKY = vec3(0.55, 0.72, 0.92);

void main() {
    vec4 texel = texture(u_atlas, v_uv);
    // Cutout alpha: the holes in oak_leaves let the next leaf face show through.
    if (texel.a < 0.5) discard;
    vec3 color = texel.rgb * v_color;
    frag_color = vec4(mix(color, SKY, v_fog), 1.0);
}
"#;

/// Per-frame draw statistics, used by the HUD and benchmark.
#[derive(Clone, Copy, Default)]
pub(crate) struct DrawStats {
    /// Number of chunks actually submitted after frustum culling.
    pub(crate) visible: usize,
    /// Total number of currently loaded chunk meshes.
    pub(crate) total: usize,
}

/// Extract the 6 frustum planes from view_proj (Gribb-Hartmann method); normals point inward and are normalized.
fn frustum_planes(view_proj: &Mat4) -> [Vec4; 6] {
    // glam's to_cols_array_2d is [column][row]
    let m = view_proj.to_cols_array_2d();
    let row = |i: usize| Vec4::new(m[0][i], m[1][i], m[2][i], m[3][i]);
    let (r0, r1, r2, r3) = (row(0), row(1), row(2), row(3));
    let mut planes = [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r3 + r2, r3 - r2];
    for plane in planes.iter_mut() {
        let len = plane.truncate().length();
        if len > 0.0 {
            *plane /= len;
        }
    }
    planes
}

/// Whether the AABB intersects the frustum: culled as soon as it lies completely outside one plane.
fn aabb_visible(planes: &[Vec4; 6], min: Vec3, max: Vec3) -> bool {
    for plane in planes {
        let normal = plane.truncate();
        // Use the AABB corner farthest along the plane normal; if even that is outside, the whole box is outside.
        let farthest = Vec3::new(
            if normal.x >= 0.0 { max.x } else { min.x },
            if normal.y >= 0.0 { max.y } else { min.y },
            if normal.z >= 0.0 { max.z } else { min.z },
        );
        if normal.dot(farthest) + plane.w < 0.0 {
            return false;
        }
    }
    true
}

pub(crate) struct GlState {
    pub(crate) gl: glow::Context,
    program: glow::Program,
    u_view_proj: Option<glow::UniformLocation>,
    u_camera_pos: Option<glow::UniformLocation>,
    u_fog: Option<glow::UniformLocation>,
    u_atlas: Option<glow::UniformLocation>,
    /// Graphics card model string shown in F3 debug info.
    pub(crate) renderer: String,
    hud: Hud,
    terrain_texture: glow::Texture,
    pub(crate) world: World,
    surface: Surface<WindowSurface>,
    context: PossiblyCurrentContext,
    pub(crate) width: u32,
    pub(crate) height: u32,
    _display: Display,
}

impl GlState {
    pub(crate) fn new(window: &Window) -> Result<Self, Box<dyn Error>> {
        let raw_display = window.display_handle()?.as_raw();
        let raw_window = window.window_handle()?.as_raw();

        let display =
            unsafe { Display::new(raw_display, DisplayApiPreference::Wgl(Some(raw_window)))? };

        let template = ConfigTemplateBuilder::new()
            .with_alpha_size(8)
            .with_depth_size(24)
            .with_transparency(false)
            .build();

        let config = unsafe { display.find_configs(template)? }
            .reduce(|acc, cfg| {
                if cfg.num_samples() > acc.num_samples() {
                    cfg
                } else {
                    acc
                }
            })
            .ok_or_else(|| std::io::Error::other("no suitable OpenGL config found"))?;

        let ctx_attrs = ContextAttributesBuilder::new()
            .with_context_api(ContextApi::OpenGl(Some(Version::new(3, 3))))
            .build(Some(raw_window));

        let not_current = unsafe { display.create_context(&config, &ctx_attrs)? };

        let size = window.inner_size();
        let width = NonZeroU32::new(size.width)
            .ok_or_else(|| std::io::Error::other("window has zero width"))?;
        let height = NonZeroU32::new(size.height)
            .ok_or_else(|| std::io::Error::other("window has zero height"))?;

        let surf_attrs =
            SurfaceAttributesBuilder::<WindowSurface>::new().build(raw_window, width, height);
        let surface = unsafe { display.create_window_surface(&config, &surf_attrs)? };

        let context = not_current.make_current(&surface)?;
        // Turn off vsync to remove the frame rate cap (change back to SwapInterval::Wait(1) to lock to the monitor refresh rate)
        let _ = surface.set_swap_interval(&context, SwapInterval::DontWait);

        let gl = unsafe {
            glow::Context::from_loader_function_cstr(|name| display.get_proc_address(name))
        };

        unsafe {
            let version = gl.get_parameter_string(glow::VERSION);
            let renderer = gl.get_parameter_string(glow::RENDERER);
            println!("OpenGL: {version}");
            println!("Renderer: {renderer}");

            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LESS);
            gl.enable(glow::CULL_FACE);
            gl.cull_face(glow::BACK);
            gl.front_face(glow::CCW);
            gl.viewport(0, 0, size.width as i32, size.height as i32);
        }

        let program = create_program(&gl)?;
        let u_view_proj = unsafe { gl.get_uniform_location(program, "u_view_proj") };
        let u_camera_pos = unsafe { gl.get_uniform_location(program, "u_camera_pos") };
        let u_fog = unsafe { gl.get_uniform_location(program, "u_fog") };
        let u_atlas = unsafe { gl.get_uniform_location(program, "u_atlas") };
        let renderer = unsafe { gl.get_parameter_string(glow::RENDERER) };
        let hud = create_hud(&gl)?;
        let terrain_texture = crate::textures::create_terrain_texture(&gl)?;

        Ok(Self {
            gl,
            program,
            u_view_proj,
            u_camera_pos,
            u_fog,
            u_atlas,
            renderer,
            hud,
            terrain_texture,
            world: World::new(),
            surface,
            context,
            width: size.width,
            height: size.height,
            _display: display,
        })
    }

    /// Clear the screen and draw the whole world. When cull is true, frustum-cull to submit only visible chunks.
    pub(crate) fn render_world(
        &self,
        camera: &Camera,
        cull: bool,
        fov_degrees: f32,
        render_distance: i32,
    ) -> DrawStats {
        let eye = camera.eye();
        let aspect = self.width as f32 / self.height.max(1) as f32;
        // The vertical FOV is a setting; a small near plane avoids clipping when close to blocks.
        let proj = perspective(
            fov_degrees.clamp(30.0, 120.0).to_radians(),
            aspect,
            0.05,
            8000.0,
        );
        let view = look_at_mat4(eye, eye + camera.forward(), Vec3::Y);
        let view_proj = proj * view;
        let planes = frustum_planes(&view_proj);

        // Push the fog edge out to the configured render distance so far chunks fade into the sky.
        let edge = render_distance.clamp(2, 16) as f32 * CHUNK_X as f32;
        let fog_end = (edge - 2.0).max(1.0);
        let fog_start = fog_end * 0.73;

        let mut stats = DrawStats {
            visible: 0,
            total: self.world.meshes.len(),
        };

        unsafe {
            let gl = &self.gl;
            gl.clear_color(0.55, 0.72, 0.92, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
            gl.use_program(Some(self.program));
            gl.uniform_matrix_4_f32_slice(
                self.u_view_proj.as_ref(),
                false,
                &view_proj.to_cols_array(),
            );
            gl.uniform_3_f32(self.u_camera_pos.as_ref(), eye.x, eye.y, eye.z);
            gl.uniform_2_f32(self.u_fog.as_ref(), fog_start, fog_end);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.terrain_texture));
            gl.uniform_1_i32(self.u_atlas.as_ref(), 0);
            // Gather the visible chunks first so they can be drawn front to back. Nearer chunks
            // fill the depth buffer first, letting the early depth test reject hidden fragments
            // of chunks farther away instead of shading the whole scene and overwriting it.
            let mut visible_meshes: Vec<(&ChunkMesh, f32)> =
                Vec::with_capacity(self.world.meshes.len());
            for (&(cx, cz), mesh) in self.world.meshes.iter() {
                if cull {
                    // A chunk is a tall column from y=0 to y=CHUNK_Y
                    let min =
                        Vec3::new(cx as f32 * CHUNK_X as f32, 0.0, cz as f32 * CHUNK_Z as f32);
                    let max = min + Vec3::new(CHUNK_X as f32, CHUNK_Y as f32, CHUNK_Z as f32);
                    if !aabb_visible(&planes, min, max) {
                        continue;
                    }
                }
                let dx = (cx as f32 + 0.5) * CHUNK_X as f32 - eye.x;
                let dz = (cz as f32 + 0.5) * CHUNK_Z as f32 - eye.z;
                visible_meshes.push((mesh, dx * dx + dz * dz));
            }
            stats.visible = visible_meshes.len();
            visible_meshes.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
            for (mesh, _) in visible_meshes {
                gl.bind_vertex_array(Some(mesh.vao));
                gl.draw_arrays(glow::TRIANGLES, 0, mesh.vertex_count);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_vertex_array(None);
        }
        stats
    }

    /// Draw GUI after the world (text + solid rectangles): depth test and backface culling off, blending on, directly on top.
    pub(crate) fn draw_ui(&self, ui: &Ui) {
        if ui.verts.is_empty() {
            return;
        }
        let hud = &self.hud;
        unsafe {
            let gl = &self.gl;
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
            gl.use_program(Some(hud.program));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(hud.vbo));
            let bytes = std::slice::from_raw_parts(
                ui.verts.as_ptr().cast::<u8>(),
                std::mem::size_of_val(&ui.verts[..]),
            );
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::DYNAMIC_DRAW);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.bind_vertex_array(Some(hud.vao));
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(hud.texture));
            gl.uniform_1_i32(hud.u_font.as_ref(), 0);
            gl.uniform_2_f32(hud.u_offset.as_ref(), 0.0, 0.0);
            gl.draw_arrays(glow::TRIANGLES, 0, (ui.verts.len() / 8) as i32);
            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.disable(glow::BLEND);
            gl.enable(glow::DEPTH_TEST);
            gl.enable(glow::CULL_FACE);
        }
    }

    pub(crate) fn present(&self) {
        if let Err(e) = self.surface.swap_buffers(&self.context) {
            eprintln!("swap_buffers failed: {e}");
        }
    }

    pub(crate) fn resize(&mut self, width: NonZeroU32, height: NonZeroU32) {
        self.width = width.get();
        self.height = height.get();
        self.surface.resize(&self.context, width, height);
        unsafe {
            self.gl
                .viewport(0, 0, self.width as i32, self.height as i32);
        }
    }
}

pub(crate) fn compile_shader(
    gl: &glow::Context,
    kind: u32,
    source: &str,
) -> Result<glow::Shader, Box<dyn Error>> {
    unsafe {
        let shader = gl.create_shader(kind)?;
        gl.shader_source(shader, source);
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            return Err(format!("shader compile error: {}", gl.get_shader_info_log(shader)).into());
        }
        Ok(shader)
    }
}

fn create_program(gl: &glow::Context) -> Result<glow::Program, Box<dyn Error>> {
    unsafe {
        let vs = compile_shader(gl, glow::VERTEX_SHADER, VERTEX_SHADER_SRC)?;
        let fs = compile_shader(gl, glow::FRAGMENT_SHADER, FRAGMENT_SHADER_SRC)?;

        let program = gl.create_program()?;
        gl.attach_shader(program, vs);
        gl.attach_shader(program, fs);
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(format!("program link error: {}", gl.get_program_info_log(program)).into());
        }
        gl.detach_shader(program, vs);
        gl.detach_shader(program, fs);
        gl.delete_shader(vs);
        gl.delete_shader(fs);
        Ok(program)
    }
}
