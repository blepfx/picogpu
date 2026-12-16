use crate::{DebugMessage, Surface, SurfaceError};
use glow::HasContext;
use picogpu_core::*;
use std::cell::{Cell, RefCell};
use std::ffi::{CStr, c_void};
use std::ops::Deref;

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
    pub max_framebuffer_outputs: u32,
    pub max_uniform_buffer_size: u32,
    pub max_storage_buffer_size: u32,
    pub max_texture_image_units: u32,
    pub max_uniform_buffer_bindings: u32,
    pub max_storage_buffer_bindings: u32,
    pub uniform_buffer_offset_alignment: u32,
    pub storage_buffer_offset_alignment: u32,
}

pub struct GlContext<'a> {
    gl: glow::Context,
    features: GlFeatures,
    surface: Box<dyn Surface + 'a>,

    last_framebuffer: Cell<Option<Option<glow::Framebuffer>>>,
    last_program: Cell<Option<glow::Program>>,
    last_texture: RefCell<Vec<Option<glow::Texture>>>,
    last_vertex_array: Cell<Option<glow::VertexArray>>,
    last_viewport: Cell<Option<TextureBounds>>,
    last_scissor: Cell<Option<Option<TextureBounds>>>,
    last_blend: Cell<Option<BlendMode>>,
    last_depth: Cell<Option<(bool, CompareFn)>>,
    last_stencil: Cell<Option<(StencilFace, StencilFace)>>,
    last_cull: Cell<Option<(bool, bool)>>,

    query_pool: RefCell<Vec<glow::Query>>,
    query_timestamp: Cell<Option<glow::Query>>,
    query_occlusion: Cell<Option<glow::Query>>,
    query_primitives: Cell<Option<glow::Query>>,
}

#[derive(Copy, Clone)]
pub struct ActiveContext<'a>(&'a GlContext<'a>);

impl GlFeatures {
    /// Check if the OpenGL context is valid by checking for presence of certain functions and
    /// values.
    unsafe fn is_context_valid(loader: &mut dyn FnMut(&CStr) -> *const c_void) -> bool {
        fn is_null_like(addr: usize) -> bool {
            addr < 8 || addr == usize::MAX
        }

        unsafe {
            let gl_get_string = loader(c"glGetString");
            if is_null_like(gl_get_string.addr()) {
                return false;
            }

            let gl_get_string: extern "system" fn(u32) -> *const i8 = core::mem::transmute(gl_get_string.addr());
            let version_string = gl_get_string(glow::VERSION);
            !is_null_like(version_string.addr())
        }
    }

    /// Query the OpenGL context for supported features and limits.
    ///
    /// Returns `None` if the context is too old to support the minimum required features.
    unsafe fn from_context(gl: &glow::Context) -> Option<Self> {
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
            BufferRole::Staging => i32::MAX as u32,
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

impl<'a> GlContext<'a> {
    #[allow(clippy::type_complexity)]
    pub fn new(
        surface: impl Surface + 'a,
        debug_callback: Option<Box<dyn Fn(DebugMessage, &str) + Send + Sync + 'static>>,
    ) -> Result<Self, Error> {
        unsafe {
            surface.make_current()?;

            if !GlFeatures::is_context_valid(&mut |f| surface.get_proc_address(f)) {
                return Err(Error::InvalidContext);
            }

            let mut gl = glow::Context::from_loader_function_cstr(|f| surface.get_proc_address(f));
            let Some(features) = GlFeatures::from_context(&gl) else {
                return Err(Error::Internal(format!("opengl version too old: {:?}", gl.version())));
            };

            if let Some(callback) = debug_callback
                && features.debug_callback
            {
                gl.enable(glow::DEBUG_OUTPUT);
                gl.enable(glow::DEBUG_OUTPUT_SYNCHRONOUS);
                gl.debug_message_callback(move |_, type_, _, _, message| {
                    let type_ = match type_ {
                        glow::DEBUG_TYPE_ERROR => DebugMessage::Error,
                        glow::DEBUG_TYPE_DEPRECATED_BEHAVIOR => DebugMessage::Deprecated,
                        glow::DEBUG_TYPE_UNDEFINED_BEHAVIOR => DebugMessage::UndefinedBehavior,
                        glow::DEBUG_TYPE_PORTABILITY => DebugMessage::Portability,
                        glow::DEBUG_TYPE_PERFORMANCE => DebugMessage::Performance,
                        glow::DEBUG_TYPE_MARKER => DebugMessage::Marker,
                        _ => DebugMessage::Other,
                    };

                    callback(type_, message);
                });
            }

            Ok(Self {
                gl,
                features,
                surface: Box::new(surface),

                last_framebuffer: Cell::new(None),
                last_program: Cell::new(None),
                last_vertex_array: Cell::new(None),
                last_texture: RefCell::new(Vec::new()),
                last_viewport: Cell::new(None),
                last_scissor: Cell::new(None),
                last_depth: Cell::new(None),
                last_blend: Cell::new(None),
                last_cull: Cell::new(None),
                last_stencil: Cell::new(None),

                query_pool: RefCell::new(Vec::new()),
                query_occlusion: Cell::new(None),
                query_timestamp: Cell::new(None),
                query_primitives: Cell::new(None),
            })
        }
    }

    pub fn features(&self) -> &GlFeatures {
        &self.features
    }

    pub fn activate(&self) -> Result<ActiveContext<'_>, Error> {
        self.surface.make_current()?;
        Ok(ActiveContext(self))
    }
}

impl Drop for GlContext<'_> {
    fn drop(&mut self) {
        unsafe {
            if self.surface.make_current().is_err() {
                return;
            }

            for query in self.query_pool.borrow_mut().drain(..) {
                self.gl.delete_query(query);
            }
        }
    }
}

impl ActiveContext<'_> {
    pub fn swap_buffers(&self) -> Result<(), SurfaceError> {
        self.0.surface.swap_buffers()
    }

    pub fn features(&self) -> &GlFeatures {
        &self.0.features
    }

    pub fn start_query(&self, type_: QueryType) -> Result<glow::Query, Error> {
        let active = match type_ {
            QueryType::Elapsed => self.0.query_timestamp.get(),
            QueryType::Occlusion(_) => self.0.query_occlusion.get(),
            QueryType::Primitives => self.0.query_primitives.get(),
        };

        if active.is_some() {
            return Err(Error::InvalidOperation);
        }

        let query = match self.0.query_pool.borrow_mut().pop() {
            Some(query) => query,
            None => unsafe { self.0.gl.create_query().map_err(Error::Internal)? },
        };

        match type_ {
            QueryType::Elapsed => self.0.query_timestamp.set(Some(query)),
            QueryType::Occlusion(_) => self.0.query_occlusion.set(Some(query)),
            QueryType::Primitives => self.0.query_primitives.set(Some(query)),
        }

        unsafe {
            self.0.gl.begin_query(query_target(type_), query);
        }

        Ok(query)
    }

    pub fn end_query(&self, query: glow::Query, type_: QueryType) {
        unsafe {
            match type_ {
                QueryType::Elapsed => {
                    if self.0.query_timestamp.get() == Some(query) {
                        self.0.gl.end_query(query_target(type_));
                        self.0.query_timestamp.set(None);
                    }
                }
                QueryType::Occlusion(_) => {
                    if self.0.query_occlusion.get() == Some(query) {
                        self.0.gl.end_query(query_target(type_));
                        self.0.query_occlusion.set(None);
                    }
                }
                QueryType::Primitives => {
                    if self.0.query_primitives.get() == Some(query) {
                        self.0.gl.end_query(query_target(type_));
                        self.0.query_primitives.set(None);
                    }
                }
            }
        }
    }

    pub fn free_query(&self, query: glow::Query) {
        self.0.query_pool.borrow_mut().push(query);
    }

    pub fn free_framebuffer(&self, framebuffer: glow::Framebuffer) {
        if self.0.last_framebuffer.get() == Some(Some(framebuffer)) {
            self.0.last_framebuffer.set(None);
        }

        unsafe {
            self.0.gl.delete_framebuffer(framebuffer);
        }
    }

    pub fn free_program(&self, program: glow::Program) {
        if self.0.last_program.get() == Some(program) {
            self.0.last_program.set(None);
        }

        unsafe {
            self.0.gl.delete_program(program);
        }
    }

    pub fn free_vertex_array(&self, vertex_array: glow::VertexArray) {
        if self.0.last_vertex_array.get() == Some(vertex_array) {
            self.0.last_vertex_array.set(None);
        }

        unsafe {
            self.0.gl.delete_vertex_array(vertex_array);
        }
    }

    pub fn free_texture(&self, texture: glow::Texture) {
        for slot in &mut *self.0.last_texture.borrow_mut() {
            if *slot == Some(texture) {
                *slot = None;
            }
        }

        unsafe {
            self.0.gl.delete_texture(texture);
        }
    }

    pub fn set_framebuffer(&self, framebuffer: Option<glow::Framebuffer>) {
        if self.0.last_framebuffer.get() != Some(framebuffer) {
            self.0.last_framebuffer.set(Some(framebuffer));
            unsafe {
                self.0.gl.bind_framebuffer(glow::FRAMEBUFFER, framebuffer);
            }
        }
    }

    pub fn set_program(&self, program: glow::Program) {
        if self.0.last_program.get() != Some(program) {
            self.0.last_program.set(Some(program));

            unsafe {
                self.0.gl.use_program(Some(program));
            }
        }
    }

    pub fn set_texture(&self, target: u32, texture: glow::Texture, slot: Option<u32>) {
        unsafe {
            if slot.is_none() {
                // None means we just want `target` to be bound
                // Some means we want the texture unit to be set accordingly
                self.0.gl.active_texture(glow::TEXTURE0);
            }

            let slot = slot.unwrap_or(0);
            let textures = &mut *self.0.last_texture.borrow_mut();

            if textures.get(slot as usize) != Some(&Some(texture)) {
                if textures.len() <= slot as usize {
                    textures.resize(slot as usize + 1, None);
                }

                textures[slot as usize] = Some(texture);
                self.0.gl.active_texture(glow::TEXTURE0 + slot);
                self.0.gl.bind_texture(target, Some(texture));
            }
        }
    }

    pub fn set_vertex_array(&self, vertex_array: glow::VertexArray) {
        if self.0.last_vertex_array.get() != Some(vertex_array) {
            self.0.last_vertex_array.set(Some(vertex_array));
            unsafe {
                self.0.gl.bind_vertex_array(Some(vertex_array));
            }
        }
    }

    pub fn set_viewport(&self, viewport: TextureBounds) {
        if self.0.last_viewport.get() != Some(viewport) {
            self.0.last_viewport.set(Some(viewport));
            unsafe {
                self.0.gl.viewport(
                    viewport.x as i32,
                    viewport.y as i32,
                    viewport.width as i32,
                    viewport.height as i32,
                );
            }
        }
    }

    pub fn set_scissor(&self, scissor: Option<TextureBounds>) {
        if self.0.last_scissor.get() != Some(scissor) {
            self.0.last_scissor.set(Some(scissor));

            unsafe {
                if let Some(scissor) = scissor {
                    self.0.gl.enable(glow::SCISSOR_TEST);
                    self.0.gl.scissor(
                        scissor.x as i32,
                        scissor.y as i32,
                        scissor.width as i32,
                        scissor.height as i32,
                    );
                } else {
                    self.0.gl.disable(glow::SCISSOR_TEST);
                }
            }
        }
    }

    pub fn set_cull(&self, cull_ccw: bool, cull_cw: bool) {
        if self.0.last_cull.get() != Some((cull_ccw, cull_cw)) {
            self.0.last_cull.set(Some((cull_ccw, cull_cw)));

            unsafe {
                self.0.gl.front_face(glow::CCW); // we always use ccw winding for front cases, the api only operates in terms of winding direction, not front/back
                match (cull_ccw, cull_cw) {
                    (true, true) => {
                        self.0.gl.enable(glow::CULL_FACE);
                        self.0.gl.cull_face(glow::FRONT_AND_BACK);
                    }
                    (true, false) => {
                        self.0.gl.enable(glow::CULL_FACE);
                        self.0.gl.cull_face(glow::FRONT);
                    }
                    (false, true) => {
                        self.0.gl.enable(glow::CULL_FACE);
                        self.0.gl.cull_face(glow::BACK);
                    }
                    (false, false) => self.0.gl.disable(glow::CULL_FACE),
                }
            }
        }
    }

    pub fn set_blend(&self, blend: BlendMode) {
        if self.0.last_blend.get() != Some(blend) {
            self.0.last_blend.set(Some(blend));

            unsafe {
                if blend == BlendMode::OVERWRITE {
                    self.0.gl.disable(glow::BLEND);
                    self.0.gl.color_mask(true, true, true, true);
                } else if blend == BlendMode::DISCARD {
                    self.0.gl.disable(glow::BLEND);
                    self.0.gl.color_mask(false, false, false, false);
                } else {
                    self.0.gl.enable(glow::BLEND);
                    self.0.gl.color_mask(true, true, true, true);
                    self.0.gl.blend_func_separate(
                        blend_factor(blend.color_src),
                        blend_factor(blend.color_dst),
                        blend_factor(blend.alpha_src),
                        blend_factor(blend.alpha_dst),
                    );
                    self.0
                        .gl
                        .blend_equation_separate(blend_op(blend.color_op), blend_op(blend.alpha_op));
                }
            }
        }
    }

    pub fn set_depth(&self, write: bool, test: CompareFn) {
        if self.0.last_depth.get() != Some((write, test)) {
            self.0.last_depth.set(Some((write, test)));

            unsafe {
                if test == CompareFn::Always && !write {
                    self.0.gl.disable(glow::DEPTH_TEST);
                } else {
                    self.0.gl.enable(glow::DEPTH_TEST);
                    self.0.gl.depth_func(compare_fn(test));
                    self.0.gl.depth_mask(write);
                }
            }
        }
    }

    pub fn set_stencil(&self, ccw: StencilFace, cw: StencilFace) {
        if self.0.last_stencil.get() != Some((ccw, cw)) {
            self.0.last_stencil.set(Some((ccw, cw)));

            unsafe {
                if (cw, ccw) == Default::default() {
                    self.0.gl.disable(glow::STENCIL_TEST);
                    self.0.gl.stencil_mask(0xFF);
                } else {
                    self.0.gl.enable(glow::STENCIL_TEST);
                    self.0.gl.front_face(glow::CCW);

                    self.0.gl.stencil_mask_separate(glow::FRONT, ccw.write_mask as u32);
                    self.0.gl.stencil_mask_separate(glow::BACK, cw.write_mask as u32);
                    self.0.gl.stencil_func_separate(
                        glow::FRONT,
                        compare_fn(ccw.compare),
                        ccw.reference as i32,
                        ccw.read_mask as u32,
                    );
                    self.0.gl.stencil_op_separate(
                        glow::FRONT,
                        stencil_op(ccw.fail_op),
                        stencil_op(ccw.depth_fail_op),
                        stencil_op(ccw.pass_op),
                    );
                    self.0.gl.stencil_func_separate(
                        glow::BACK,
                        compare_fn(cw.compare),
                        cw.reference as i32,
                        cw.read_mask as u32,
                    );
                    self.0.gl.stencil_op_separate(
                        glow::BACK,
                        stencil_op(cw.fail_op),
                        stencil_op(cw.depth_fail_op),
                        stencil_op(cw.pass_op),
                    );
                }
            }
        }
    }
}

impl Deref for ActiveContext<'_> {
    type Target = glow::Context;

    fn deref(&self) -> &Self::Target {
        &self.0.gl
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
        (Some(DepthFormat::D24), None) => (glow::DEPTH_COMPONENT24, glow::DEPTH_ATTACHMENT),
        (Some(DepthFormat::D32F), None) => (glow::DEPTH_COMPONENT32F, glow::DEPTH_ATTACHMENT),
        // we use a combined depth/stencil format for stencil-only attachments since OpenGL doesn't
        // support stencil-only renderbuffers up until OpenGL 4.3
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
