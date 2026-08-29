use glow::HasContext;
use picogpu_core::*;
use std::mem::ManuallyDrop;
use std::ops::Deref;

pub unsafe fn apply_pipeline(gl: &glow::Context, pipeline: &super::Pipeline) {
    unsafe {
        gl.use_program(Some(pipeline.shader.program));
        gl.bind_vertex_array(Some(pipeline.vertex_array));

        // color blend
        if pipeline.color_blend == BlendMode::OVERWRITE {
            gl.disable(glow::BLEND);
            gl.color_mask(true, true, true, true);
        } else if pipeline.color_blend == BlendMode::DISCARD {
            gl.disable(glow::BLEND);
            gl.color_mask(false, false, false, false);
        } else {
            gl.enable(glow::BLEND);
            gl.color_mask(true, true, true, true);
            gl.blend_func_separate(
                blend_factor(pipeline.color_blend.color_src),
                blend_factor(pipeline.color_blend.color_dst),
                blend_factor(pipeline.color_blend.alpha_src),
                blend_factor(pipeline.color_blend.alpha_dst),
            );
            gl.blend_equation_separate(
                blend_op(pipeline.color_blend.color_op),
                blend_op(pipeline.color_blend.alpha_op),
            );
        }

        // depth
        gl.depth_mask(pipeline.depth_write);
        if pipeline.depth_test == CompareFn::Always {
            gl.disable(glow::DEPTH_TEST);
        } else {
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(compare_fn(pipeline.depth_test));
        }

        // cull
        gl.front_face(glow::CCW); // we always use ccw winding for front cases, the api only operates in terms of winding direction, not front/back
        match (pipeline.cull_ccw, pipeline.cull_cw) {
            (true, true) => {
                gl.enable(glow::CULL_FACE);
                gl.cull_face(glow::FRONT_AND_BACK);
            }
            (true, false) => {
                gl.enable(glow::CULL_FACE);
                gl.cull_face(glow::BACK);
            }
            (false, true) => {
                gl.enable(glow::CULL_FACE);
                gl.cull_face(glow::FRONT);
            }
            (false, false) => gl.disable(glow::CULL_FACE),
        }

        // stencil
        if (pipeline.stencil_cw, pipeline.stencil_ccw) == Default::default() {
            gl.disable(glow::STENCIL_TEST);
        } else {
            gl.enable(glow::STENCIL_TEST);
            gl.front_face(glow::CCW);

            gl.stencil_func_separate(
                glow::FRONT,
                compare_fn(pipeline.stencil_ccw.compare),
                pipeline.stencil_ccw.reference as i32,
                pipeline.stencil_ccw.mask as u32,
            );
            gl.stencil_op_separate(
                glow::FRONT,
                stencil_op(pipeline.stencil_ccw.fail_op),
                stencil_op(pipeline.stencil_ccw.depth_fail_op),
                stencil_op(pipeline.stencil_ccw.pass_op),
            );
            gl.stencil_func_separate(
                glow::BACK,
                compare_fn(pipeline.stencil_cw.compare),
                pipeline.stencil_cw.reference as i32,
                pipeline.stencil_cw.mask as u32,
            );
            gl.stencil_op_separate(
                glow::BACK,
                stencil_op(pipeline.stencil_cw.fail_op),
                stencil_op(pipeline.stencil_cw.depth_fail_op),
                stencil_op(pipeline.stencil_cw.pass_op),
            );
        }
    }
}

pub fn blend_factor(blend: BlendFactor) -> u32 {
    match blend {
        BlendFactor::Zero => glow::ZERO,
        BlendFactor::One => glow::ONE,
        BlendFactor::SrcColor => glow::SRC_COLOR,
        BlendFactor::OneMinusSrcColor => glow::ONE_MINUS_SRC_COLOR,
        BlendFactor::DstColor => glow::DST_COLOR,
        BlendFactor::OneMinusDstColor => glow::ONE_MINUS_DST_COLOR,
        BlendFactor::SrcAlpha => glow::SRC_ALPHA,
        BlendFactor::OneMinusSrcAlpha => glow::ONE_MINUS_SRC_ALPHA,
        BlendFactor::DstAlpha => glow::DST_ALPHA,
        BlendFactor::OneMinusDstAlpha => glow::ONE_MINUS_DST_ALPHA,
    }
}

pub fn blend_op(op: BlendOp) -> u32 {
    match op {
        BlendOp::Add => glow::FUNC_ADD,
        BlendOp::Subtract => glow::FUNC_SUBTRACT,
        BlendOp::ReverseSubtract => glow::FUNC_REVERSE_SUBTRACT,
        BlendOp::Min => glow::MIN,
        BlendOp::Max => glow::MAX,
    }
}

pub fn stencil_op(op: StencilOp) -> u32 {
    match op {
        StencilOp::Keep => glow::KEEP,
        StencilOp::Zero => glow::ZERO,
        StencilOp::Replace => glow::REPLACE,
        StencilOp::IncrementClamp => glow::INCR,
        StencilOp::DecrementClamp => glow::DECR,
        StencilOp::Invert => glow::INVERT,
        StencilOp::IncrementWrap => glow::INCR_WRAP,
        StencilOp::DecrementWrap => glow::DECR_WRAP,
    }
}

pub fn compare_fn(compare: CompareFn) -> u32 {
    match compare {
        CompareFn::Never => glow::NEVER,
        CompareFn::Less => glow::LESS,
        CompareFn::Equal => glow::EQUAL,
        CompareFn::LessEqual => glow::LEQUAL,
        CompareFn::Greater => glow::GREATER,
        CompareFn::NotEqual => glow::NOTEQUAL,
        CompareFn::GreaterEqual => glow::GEQUAL,
        CompareFn::Always => glow::ALWAYS,
    }
}

pub fn texture_wrap(wrap: TextureWrap) -> u32 {
    match wrap {
        TextureWrap::Repeat => glow::REPEAT,
        TextureWrap::Mirror => glow::MIRRORED_REPEAT,
        TextureWrap::Clamp => glow::CLAMP_TO_EDGE,
        TextureWrap::Border => glow::CLAMP_TO_BORDER,
    }
}

pub fn color_format(format: TextureFormat) -> (u32, u32, u32) {
    match format {
        TextureFormat::R8 => (glow::RED, glow::UNSIGNED_BYTE, glow::R8),
        TextureFormat::RGBA8 => (glow::RGBA, glow::UNSIGNED_BYTE, glow::RGBA8),
        TextureFormat::BGRA8 => (glow::BGRA, glow::UNSIGNED_BYTE, glow::RGBA8),
        TextureFormat::R8S => (glow::RED, glow::BYTE, glow::R8_SNORM),
        TextureFormat::R16S => (glow::RED, glow::SHORT, glow::R16_SNORM),
        TextureFormat::R32F => (glow::RED, glow::FLOAT, glow::R32F),
        TextureFormat::RG32F => (glow::RG, glow::FLOAT, glow::RG32F),
    }
}

pub fn depth_stencil_format(depth: Option<DepthFormat>, stencil: Option<StencilFormat>) -> Option<(u32, u32)> {
    Some(match (depth, stencil) {
        (Some(DepthFormat::D24), Some(StencilFormat::S8)) => (glow::DEPTH24_STENCIL8, glow::DEPTH_STENCIL_ATTACHMENT),
        (Some(DepthFormat::D32F), Some(StencilFormat::S8)) => (glow::DEPTH32F_STENCIL8, glow::DEPTH_STENCIL_ATTACHMENT),
        (Some(DepthFormat::D24), None) => (glow::DEPTH24_STENCIL8, glow::DEPTH_ATTACHMENT),
        (Some(DepthFormat::D32F), None) => (glow::DEPTH32F_STENCIL8, glow::DEPTH_ATTACHMENT),
        // we use a combined depth/stencil format for stencil-only attachments since OpenGL doesn't support stencil-only
        // renderbuffers up until OpenGL 4.3
        (None, Some(StencilFormat::S8)) => (glow::DEPTH24_STENCIL8, glow::DEPTH_STENCIL_ATTACHMENT),
        (None, None) => return None,
    })
}

pub fn buffer_target(role: BufferRole) -> u32 {
    match role {
        BufferRole::Uniform => glow::UNIFORM_BUFFER,
        BufferRole::Storage => glow::SHADER_STORAGE_BUFFER,
        BufferRole::Staging => glow::COPY_WRITE_BUFFER,
    }
}

// TODO: idk this is stupid
pub fn buffer_hint(writable: bool, readable: bool) -> u32 {
    if writable {
        glow::DYNAMIC_DRAW
    } else if readable {
        glow::DYNAMIC_READ
    } else {
        glow::STATIC_COPY
    }
}

pub fn query_target(query: QueryType) -> u32 {
    match query {
        QueryType::Elapsed => glow::TIME_ELAPSED,
        QueryType::Primitives => glow::PRIMITIVES_GENERATED,
        QueryType::Occlusion(OcclusionTest::Samples) => glow::SAMPLES_PASSED,
        QueryType::Occlusion(OcclusionTest::Exact) => glow::ANY_SAMPLES_PASSED,
        QueryType::Occlusion(OcclusionTest::Conservative) => glow::ANY_SAMPLES_PASSED_CONSERVATIVE,
    }
}

pub struct DisposeOnDrop<T, F: FnOnce(T)>(ManuallyDrop<(T, F)>);

impl<T, F: FnOnce(T)> DisposeOnDrop<T, F> {
    pub fn new(value: T, dispose_fn: F) -> Self {
        Self(ManuallyDrop::new((value, dispose_fn)))
    }

    pub fn take(mut self) -> T {
        let value = unsafe { ManuallyDrop::take(&mut self.0).0 };
        core::mem::forget(self);
        value
    }
}

impl<T, F: FnOnce(T)> Deref for DisposeOnDrop<T, F> {
    type Target = T;

    fn deref(&self) -> &Self::Target {
        &self.0.0
    }
}

impl<T, F: FnOnce(T)> Drop for DisposeOnDrop<T, F> {
    fn drop(&mut self) {
        unsafe {
            let (value, dispose) = ManuallyDrop::take(&mut self.0);
            dispose(value);
        }
    }
}

pub mod features {
    use crate::{BufferRole, ShaderFormat};
    use glow::HasContext;
    use std::ffi::{CStr, c_void};

    /// A list of OpenGL features/limits/extensions supported.
    pub struct GlFeatures {
        pub version: glow::Version,
        pub uniform_buffers: bool,
        pub storage_buffers: bool,

        pub debug_callback: bool,
        pub fence_sync_objects: bool,

        pub query_time_elapsed: bool,
        pub query_occlusion: bool,
        pub query_occlusion_conservative: bool,
        pub query_samples_primitives: bool,
        pub query_u64_result: bool,

        pub max_uniform_size: u32,
        pub max_texture_size: u32,
        pub max_framebuffer_size: u32,
        pub max_framebuffer_msaa: u32,
        pub max_framebuffer_outputs: u32,
        pub max_uniform_buffer_size: u32,
        pub max_storage_buffer_size: u32,
        pub max_texture_image_units: u32,
        pub max_uniform_buffer_bindings: u32,
        pub max_storage_buffer_bindings: u32,
        pub uniform_buffer_offset_alignment: u32,
        pub storage_buffer_offset_alignment: u32,
    }

    impl GlFeatures {
        /// Check if the OpenGL context is valid by checking for presence of certain functions and
        /// values.
        pub unsafe fn is_context_valid(loader: &mut dyn FnMut(&CStr) -> *const c_void) -> bool {
            unsafe {
                let gl_get_string = loader(c"glGetString");
                if gl_get_string.addr() < 8 || gl_get_string.addr() == usize::MAX {
                    return false;
                }

                let gl_get_string: extern "system" fn(u32) -> *const i8 = core::mem::transmute(gl_get_string.addr());
                let version_string = gl_get_string(glow::VERSION);
                if version_string.addr() < 8 || version_string.addr() == usize::MAX {
                    return false;
                }

                true
            }
        }

        /// Query the OpenGL context for supported features and limits.
        ///
        /// Returns `None` if the context is too old to support the minimum required features.
        pub unsafe fn from_context(gl: &glow::Context) -> Option<Self> {
            unsafe {
                let version = gl.version();
                let extensions = gl.supported_extensions();

                let baseline_support = !version.is_embedded && (version.major, version.minor) >= (3, 0)
                    || version.is_embedded && (version.major, version.minor) >= (2, 0);
                let uniform_buffers = !version.is_embedded && (version.major, version.minor) >= (3, 1)
                    || version.is_embedded && (version.major, version.minor) >= (3, 0)
                    || extensions.contains("GL_ARB_uniform_buffer_object");
                let storage_buffers = !version.is_embedded && (version.major, version.minor) >= (4, 3)
                    || version.is_embedded && (version.major, version.minor) >= (3, 1)
                    || extensions.contains("GL_ARB_shader_storage_buffer_object");
                let fence_sync_objects = !version.is_embedded && (version.major, version.minor) >= (3, 2)
                    || version.is_embedded && (version.major, version.minor) >= (3, 0)
                    || extensions.contains("GL_ARB_sync");
                let debug_callback = !version.is_embedded && (version.major, version.minor) >= (4, 3)
                    || extensions.contains("GL_ARB_debug_output")
                    || extensions.contains("GL_KHR_debug");

                let query_samples_primitives = !version.is_embedded && (version.major, version.minor) >= (3, 0);
                let query_time_elapsed = !version.is_embedded && (version.major, version.minor) >= (3, 3)
                    || extensions.contains("GL_ARB_timer_query");
                let query_occlusion = !version.is_embedded && (version.major, version.minor) >= (3, 3)
                    || version.is_embedded && (version.major, version.minor) >= (3, 0)
                    || extensions.contains("GL_ARB_occlusion_query2");
                let query_occlusion_conservative = !version.is_embedded && (version.major, version.minor) >= (4, 3)
                    || version.is_embedded && (version.major, version.minor) >= (3, 0);
                let query_u64_result = !version.is_embedded && (version.major, version.minor) >= (3, 3);

                let max_texture_size = gl.get_parameter_i32(glow::MAX_TEXTURE_SIZE) as u32;
                let max_renderbuffer_size = gl.get_parameter_i32(glow::MAX_RENDERBUFFER_SIZE) as u32;
                let max_color_attachments = gl.get_parameter_i32(glow::MAX_COLOR_ATTACHMENTS) as u32;
                let max_draw_buffers = gl.get_parameter_i32(glow::MAX_DRAW_BUFFERS) as u32;

                if !baseline_support {
                    return None;
                }

                Some(GlFeatures {
                    version: version.clone(),
                    uniform_buffers,
                    storage_buffers,

                    fence_sync_objects,
                    debug_callback,

                    query_samples_primitives,
                    query_time_elapsed,
                    query_occlusion,
                    query_occlusion_conservative,
                    query_u64_result,

                    max_texture_size,
                    max_texture_image_units: gl.get_parameter_i32(glow::MAX_TEXTURE_IMAGE_UNITS) as u32,

                    max_framebuffer_outputs: max_color_attachments.min(max_draw_buffers),
                    max_framebuffer_size: max_texture_size.min(max_renderbuffer_size),
                    max_framebuffer_msaa: gl.get_parameter_i32(glow::MAX_SAMPLES) as u32,

                    max_uniform_buffer_size: if uniform_buffers {
                        gl.get_parameter_i32(glow::MAX_UNIFORM_BLOCK_SIZE) as u32
                    } else {
                        0
                    },

                    max_uniform_buffer_bindings: if uniform_buffers {
                        let vertex = gl.get_parameter_i32(glow::MAX_VERTEX_UNIFORM_BLOCKS) as u32;
                        let fragment = gl.get_parameter_i32(glow::MAX_FRAGMENT_UNIFORM_BLOCKS) as u32;
                        vertex.min(fragment)
                    } else {
                        0
                    },

                    uniform_buffer_offset_alignment: if uniform_buffers {
                        gl.get_parameter_i32(glow::UNIFORM_BUFFER_OFFSET_ALIGNMENT) as u32
                    } else {
                        1
                    },

                    max_storage_buffer_size: if storage_buffers {
                        gl.get_parameter_i32(glow::MAX_SHADER_STORAGE_BLOCK_SIZE) as u32
                    } else {
                        0
                    },

                    max_storage_buffer_bindings: if storage_buffers {
                        let vertex = gl.get_parameter_i32(glow::MAX_VERTEX_SHADER_STORAGE_BLOCKS) as u32;
                        let fragment = gl.get_parameter_i32(glow::MAX_FRAGMENT_SHADER_STORAGE_BLOCKS) as u32;
                        vertex.min(fragment)
                    } else {
                        0
                    },

                    storage_buffer_offset_alignment: if storage_buffers {
                        gl.get_parameter_i32(glow::SHADER_STORAGE_BUFFER_OFFSET_ALIGNMENT) as u32
                    } else {
                        1
                    },

                    max_uniform_size: {
                        let vertex = gl.get_parameter_i32(glow::MAX_VERTEX_UNIFORM_COMPONENTS) as u32;
                        let fragment = gl.get_parameter_i32(glow::MAX_FRAGMENT_UNIFORM_COMPONENTS) as u32;
                        vertex.min(fragment).saturating_mul(4)
                    },
                })
            }
        }

        /// Maximum buffer size for the given role.
        pub fn max_buffer_size(&self, role: BufferRole) -> u32 {
            match role {
                BufferRole::Uniform => self.max_uniform_buffer_size,
                BufferRole::Storage => self.max_storage_buffer_size,
                BufferRole::Staging => u32::MAX,
            }
        }

        /// Buffer alignment for the given role.
        pub fn buffer_alignment(&self, role: BufferRole) -> u32 {
            match role {
                BufferRole::Uniform => self.uniform_buffer_offset_alignment,
                BufferRole::Storage => self.storage_buffer_offset_alignment,
                BufferRole::Staging => 1,
            }
        }

        /// Maximum supported GLSL version.
        pub fn glsl_version(&self) -> ShaderFormat {
            if self.version.is_embedded {
                let glsl = match (self.version.major, self.version.minor) {
                    v if v >= (3, 0) => self.version.major * 100 + self.version.minor * 10,
                    _ => 100,
                };

                ShaderFormat::Gles(glsl)
            } else {
                let glsl = match (self.version.major, self.version.minor) {
                    v if v >= (3, 3) => self.version.major * 100 + self.version.minor * 10,
                    v if v >= (3, 2) => 150,
                    v if v >= (3, 1) => 140,
                    v if v >= (3, 0) => 130,
                    v if v >= (2, 1) => 120,
                    v if v >= (2, 0) => 110,
                    _ => 100,
                };

                ShaderFormat::Glsl(glsl)
            }
        }
    }
}

pub mod uniforms {
    use glow::HasContext;
    use picogpu_core::Error;
    use std::mem::size_of;

    pub type UniformUploadFn = unsafe fn(&glow::Context, glow::NativeUniformLocation, &[u8]);

    /// A uniform of a shader program. Used for "implementing" push-constants in OpenGL.
    #[derive(Debug, Clone, Copy)]
    pub struct ProgramUniform {
        pub start: u32,
        pub end: u32,

        pub location: glow::NativeUniformLocation,
        pub upload: UniformUploadFn,
    }

    impl ProgramUniform {
        /// Query a list of uniforms to use as push constants for a shader program.
        pub unsafe fn prepare(
            gl: &glow::Context,
            program: glow::Program,
            uniforms: &[(u32, &str)],
        ) -> Result<Vec<Self>, Error> {
            let indices =
                unsafe { gl.get_uniform_indices(program, &uniforms.iter().map(|(_, name)| *name).collect::<Vec<_>>()) };

            uniforms
                .iter()
                .zip(indices)
                .filter_map(|((offset, name), index)| unsafe {
                    let index = index?;

                    let info = gl.get_active_uniform(program, index)?;
                    let location = gl.get_uniform_location(program, name)?;

                    if offset % 4 != 0 {
                        return Some(Err(Error::UnsupportedFeature));
                    }

                    let size = match element_size_for(info.utype) {
                        Some(size) => size,
                        None => return Some(Err(Error::UnsupportedFeature)),
                    };

                    let upload = create_upload_fn_for(info.utype);

                    Some(Ok(ProgramUniform {
                        start: *offset,
                        end: offset + size,
                        location,
                        upload,
                    }))
                })
                .collect()
        }
    }

    /// Get size for a single element of the given uniform type.
    ///
    /// Returns `None` if the type is unsupported.
    fn element_size_for(utype: u32) -> Option<u32> {
        match utype {
            glow::FLOAT | glow::INT | glow::UNSIGNED_INT => Some(4),
            glow::FLOAT_VEC2 | glow::INT_VEC2 | glow::UNSIGNED_INT_VEC2 => Some(8),
            glow::FLOAT_VEC3 | glow::INT_VEC3 | glow::UNSIGNED_INT_VEC3 => Some(12),
            glow::FLOAT_VEC4 | glow::INT_VEC4 | glow::UNSIGNED_INT_VEC4 => Some(16),
            glow::FLOAT_MAT2 => Some(16),
            glow::FLOAT_MAT2x3 | glow::FLOAT_MAT3x2 => Some(24),
            glow::FLOAT_MAT2x4 | glow::FLOAT_MAT4x2 => Some(32),
            glow::FLOAT_MAT3 => Some(36),
            glow::FLOAT_MAT3x4 | glow::FLOAT_MAT4x3 => Some(48),
            glow::FLOAT_MAT4 => Some(64),
            _ => None,
        }
    }

    /// Get the uploader function for the given uniform type.
    fn create_upload_fn_for(utype: u32) -> UniformUploadFn {
        #[inline(always)]
        unsafe fn transmute_slice<T>(data: &[u8]) -> &[T] {
            debug_assert!(data.as_ptr().cast::<T>().is_aligned());
            debug_assert!(data.len().is_multiple_of(size_of::<T>()));
            unsafe { std::slice::from_raw_parts(data.as_ptr() as *const T, data.len() / size_of::<T>()) }
        }

        match utype {
            glow::FLOAT => |gl, location, data| unsafe {
                gl.uniform_1_f32_slice(Some(&location), transmute_slice::<f32>(data));
            },
            glow::FLOAT_VEC2 => |gl, location, data| unsafe {
                gl.uniform_2_f32_slice(Some(&location), transmute_slice::<f32>(data));
            },
            glow::FLOAT_VEC3 => |gl, location, data| unsafe {
                gl.uniform_3_f32_slice(Some(&location), transmute_slice::<f32>(data));
            },
            glow::FLOAT_VEC4 => |gl, location, data| unsafe {
                gl.uniform_4_f32_slice(Some(&location), transmute_slice::<f32>(data));
            },
            glow::INT => |gl, location, data| unsafe {
                gl.uniform_1_i32_slice(Some(&location), transmute_slice::<i32>(data));
            },
            glow::INT_VEC2 => |gl, location, data| unsafe {
                gl.uniform_2_i32_slice(Some(&location), transmute_slice::<i32>(data));
            },
            glow::INT_VEC3 => |gl, location, data| unsafe {
                gl.uniform_3_i32_slice(Some(&location), transmute_slice::<i32>(data));
            },
            glow::INT_VEC4 => |gl, location, data| unsafe {
                gl.uniform_4_i32_slice(Some(&location), transmute_slice::<i32>(data));
            },
            glow::UNSIGNED_INT => |gl, location, data| unsafe {
                gl.uniform_1_u32_slice(Some(&location), transmute_slice::<u32>(data));
            },
            glow::UNSIGNED_INT_VEC2 => |gl, location, data| unsafe {
                gl.uniform_2_u32_slice(Some(&location), transmute_slice::<u32>(data));
            },
            glow::UNSIGNED_INT_VEC3 => |gl, location, data| unsafe {
                gl.uniform_3_u32_slice(Some(&location), transmute_slice::<u32>(data));
            },
            glow::UNSIGNED_INT_VEC4 => |gl, location, data| unsafe {
                gl.uniform_4_u32_slice(Some(&location), transmute_slice::<u32>(data));
            },
            glow::FLOAT_MAT2 => |gl, location, data| unsafe {
                gl.uniform_matrix_2_f32_slice(Some(&location), false, transmute_slice::<f32>(data));
            },
            glow::FLOAT_MAT2x3 => |gl, location, data| unsafe {
                gl.uniform_matrix_2x3_f32_slice(Some(&location), false, transmute_slice::<f32>(data));
            },
            glow::FLOAT_MAT2x4 => |gl, location, data| unsafe {
                gl.uniform_matrix_2x4_f32_slice(Some(&location), false, transmute_slice::<f32>(data));
            },
            glow::FLOAT_MAT3 => |gl, location, data| unsafe {
                gl.uniform_matrix_3_f32_slice(Some(&location), false, transmute_slice::<f32>(data));
            },
            glow::FLOAT_MAT3x2 => |gl, location, data| unsafe {
                gl.uniform_matrix_3x2_f32_slice(Some(&location), false, transmute_slice::<f32>(data));
            },
            glow::FLOAT_MAT3x4 => |gl, location, data| unsafe {
                gl.uniform_matrix_3x4_f32_slice(Some(&location), false, transmute_slice::<f32>(data));
            },
            glow::FLOAT_MAT4 => |gl, location, data| unsafe {
                gl.uniform_matrix_4_f32_slice(Some(&location), false, transmute_slice::<f32>(data));
            },
            glow::FLOAT_MAT4x2 => |gl, location, data| unsafe {
                gl.uniform_matrix_4x2_f32_slice(Some(&location), false, transmute_slice::<f32>(data));
            },
            glow::FLOAT_MAT4x3 => |gl, location, data| unsafe {
                gl.uniform_matrix_4x3_f32_slice(Some(&location), false, transmute_slice::<f32>(data));
            },
            _ => unreachable!(),
        }
    }
}

pub mod bindings {
    use glow::HasContext;
    use picogpu_core::{BufferRole, Error};

    /// A single binding of a shader program (a buffer, a texture, or unbound).
    #[derive(Debug, Clone, Copy)]
    pub enum ProgramBinding {
        /// The binding is unbound (not used by the shader program).
        Unbound,
        /// The binding is a buffer (uniform or storage).
        Buffer { index: u32, size: u32, role: BufferRole },
        /// The binding is a 2D sampler.
        Texture2D { index: u32 },
    }

    impl ProgramBinding {
        /// Query a list of bindings for a shader program and set-up the texture bindings for
        /// sampler uniforms.
        pub unsafe fn prepare(
            gl: &glow::Context,
            features: &super::features::GlFeatures,
            program: glow::Program,
            bindings: &[&str],
        ) -> Result<Vec<Self>, Error> {
            let mut texture_index = 0;
            let mut uniform_index = 0;
            let mut storage_index = 0;

            // needed so we can set uniforms for texture bindings
            unsafe {
                gl.use_program(Some(program));
            }

            bindings
                .iter()
                .enumerate()
                .map(|(i, binding)| unsafe {
                    if features.uniform_buffers
                        && let Some(index) = gl.get_uniform_block_index(program, binding)
                    {
                        if uniform_index >= features.max_uniform_buffer_bindings {
                            return Err(Error::UnsupportedBinding(i));
                        }

                        uniform_index += 1;

                        let size =
                            gl.get_active_uniform_block_parameter_i32(program, index, glow::UNIFORM_BLOCK_DATA_SIZE)
                                as u32;

                        return Ok(Self::Buffer {
                            index,
                            size,
                            role: BufferRole::Uniform,
                        });
                    }

                    if features.storage_buffers
                        && let Some(index) = gl.get_shader_storage_block_index(program, binding)
                    {
                        if storage_index >= features.max_storage_buffer_bindings {
                            return Err(Error::UnsupportedBinding(i));
                        }

                        storage_index += 1;

                        let data = gl.get_program_resource_i32(
                            program,
                            glow::SHADER_STORAGE_BLOCK,
                            index,
                            &[glow::BUFFER_DATA_SIZE],
                        );

                        return Ok(Self::Buffer {
                            index,
                            size: data.first().copied().unwrap_or(0) as u32,
                            role: BufferRole::Storage,
                        });
                    }

                    if let Some(Some(index)) = gl.get_uniform_indices(program, &[binding]).first()
                        && let Some(info) = gl.get_active_uniform(program, *index)
                        && let Some(location) = gl.get_uniform_location(program, binding)
                        && info.utype == glow::SAMPLER_2D
                    {
                        let index = {
                            let index = texture_index;
                            texture_index += 1;
                            index
                        };

                        if index >= features.max_texture_image_units {
                            return Err(Error::UnsupportedBinding(i));
                        }

                        gl.uniform_1_i32(Some(&location), index as i32);
                        return Ok(Self::Texture2D { index });
                    }

                    Ok(Self::Unbound)
                })
                .collect()
        }
    }
}

pub mod framebuffer {
    use super::DisposeOnDrop;
    use glow::HasContext;
    use picogpu_core::Error;

    #[derive(Debug, Clone, Copy)]
    pub enum FramebufferStorage {
        Texture { texture: glow::Texture },
        Renderbuffer { renderbuffer: glow::Renderbuffer },
    }

    impl FramebufferStorage {
        #[allow(clippy::too_many_arguments)]
        pub fn create(
            gl: &glow::Context,
            attachment: u32,
            format: u32,
            data_type: u32,
            internal_format: u32,
            width: u32,
            height: u32,
            samples: u32,
            bindable: bool,
        ) -> Result<Self, Error> {
            unsafe {
                if bindable {
                    let texture = DisposeOnDrop::new(gl.create_texture().map_err(Error::Internal)?, |obj| {
                        gl.delete_texture(obj)
                    });

                    gl.bind_texture(glow::TEXTURE_2D, Some(*texture));

                    if samples > 1 {
                        gl.tex_image_2d_multisample(
                            glow::TEXTURE_2D,
                            samples as i32,
                            internal_format as i32,
                            width as i32,
                            height as i32,
                            false,
                        );
                    } else {
                        gl.tex_image_2d(
                            glow::TEXTURE_2D,
                            0,
                            internal_format as i32,
                            width as i32,
                            height as i32,
                            0,
                            format,
                            data_type,
                            glow::PixelUnpackData::Slice(None),
                        );
                    }

                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
                    gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);

                    gl.framebuffer_texture_2d(glow::FRAMEBUFFER, attachment, glow::TEXTURE_2D, Some(*texture), 0);

                    Ok(FramebufferStorage::Texture {
                        texture: texture.take(),
                    })
                } else {
                    let buffer = DisposeOnDrop::new(gl.create_renderbuffer().map_err(Error::Internal)?, |obj| {
                        gl.delete_renderbuffer(obj)
                    });

                    gl.bind_renderbuffer(glow::RENDERBUFFER, Some(*buffer));

                    if samples > 1 {
                        gl.renderbuffer_storage_multisample(
                            glow::RENDERBUFFER,
                            samples as i32,
                            internal_format,
                            width as i32,
                            height as i32,
                        );
                    } else {
                        gl.renderbuffer_storage(glow::RENDERBUFFER, internal_format, width as i32, height as i32);
                    }

                    gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, attachment, glow::RENDERBUFFER, Some(*buffer));

                    Ok(FramebufferStorage::Renderbuffer {
                        renderbuffer: buffer.take(),
                    })
                }
            }
        }

        pub fn texture(&self) -> Option<glow::Texture> {
            match self {
                FramebufferStorage::Texture { texture } => Some(*texture),
                FramebufferStorage::Renderbuffer { .. } => None,
            }
        }

        pub fn delete(&self, gl: &glow::Context) {
            unsafe {
                match self {
                    FramebufferStorage::Texture { texture } => gl.delete_texture(*texture),
                    FramebufferStorage::Renderbuffer { renderbuffer } => gl.delete_renderbuffer(*renderbuffer),
                }
            }
        }
    }
}
