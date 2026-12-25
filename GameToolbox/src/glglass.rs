//! 整窗统一透明度后处理（OpenGL）：
//!
//! egui 默认只能逐 shape 调透明度，卡片叠卡片会越叠越不透明，做不到「整个工具箱一个透明度」。
//! 这里在 egui 绘制完所有图层（包括弹窗 / 录制遮罩 / toast）之后，用一次全屏绘制把
//! framebuffer 的 RGB 与 Alpha 同时乘以不透明度系数（blend: ZERO, SRC_ALPHA），
//! 再交给 DWM Acrylic 合成。效果就是整个工具箱（文字、卡片、边框、导航栏）统一透明，
//! 并且只多一个极小的着色器 / VBO，不建离屏纹理、不建线程，几乎不增内存。

use eframe::egui_glow::ShaderVersion;
use eframe::glow::{self, HasContext as _};

pub struct GlassGl {
    program: glow::Program,
    vao: Option<glow::VertexArray>,
    vbo: glow::Buffer,
    a_pos: u32,
    u_opacity: Option<glow::UniformLocation>,
    use_vao: bool,
}

unsafe fn compile(gl: &glow::Context, ty: u32, src: &str) -> Option<glow::Shader> {
    let s = gl.create_shader(ty).ok()?;
    gl.shader_source(s, src);
    gl.compile_shader(s);
    if gl.get_shader_compile_status(s) {
        Some(s)
    } else {
        gl.delete_shader(s);
        None
    }
}

fn supports_vao(gl: &glow::Context) -> bool {
    let v = unsafe { gl.get_parameter_string(glow::VERSION) };
    if v.contains("OpenGL ES 2") || v.starts_with('2') {
        let ext = gl.supported_extensions();
        ext.contains("GL_ARB_vertex_array_object")
            || ext.contains("ARB_vertex_array_object")
            || ext.contains("GL_OES_vertex_array_object")
            || ext.contains("OES_vertex_array_object")
    } else {
        true
    }
}

impl GlassGl {
    pub fn new(gl: &glow::Context) -> Option<Self> {
        unsafe {
            let sv = ShaderVersion::get(gl);
            let decl = sv.version_declaration();
            let new_if = sv.is_new_shader_interface();
            let es = matches!(sv, ShaderVersion::Es100 | ShaderVersion::Es300);
            let prec = if es { "precision mediump float;\n" } else { "" };

            let vs = if new_if {
                format!(
                    "{decl}in vec2 a_pos;\nvoid main() {{ gl_Position = vec4(a_pos, 0.0, 1.0); }}\n"
                )
            } else {
                format!(
                    "{decl}attribute vec2 a_pos;\nvoid main() {{ gl_Position = vec4(a_pos, 0.0, 1.0); }}\n"
                )
            };
            let fs = if new_if {
                format!(
                    "{decl}{prec}uniform float u_opacity;\nout vec4 o_color;\nvoid main() {{ o_color = vec4(0.0, 0.0, 0.0, u_opacity); }}\n"
                )
            } else {
                format!(
                    "{decl}{prec}uniform float u_opacity;\nvoid main() {{ gl_FragColor = vec4(0.0, 0.0, 0.0, u_opacity); }}\n"
                )
            };

            let vert = compile(gl, glow::VERTEX_SHADER, &vs)?;
            let frag = match compile(gl, glow::FRAGMENT_SHADER, &fs) {
                Some(f) => f,
                None => {
                    gl.delete_shader(vert);
                    return None;
                }
            };
            let program = match gl.create_program() {
                Ok(p) => p,
                Err(_) => {
                    gl.delete_shader(vert);
                    gl.delete_shader(frag);
                    return None;
                }
            };
            gl.attach_shader(program, vert);
            gl.attach_shader(program, frag);
            gl.link_program(program);
            let linked = gl.get_program_link_status(program);
            gl.detach_shader(program, vert);
            gl.detach_shader(program, frag);
            gl.delete_shader(vert);
            gl.delete_shader(frag);
            if !linked {
                gl.delete_program(program);
                return None;
            }
            let a_pos = gl.get_attrib_location(program, "a_pos")?;
            let u_opacity = gl.get_uniform_location(program, "u_opacity");

            let vbo = gl.create_buffer().ok()?;
            // 覆盖全屏的大三角形，顶点直接是 NDC
            let tris: [f32; 6] = [-1.0, -1.0, 3.0, -1.0, -1.0, 3.0];
            let mut bytes = [0u8; 24];
            for (i, v) in tris.iter().enumerate() {
                bytes[i * 4..i * 4 + 4].copy_from_slice(&v.to_ne_bytes());
            }
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));
            gl.buffer_data_u8_slice(glow::ARRAY_BUFFER, &bytes, glow::STATIC_DRAW);

            let use_vao = supports_vao(gl);
            let vao = if use_vao {
                match gl.create_vertex_array() {
                    Ok(va) => {
                        gl.bind_vertex_array(Some(va));
                        gl.vertex_attrib_pointer_f32(a_pos, 2, glow::FLOAT, false, 0, 0);
                        gl.enable_vertex_attrib_array(a_pos);
                        gl.bind_vertex_array(None);
                        Some(va)
                    }
                    Err(_) => None,
                }
            } else {
                None
            };
            gl.bind_buffer(glow::ARRAY_BUFFER, None);

            Some(Self {
                program,
                vao,
                vbo,
                a_pos,
                u_opacity,
                use_vao: vao.is_some(),
            })
        }
    }

    /// 把当前 framebuffer 的 RGB 与 Alpha 同时乘以 opacity（0..=1）。
    pub fn paint(&self, gl: &glow::Context, opacity: f32) {
        unsafe {
            gl.use_program(Some(self.program));
            gl.disable(glow::DEPTH_TEST);
            gl.disable(glow::CULL_FACE);
            gl.enable(glow::BLEND);
            gl.blend_equation(glow::FUNC_ADD);
            gl.blend_func_separate(
                glow::ZERO,
                glow::SRC_ALPHA,
                glow::ZERO,
                glow::SRC_ALPHA,
            );
            gl.uniform_1_f32(self.u_opacity.as_ref(), opacity.clamp(0.0, 1.0));

            if self.use_vao {
                gl.bind_vertex_array(self.vao);
            } else {
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));
                gl.vertex_attrib_pointer_f32(self.a_pos, 2, glow::FLOAT, false, 0, 0);
                gl.enable_vertex_attrib_array(self.a_pos);
            }
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
            if !self.use_vao {
                gl.bind_buffer(glow::ARRAY_BUFFER, None);
                gl.disable_vertex_attrib_array(self.a_pos);
            }
        }
    }
}