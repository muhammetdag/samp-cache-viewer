use crate::rw::dff::DffModel;
use crate::rw::txd::TxdTexture;
use glam::{Mat4, Vec3};
use glow::HasContext;
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderMode {
    Textured,
    Solid,
    Wireframe,
    TexturedWire,
    Normals,
}

impl RenderMode {
    pub fn label(&self) -> &'static str {
        match self {
            RenderMode::Textured => "Dokulu",
            RenderMode::Solid => "Katı",
            RenderMode::Wireframe => "Tel",
            RenderMode::TexturedWire => "Dokulu+Tel",
            RenderMode::Normals => "Normal",
        }
    }
}

#[derive(Debug, Clone)]
pub struct BgPreset {
    pub name: &'static str,
    pub top: [f32; 3],
    pub bottom: [f32; 3],
    pub grid: [f32; 3],
}

pub const BG_PRESETS: &[BgPreset] = &[
    BgPreset {
        name: "Stüdyo Koyu",
        top: [0.13, 0.15, 0.19],
        bottom: [0.07, 0.08, 0.10],
        grid: [0.24, 0.28, 0.35],
    },
    BgPreset {
        name: "Arduvaz",
        top: [0.22, 0.25, 0.30],
        bottom: [0.11, 0.13, 0.17],
        grid: [0.35, 0.40, 0.48],
    },
    BgPreset {
        name: "Açık Stüdyo",
        top: [0.84, 0.86, 0.90],
        bottom: [0.64, 0.68, 0.74],
        grid: [0.46, 0.50, 0.56],
    },
    BgPreset {
        name: "Siyah",
        top: [0.03, 0.03, 0.04],
        bottom: [0.01, 0.01, 0.015],
        grid: [0.20, 0.23, 0.28],
    },
    BgPreset {
        name: "Yeşil Perde",
        top: [0.08, 0.56, 0.20],
        bottom: [0.05, 0.42, 0.14],
        grid: [0.16, 0.68, 0.26],
    },
];

#[derive(Debug, Clone)]
pub struct OrbitCamera {
    pub yaw: f32,
    pub pitch: f32,
    pub distance: f32,
    pub target: Vec3,
    pub fov_degrees: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            yaw: 0.72,
            pitch: 0.38,
            distance: 6.0,
            target: Vec3::ZERO,
            fov_degrees: 45.0,
        }
    }
}

impl OrbitCamera {
    pub fn position(&self) -> Vec3 {
        let cp = self.pitch.cos();
        let sp = self.pitch.sin();
        let cy = self.yaw.cos();
        let sy = self.yaw.sin();
        self.target + Vec3::new(cy * cp, sp, sy * cp) * self.distance
    }

    pub fn view_matrix(&self) -> Mat4 {
        Mat4::look_at_rh(self.position(), self.target, Vec3::Y)
    }

    pub fn proj_matrix(&self, aspect: f32) -> Mat4 {
        let near = (self.distance * 0.005).clamp(0.005, 1.0);
        let far = (self.distance * 100.0).max(500.0);
        Mat4::perspective_rh_gl(self.fov_degrees.to_radians(), aspect.max(0.01), near, far)
    }

    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw += dx * 0.008;
        self.pitch = (self.pitch + dy * 0.008).clamp(-1.52, 1.52);
    }

    pub fn pan(&mut self, dx: f32, dy: f32) {
        let pos = self.position();
        let forward = (self.target - pos).normalize_or_zero();
        let right = forward.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(forward).normalize_or_zero();
        let scale = self.distance * 0.0018;
        self.target -= right * (dx * scale);
        self.target += up * (dy * scale);
    }

    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance * factor).clamp(0.05, 2000.0);
    }

    pub fn frame_bounds(&mut self, min: [f32; 3], max: [f32; 3]) {
        let mn = Vec3::from_array(min);
        let mx = Vec3::from_array(max);
        let center = (mn + mx) * 0.5;
        let size = mx - mn;
        let radius = (size.length() * 0.5).max(0.1);
        self.target = center;
        let fov_rad = self.fov_degrees.to_radians() * 0.5;
        self.distance = (radius / fov_rad.sin().max(0.2)) * 1.25;
        self.yaw = 0.72;
        self.pitch = 0.34;
    }
}

struct GpuSubmesh {
    vao: glow::NativeVertexArray,
    vbo: glow::NativeBuffer,
    ebo: glow::NativeBuffer,
    index_count: i32,
    texture: Option<glow::NativeTexture>,
    base_color: [f32; 4],
    has_alpha: bool,
    specular: f32,
}

pub struct RenderSettings {
    pub mode: RenderMode,
    pub show_grid: bool,
    pub show_axes: bool,
    pub show_bbox: bool,
    pub show_textures: bool,
    pub backface_culling: bool,
    pub bg_preset: usize,
    pub model_rot_deg: [f32; 3],
    pub pending_screenshot: Option<PathBuf>,
}

pub struct GlScene {
    mesh_program: Option<glow::NativeProgram>,
    line_program: Option<glow::NativeProgram>,
    bg_program: Option<glow::NativeProgram>,
    bg_vao: Option<glow::NativeVertexArray>,
    bg_vbo: Option<glow::NativeBuffer>,
    white_tex: Option<glow::NativeTexture>,
    grid_vao: Option<glow::NativeVertexArray>,
    grid_vbo: Option<glow::NativeBuffer>,
    grid_vert_count: i32,
    axes_vao: Option<glow::NativeVertexArray>,
    axes_vbo: Option<glow::NativeBuffer>,
    bbox_vao: Option<glow::NativeVertexArray>,
    bbox_vbo: Option<glow::NativeBuffer>,
    submeshes: Vec<GpuSubmesh>,
    textures: Vec<glow::NativeTexture>,
    pub model_min: Vec3,
    pub model_max: Vec3,
    pub last_screenshot_status: Option<Result<String, String>>,
    pub gl_error: Option<String>,
    initialized: bool,
    pending_upload: Option<(DffModel, HashMap<String, TxdTexture>)>,
    pending_clear: bool,
    grid_scale: f32,
    grid_y: f32,
    last_bg_preset: usize,
}

impl Default for GlScene {
    fn default() -> Self {
        Self {
            mesh_program: None,
            line_program: None,
            bg_program: None,
            bg_vao: None,
            bg_vbo: None,
            white_tex: None,
            grid_vao: None,
            grid_vbo: None,
            grid_vert_count: 0,
            axes_vao: None,
            axes_vbo: None,
            bbox_vao: None,
            bbox_vbo: None,
            submeshes: Vec::new(),
            textures: Vec::new(),
            model_min: Vec3::new(-1.0, 0.0, -1.0),
            model_max: Vec3::new(1.0, 2.0, 1.0),
            last_screenshot_status: None,
            gl_error: None,
            initialized: false,
            pending_upload: None,
            pending_clear: false,
            grid_scale: 1.0,
            grid_y: 0.0,
            last_bg_preset: usize::MAX,
        }
    }
}

const BG_VERT: &str = r#"#version 150
in vec2 a_pos;
out vec2 v_uv;
void main() {
    v_uv = a_pos * 0.5 + 0.5;
    gl_Position = vec4(a_pos, 0.9999, 1.0);
}
"#;

const BG_FRAG: &str = r#"#version 150
in vec2 v_uv;
out vec4 frag_color;
uniform vec3 u_top;
uniform vec3 u_bottom;
void main() {
    float t = clamp(v_uv.y, 0.0, 1.0);
    vec2 centered = v_uv - 0.5;
    float vig = 1.0 - dot(centered, centered) * 0.30;
    vec3 col = mix(u_bottom, u_top, smoothstep(0.0, 1.0, t)) * vig;
    frag_color = vec4(col, 1.0);
}
"#;

const MESH_VERT: &str = r#"#version 150
in vec3 a_pos;
in vec3 a_normal;
in vec2 a_uv;

uniform mat4 u_mvp;
out vec3 v_world_pos;
out vec3 v_normal;
out vec2 v_uv;

void main() {
    v_world_pos = a_pos;
    v_normal = a_normal;
    v_uv = a_uv;
    gl_Position = u_mvp * vec4(a_pos, 1.0);
}
"#;

const MESH_FRAG: &str = r#"#version 150
in vec3 v_world_pos;
in vec3 v_normal;
in vec2 v_uv;
out vec4 frag_color;

uniform sampler2D u_tex;
uniform vec4 u_base_color;
uniform vec3 u_cam_pos;
uniform int u_use_tex;
uniform int u_mode; // 0=lit, 1=wire, 2=normals
uniform float u_specular;

void main() {
    if (u_mode == 1) {
        frag_color = vec4(0.36, 0.72, 1.0, 1.0);
        return;
    }

    vec3 n = (length(v_normal) > 0.001) ? normalize(v_normal) : vec3(0.0, 1.0, 0.0);
    if (!gl_FrontFacing) {
        n = -n;
    }

    if (u_mode == 2) {
        frag_color = vec4(n * 0.5 + 0.5, 1.0);
        return;
    }

    vec4 tex_col = (u_use_tex == 1) ? texture(u_tex, v_uv) : vec4(1.0);
    vec4 albedo = tex_col * u_base_color;
    if (albedo.a < 0.04) {
        discard;
    }

    vec3 view_dir = normalize(u_cam_pos - v_world_pos);
    vec3 key_dir = normalize(vec3(0.55, 0.85, 0.65));
    vec3 fill_dir = normalize(vec3(-0.7, 0.35, -0.45));
    vec3 rim_dir = normalize(vec3(-0.15, 0.45, -0.9));

    float key_diff = max(dot(n, key_dir), 0.0);
    float fill_diff = max(dot(n, fill_dir), 0.0);
    float rim = pow(max(1.0 - max(dot(n, view_dir), 0.0), 0.0), 3.0)
        * max(dot(n, rim_dir) * 0.5 + 0.5, 0.0);

    vec3 half_vec = normalize(key_dir + view_dir);
    float spec = pow(max(dot(n, half_vec), 0.0), 36.0) * clamp(u_specular, 0.05, 0.8) * 0.45;

    float hemi = n.y * 0.5 + 0.5;
    vec3 ambient = mix(vec3(0.22, 0.24, 0.28), vec3(0.42, 0.45, 0.50), hemi);

    vec3 light = ambient
        + key_diff * vec3(0.95, 0.93, 0.88) * 0.85
        + fill_diff * vec3(0.45, 0.56, 0.74) * 0.42;
    vec3 color = albedo.rgb * light + vec3(spec) + vec3(0.55, 0.74, 0.98) * rim * 0.20;

    frag_color = vec4(color, albedo.a);
}
"#;

const LINE_VERT: &str = r#"#version 150
in vec3 a_pos;
in vec3 a_color;

uniform mat4 u_mvp;
out vec3 v_color;

void main() {
    v_color = a_color;
    gl_Position = u_mvp * vec4(a_pos, 1.0);
}
"#;

const LINE_FRAG: &str = r#"#version 150
in vec3 v_color;
out vec4 frag_color;
void main() {
    frag_color = vec4(v_color, 1.0);
}
"#;

impl GlScene {
    pub fn queue_model(&mut self, model: DffModel, textures: HashMap<String, TxdTexture>) {
        self.model_min = Vec3::from_array(model.bbox_min);
        self.model_max = Vec3::from_array(model.bbox_max);
        let size = (self.model_max - self.model_min).max_element().max(0.1);
        self.grid_scale = (size * 0.18).max(0.05);
        self.grid_y = self.model_min.y;
        self.pending_upload = Some((model, textures));
        self.pending_clear = false;
    }

    pub fn queue_clear(&mut self) {
        self.pending_upload = None;
        self.pending_clear = true;
    }

    pub fn draw_count(&self) -> usize {
        self.submeshes.len()
    }

    unsafe fn compile_program(
        gl: &glow::Context,
        vert_src: &str,
        frag_src: &str,
        attribs: &[(u32, &str)],
    ) -> Result<glow::NativeProgram, String> {
        let program = gl.create_program()?;
        let vert = gl.create_shader(glow::VERTEX_SHADER)?;
        gl.shader_source(vert, vert_src);
        gl.compile_shader(vert);
        if !gl.get_shader_compile_status(vert) {
            return Err(format!(
                "Vertex shader error: {}",
                gl.get_shader_info_log(vert)
            ));
        }

        let frag = gl.create_shader(glow::FRAGMENT_SHADER)?;
        gl.shader_source(frag, frag_src);
        gl.compile_shader(frag);
        if !gl.get_shader_compile_status(frag) {
            return Err(format!(
                "Fragment shader error: {}",
                gl.get_shader_info_log(frag)
            ));
        }

        gl.attach_shader(program, vert);
        gl.attach_shader(program, frag);
        for &(loc, name) in attribs {
            gl.bind_attrib_location(program, loc, name);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(format!(
                "Program link error: {}",
                gl.get_program_info_log(program)
            ));
        }
        gl.detach_shader(program, vert);
        gl.detach_shader(program, frag);
        gl.delete_shader(vert);
        gl.delete_shader(frag);
        Ok(program)
    }

    unsafe fn ensure_init(&mut self, gl: &glow::Context) {
        if self.initialized {
            return;
        }
        self.initialized = true;

        let mut errs = Vec::new();
        match Self::compile_program(
            gl,
            MESH_VERT,
            MESH_FRAG,
            &[(0, "a_pos"), (1, "a_normal"), (2, "a_uv")],
        ) {
            Ok(p) => self.mesh_program = Some(p),
            Err(e) => errs.push(format!("Mesh: {}", e)),
        }
        match Self::compile_program(gl, LINE_VERT, LINE_FRAG, &[(0, "a_pos"), (1, "a_color")]) {
            Ok(p) => self.line_program = Some(p),
            Err(e) => errs.push(format!("Line: {}", e)),
        }
        match Self::compile_program(gl, BG_VERT, BG_FRAG, &[(0, "a_pos")]) {
            Ok(p) => self.bg_program = Some(p),
            Err(e) => errs.push(format!("BG: {}", e)),
        }
        if !errs.is_empty() {
            let msg = errs.join(" | ");
            eprintln!("[GlScene] {}", msg);
            self.gl_error = Some(msg);
        }

        // Fullscreen background quad VAO/VBO (works on all GL versions without gl_VertexID)
        if let (Ok(vao), Ok(vbo)) = (gl.create_vertex_array(), gl.create_buffer()) {
            let quad: [f32; 12] = [
                -1.0, -1.0, 1.0, -1.0, 1.0, 1.0,
                -1.0, -1.0, 1.0, 1.0, -1.0, 1.0,
            ];
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let bytes = std::slice::from_raw_parts(
                quad.as_ptr() as *const u8,
                std::mem::size_of_val(&quad),
            );
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STATIC_DRAW);
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, 8, 0);
            gl.bind_vertex_array(None);
            self.bg_vao = Some(vao);
            self.bg_vbo = Some(vbo);
        }

        // 1x1 white fallback texture
        if let Ok(tex) = gl.create_texture() {
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            let white: [u8; 4] = [255, 255, 255, 255];
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA as i32,
                1,
                1,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&white)),
            );
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.bind_texture(glow::TEXTURE_2D, None);
            self.white_tex = Some(tex);
        }

        self.grid_vao = gl.create_vertex_array().ok();
        self.grid_vbo = gl.create_buffer().ok();
        self.axes_vao = gl.create_vertex_array().ok();
        self.axes_vbo = gl.create_buffer().ok();
        self.bbox_vao = gl.create_vertex_array().ok();
        self.bbox_vbo = gl.create_buffer().ok();

        self.rebuild_helpers(gl, BG_PRESETS[0].grid);
    }

    unsafe fn upload_lines(
        gl: &glow::Context,
        vao: Option<glow::NativeVertexArray>,
        vbo: Option<glow::NativeBuffer>,
        data: &[f32],
    ) {
        let (Some(vao), Some(vbo)) = (vao, vbo) else {
            return;
        };
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
        let bytes =
            std::slice::from_raw_parts(data.as_ptr() as *const u8, std::mem::size_of_val(data));
        gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::DYNAMIC_DRAW);
        let stride = (6 * std::mem::size_of::<f32>()) as i32;
        gl.enable_vertex_attrib_array(0);
        gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
        gl.enable_vertex_attrib_array(1);
        gl.vertex_attrib_pointer_f32(
            1,
            3,
            glow::FLOAT,
            false,
            stride,
            (3 * std::mem::size_of::<f32>()) as i32,
        );
        gl.bind_vertex_array(None);
    }

    unsafe fn rebuild_helpers(&mut self, gl: &glow::Context, grid_col: [f32; 3]) {
        let half = 10i32;
        let step = self.grid_scale;
        let y = self.grid_y;
        let major = [
            (grid_col[0] * 1.45).min(1.0),
            (grid_col[1] * 1.45).min(1.0),
            (grid_col[2] * 1.45).min(1.0),
        ];

        let mut grid = Vec::new();
        let extent = half as f32 * step;
        let center_x = (self.model_min.x + self.model_max.x) * 0.5;
        let center_z = (self.model_min.z + self.model_max.z) * 0.5;
        for i in -half..=half {
            let p = i as f32 * step;
            let c = if i == 0 { major } else { grid_col };
            grid.extend_from_slice(&[
                center_x - extent, y, center_z + p, c[0], c[1], c[2],
                center_x + extent, y, center_z + p, c[0], c[1], c[2],
            ]);
            grid.extend_from_slice(&[
                center_x + p, y, center_z - extent, c[0], c[1], c[2],
                center_x + p, y, center_z + extent, c[0], c[1], c[2],
            ]);
        }
        self.grid_vert_count = (grid.len() / 6) as i32;
        Self::upload_lines(gl, self.grid_vao, self.grid_vbo, &grid);

        let ax_len = step * 3.0;
        let axes = [
            center_x, y, center_z, 0.95, 0.30, 0.30,
            center_x + ax_len, y, center_z, 0.95, 0.30, 0.30,
            center_x, y, center_z, 0.30, 0.90, 0.40,
            center_x, y + ax_len, center_z, 0.30, 0.90, 0.40,
            center_x, y, center_z, 0.32, 0.62, 0.98,
            center_x, y, center_z + ax_len, 0.32, 0.62, 0.98,
        ];
        Self::upload_lines(gl, self.axes_vao, self.axes_vbo, &axes);

        let mn = self.model_min;
        let mx = self.model_max;
        let bc = [0.98, 0.72, 0.22];
        let corners = [
            [mn.x, mn.y, mn.z], [mx.x, mn.y, mn.z], [mx.x, mn.y, mx.z], [mn.x, mn.y, mx.z],
            [mn.x, mx.y, mn.z], [mx.x, mx.y, mn.z], [mx.x, mx.y, mx.z], [mn.x, mx.y, mx.z],
        ];
        let edges = [
            (0, 1), (1, 2), (2, 3), (3, 0),
            (4, 5), (5, 6), (6, 7), (7, 4),
            (0, 4), (1, 5), (2, 6), (3, 7),
        ];
        let mut bbox = Vec::with_capacity(edges.len() * 12);
        for (a, b) in edges {
            let ca = corners[a];
            let cb = corners[b];
            bbox.extend_from_slice(&[ca[0], ca[1], ca[2], bc[0], bc[1], bc[2]]);
            bbox.extend_from_slice(&[cb[0], cb[1], cb[2], bc[0], bc[1], bc[2]]);
        }
        Self::upload_lines(gl, self.bbox_vao, self.bbox_vbo, &bbox);
    }

    unsafe fn clear_model(&mut self, gl: &glow::Context) {
        for sm in self.submeshes.drain(..) {
            gl.delete_buffer(sm.vbo);
            gl.delete_buffer(sm.ebo);
            gl.delete_vertex_array(sm.vao);
        }
        for tex in self.textures.drain(..) {
            gl.delete_texture(tex);
        }
    }

    unsafe fn upload_model(
        &mut self,
        gl: &glow::Context,
        model: DffModel,
        tex_map: HashMap<String, TxdTexture>,
        grid_col: [f32; 3],
    ) {
        self.clear_model(gl);
        let mut gpu_tex_map = HashMap::<String, (glow::NativeTexture, bool)>::new();

        for (key, t) in tex_map {
            let expected = (t.width as usize) * (t.height as usize) * 4;
            if t.rgba.len() < expected || t.width == 0 || t.height == 0 {
                continue;
            }
            if let Ok(tex) = gl.create_texture() {
                gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA as i32,
                    t.width as i32,
                    t.height as i32,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&t.rgba[..expected])),
                );
                gl.generate_mipmap(glow::TEXTURE_2D);
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_MIN_FILTER,
                    glow::LINEAR_MIPMAP_LINEAR as i32,
                );
                gl.tex_parameter_i32(
                    glow::TEXTURE_2D,
                    glow::TEXTURE_MAG_FILTER,
                    glow::LINEAR as i32,
                );
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::REPEAT as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::REPEAT as i32);
                gl.bind_texture(glow::TEXTURE_2D, None);
                self.textures.push(tex);
                gpu_tex_map.insert(key.to_ascii_lowercase(), (tex, t.has_alpha));
            }
        }

        for rm in &model.render_meshes {
            if rm.indices.is_empty() || rm.vertices.is_empty() {
                continue;
            }
            let Ok(vao) = gl.create_vertex_array() else {
                continue;
            };
            let Ok(vbo) = gl.create_buffer() else {
                continue;
            };
            let Ok(ebo) = gl.create_buffer() else {
                continue;
            };

            let mut verts_flat = Vec::<f32>::with_capacity(rm.vertices.len() * 8);
            for v in &rm.vertices {
                verts_flat.extend_from_slice(&v.pos);
                verts_flat.extend_from_slice(&v.normal);
                verts_flat.extend_from_slice(&v.uv);
            }

            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            let vbytes = std::slice::from_raw_parts(
                verts_flat.as_ptr() as *const u8,
                std::mem::size_of_val(verts_flat.as_slice()),
            );
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, vbytes, glow::STATIC_DRAW);

            gl.bind_buffer(glow::ELEMENT_ARRAY_BUFFER, Some(ebo));
            let ibytes = std::slice::from_raw_parts(
                rm.indices.as_ptr() as *const u8,
                std::mem::size_of_val(rm.indices.as_slice()),
            );
            gl.buffer_data_u8_slice(glow::ELEMENT_ARRAY_BUFFER, ibytes, glow::STATIC_DRAW);

            let stride = (8 * std::mem::size_of::<f32>()) as i32;
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 3, glow::FLOAT, false, stride, 0);
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(
                1,
                3,
                glow::FLOAT,
                false,
                stride,
                (3 * std::mem::size_of::<f32>()) as i32,
            );
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(
                2,
                2,
                glow::FLOAT,
                false,
                stride,
                (6 * std::mem::size_of::<f32>()) as i32,
            );
            gl.bind_vertex_array(None);

            let tex_key = rm.material.texture_name.to_ascii_lowercase();
            let (tex_handle, tex_alpha) = gpu_tex_map
                .get(&tex_key)
                .map(|&(t, a)| (Some(t), a))
                .unwrap_or((None, false));

            let base_color = [
                rm.material.color[0] as f32 / 255.0,
                rm.material.color[1] as f32 / 255.0,
                rm.material.color[2] as f32 / 255.0,
                rm.material.color[3] as f32 / 255.0,
            ];

            self.submeshes.push(GpuSubmesh {
                vao,
                vbo,
                ebo,
                index_count: rm.indices.len() as i32,
                texture: tex_handle,
                base_color,
                has_alpha: tex_alpha || base_color[3] < 0.98,
                specular: rm.material.specular,
            });
        }

        self.rebuild_helpers(gl, grid_col);
    }

    pub fn paint(
        &mut self,
        gl: &glow::Context,
        viewport_w: i32,
        viewport_h: i32,
        viewport_x: i32,
        viewport_y: i32,
        camera: &OrbitCamera,
        settings: &RenderSettings,
    ) {
        unsafe {
            self.ensure_init(gl);

            let preset_idx = settings.bg_preset.min(BG_PRESETS.len() - 1);
            let bg = &BG_PRESETS[preset_idx];

            if self.pending_clear {
                self.pending_clear = false;
                self.clear_model(gl);
            }
            if let Some((model, tex_map)) = self.pending_upload.take() {
                self.upload_model(gl, model, tex_map, bg.grid);
                self.last_bg_preset = preset_idx;
            } else if self.last_bg_preset != preset_idx {
                self.rebuild_helpers(gl, bg.grid);
                self.last_bg_preset = preset_idx;
            }

            // Explicit viewport + depth clear inside our scissor region
            gl.viewport(viewport_x, viewport_y, viewport_w.max(1), viewport_h.max(1));
            gl.depth_mask(true);
            gl.clear_depth_f32(1.0);
            gl.clear(glow::DEPTH_BUFFER_BIT);

            // Background gradient quad
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::BLEND);
            gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);

            if let (Some(prog), Some(vao)) = (self.bg_program, self.bg_vao) {
                gl.use_program(Some(prog));
                gl.uniform_3_f32_slice(gl.get_uniform_location(prog, "u_top").as_ref(), &bg.top);
                gl.uniform_3_f32_slice(
                    gl.get_uniform_location(prog, "u_bottom").as_ref(),
                    &bg.bottom,
                );
                gl.bind_vertex_array(Some(vao));
                gl.draw_arrays(glow::TRIANGLES, 0, 6);
                gl.bind_vertex_array(None);
            } else {
                gl.clear_color(bg.bottom[0], bg.bottom[1], bg.bottom[2], 1.0);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }

            // 3D depth test
            let aspect = viewport_w.max(1) as f32 / viewport_h.max(1) as f32;
            let view = camera.view_matrix();
            let proj = camera.proj_matrix(aspect);
            let vp_mat = proj * view;

            let center = (self.model_min + self.model_max) * 0.5;
            let rot_mat = Mat4::from_rotation_z(settings.model_rot_deg[2].to_radians())
                * Mat4::from_rotation_y(settings.model_rot_deg[1].to_radians())
                * Mat4::from_rotation_x(settings.model_rot_deg[0].to_radians());
            let model_mat = Mat4::from_translation(center)
                * rot_mat
                * Mat4::from_translation(-center);
            let mvp_model = vp_mat * model_mat;
            let cam_pos = camera.position();

            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LESS);

            // Grid / Axes (world space) + BBox (model space)
            if let Some(lprog) = self.line_program {
                gl.use_program(Some(lprog));
                gl.uniform_matrix_4_f32_slice(
                    gl.get_uniform_location(lprog, "u_mvp").as_ref(),
                    false,
                    &vp_mat.to_cols_array(),
                );
                if settings.show_grid {
                    if let Some(vao) = self.grid_vao {
                        gl.bind_vertex_array(Some(vao));
                        gl.draw_arrays(glow::LINES, 0, self.grid_vert_count);
                    }
                }
                if settings.show_axes {
                    if let Some(vao) = self.axes_vao {
                        gl.bind_vertex_array(Some(vao));
                        gl.draw_arrays(glow::LINES, 0, 6);
                    }
                }
                if settings.show_bbox && !self.submeshes.is_empty() {
                    gl.uniform_matrix_4_f32_slice(
                        gl.get_uniform_location(lprog, "u_mvp").as_ref(),
                        false,
                        &mvp_model.to_cols_array(),
                    );
                    if let Some(vao) = self.bbox_vao {
                        gl.bind_vertex_array(Some(vao));
                        gl.draw_arrays(glow::LINES, 0, 24);
                    }
                }
                gl.bind_vertex_array(None);
            }

            // Render model submeshes
            if let Some(prog) = self.mesh_program {
                gl.use_program(Some(prog));
                gl.uniform_matrix_4_f32_slice(
                    gl.get_uniform_location(prog, "u_mvp").as_ref(),
                    false,
                    &mvp_model.to_cols_array(),
                );
                gl.uniform_3_f32_slice(
                    gl.get_uniform_location(prog, "u_cam_pos").as_ref(),
                    &cam_pos.to_array(),
                );
                let loc_base = gl.get_uniform_location(prog, "u_base_color");
                let loc_use_tex = gl.get_uniform_location(prog, "u_use_tex");
                let loc_mode = gl.get_uniform_location(prog, "u_mode");
                let loc_spec = gl.get_uniform_location(prog, "u_specular");
                let loc_tex = gl.get_uniform_location(prog, "u_tex");
                gl.uniform_1_i32(loc_tex.as_ref(), 0);

                if settings.backface_culling {
                    gl.enable(glow::CULL_FACE);
                    gl.cull_face(glow::BACK);
                } else {
                    gl.disable(glow::CULL_FACE);
                }

                let draw_pass = |alpha_pass: bool, wire_override: bool| {
                    if wire_override {
                        gl.polygon_mode(glow::FRONT_AND_BACK, glow::LINE);
                        gl.uniform_1_i32(loc_mode.as_ref(), 1);
                        gl.disable(glow::BLEND);
                        gl.depth_mask(true);
                    } else {
                        gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
                        let mode_id = match settings.mode {
                            RenderMode::Normals => 2,
                            _ => 0,
                        };
                        gl.uniform_1_i32(loc_mode.as_ref(), mode_id);
                        if alpha_pass {
                            gl.enable(glow::BLEND);
                            gl.blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);
                            gl.depth_mask(false);
                        } else {
                            gl.disable(glow::BLEND);
                            gl.depth_mask(true);
                        }
                    }

                    for sm in &self.submeshes {
                        if !wire_override && sm.has_alpha != alpha_pass {
                            continue;
                        }
                        let use_tex = settings.show_textures
                            && !matches!(settings.mode, RenderMode::Solid | RenderMode::Normals)
                            && sm.texture.is_some();
                        gl.active_texture(glow::TEXTURE0);
                        gl.bind_texture(
                            glow::TEXTURE_2D,
                            if use_tex { sm.texture } else { self.white_tex },
                        );
                        gl.uniform_1_i32(loc_use_tex.as_ref(), if use_tex { 1 } else { 0 });
                        gl.uniform_4_f32_slice(loc_base.as_ref(), &sm.base_color);
                        gl.uniform_1_f32(loc_spec.as_ref(), sm.specular);
                        gl.bind_vertex_array(Some(sm.vao));
                        gl.draw_elements(glow::TRIANGLES, sm.index_count, glow::UNSIGNED_INT, 0);
                    }
                    gl.depth_mask(true);
                    gl.disable(glow::BLEND);
                };

                match settings.mode {
                    RenderMode::Wireframe => draw_pass(false, true),
                    RenderMode::TexturedWire => {
                        draw_pass(false, false);
                        draw_pass(true, false);
                        gl.enable(glow::POLYGON_OFFSET_LINE);
                        gl.polygon_offset(-1.0, -1.0);
                        draw_pass(false, true);
                        gl.disable(glow::POLYGON_OFFSET_LINE);
                    }
                    _ => {
                        draw_pass(false, false);
                        draw_pass(true, false);
                    }
                }
            }

            // Optional screenshot capture
            if let Some(ref path) = settings.pending_screenshot {
                if viewport_w > 0 && viewport_h > 0 {
                    let w = viewport_w as usize;
                    let h = viewport_h as usize;
                    let mut buf = vec![0u8; w * h * 4];
                    gl.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
                    gl.read_pixels(
                        viewport_x,
                        viewport_y,
                        viewport_w,
                        viewport_h,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelPackData::Slice(Some(&mut buf)),
                    );
                    let row_bytes = w * 4;
                    for y in 0..h / 2 {
                        let top = y * row_bytes;
                        let bot = (h - 1 - y) * row_bytes;
                        for x in 0..row_bytes {
                            buf.swap(top + x, bot + x);
                        }
                    }
                    self.last_screenshot_status = Some(
                        crate::export::save_rgba_png(&buf, w as u32, h as u32, path)
                            .map(|_| format!("Ekran görüntüsü kaydedildi: {}", path.display())),
                    );
                }
            }

            // Restore clean GL state for egui_glow
            gl.polygon_mode(glow::FRONT_AND_BACK, glow::FILL);
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.disable(glow::BLEND);
            gl.depth_mask(true);
            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.use_program(None);
        }
    }
}
