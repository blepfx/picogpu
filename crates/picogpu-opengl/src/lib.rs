//! An OpenGL implementation of the `picogpu` rendering backend.
//!
//! This implementation and provides a high-level API for
//! creating and managing GPU resources, handling errors, and issuing draw calls.
//!
//! The OpenGL target is 3.0+, but some features may require higher versions or extensions, which
//! are checked for at runtime and will return an error if not supported by the current context.
//!
//! OpenGL backend is single-cxed, meaning that all resources are !Send and !Sync.

mod context;
mod framebuffer;
mod shader;
mod surface;

use context::{buffer_hint, buffer_target, color_format, depth_stencil_format, texture_wrap};
use glow::HasContext;
use picogpu_core::*;
use std::cell::Cell;
use std::fmt::Debug;
use std::mem::DropGuard;
use std::rc::Rc;
use std::time::Duration;

pub use surface::{Surface, SurfaceError};

/// OpenGL implementation of the `picogpu` rendering backend.
#[derive(Clone)]
pub struct Context<'a>(Rc<context::GlContext<'a>>);

/// An OpenGL buffer object.
///
/// See [`Context::Buffer`](picogpu_core::Context::Buffer) for more details.
pub struct Buffer<'a> {
    context: Context<'a>,
    buffer: glow::Buffer,

    role: BufferRole,
    capacity: u32,
    can_upload: bool,
    can_download: bool,
}

/// An OpenGL pipeline object.
///
/// See [`Context::Pipeline`](picogpu_core::Context::Pipeline) for more details.
pub struct Pipeline<'a> {
    context: Context<'a>,
    shader: Rc<shader::ShaderData>,
    vertex_array: glow::VertexArray,

    color_blend: BlendMode,
    depth_test: CompareFn,
    depth_write: bool,
    stencil_ccw: StencilFace,
    stencil_cw: StencilFace,
    cull_ccw: bool,
    cull_cw: bool,
    topology: PrimitiveTopology,
}

/// An OpenGL shader object.
///
/// See [`Context::Shader`](picogpu_core::Context::Shader) for more details.
pub struct Shader<'a> {
    context: Context<'a>,
    shader: Rc<shader::ShaderData>,
}

/// An OpenGL texture object.
///
/// See [`Context::Texture`](picogpu_core::Context::Texture) for more details.
pub struct Texture<'a> {
    context: Context<'a>,
    texture: glow::Texture,
    target: u32,

    width: u32,
    height: u32,
    format: TextureFormat,
}

/// An OpenGL framebuffer object.
///
/// See [`Context::Framebuffer`](picogpu_core::Context::Framebuffer) for more details.
pub struct Framebuffer<'a> {
    context: Context<'a>,
    framebuffer: Option<glow::Framebuffer>,

    color: Vec<framebuffer::FramebufferColor>,
    depth: Option<framebuffer::FramebufferDepthStencil>,
}

/// An OpenGL fence object.
///
/// See [`Context::Fence`](picogpu_core::Context::Fence) for more details.
pub struct Fence<'a> {
    context: Context<'a>,
    fence: Option<glow::Fence>,
}

/// An OpenGL query object.
///
/// See [`Context::Query`](picogpu_core::Context::Query) for more details.
pub struct Query<'a> {
    context: Context<'a>,
    state: Cell<QueryState>,
    type_: QueryType,
}

#[derive(Clone, Copy)]
enum QueryState {
    Begun(glow::Query),
    Ended(glow::Query),
    Available(u64),
}

/// The type of OpenGL debug message sent to the debug callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DebugMessage {
    /// An error message.
    Error,

    /// Deprecated functionality was used.
    Deprecated,

    /// Undefined behavior was detected.
    UndefinedBehavior,

    /// Performance issues were detected.   
    Performance,

    /// A portability issue was detected.
    Portability,

    /// Marker?
    Marker,

    ///  Other/unknown message.
    Other,
}

impl<'a> Context<'a> {
    /// Create a new OpenGL backend with the provided OpenGL surface.
    ///
    /// # Errors
    /// - [`Error::InvalidContext`] if the provided loader function does not provide a valid OpenGL
    ///   context.
    /// - [`Error::Internal`] if an internal error occurs while creating the OpenGL context.
    pub fn new(surface: impl Surface + 'a) -> Result<Self, Error> {
        context::GlContext::new(surface, None).map(|context| Self(Rc::new(context)))
    }

    /// A framebuffer handle representing the screen, used for drawing to the screen and reading
    /// pixels from it.
    pub fn screen(&self) -> Framebuffer<'a> {
        Framebuffer {
            context: self.clone(),
            framebuffer: None,
            color: Vec::new(),
            depth: None,
        }
    }

    /// Check ownership of a resource, return an error if the resource does not belong to this
    /// context.
    fn check_ownership(&self, resource: &Context<'a>) -> Result<(), Error> {
        if Rc::ptr_eq(&self.0, &resource.0) {
            Ok(())
        } else {
            Err(Error::InvalidResource)
        }
    }
}

impl<'a> picogpu_core::Context for Context<'a> {
    type Buffer = Buffer<'a>;
    type Texture = Texture<'a>;
    type Shader = Shader<'a>;
    type Pipeline = Pipeline<'a>;
    type Framebuffer = Framebuffer<'a>;
    type Fence = Fence<'a>;
    type Query = Query<'a>;

    #[inline]
    fn features(&self) -> Features {
        let features = self.0.features();

        Features {
            shader_format: features.glsl_version(),
            wait_fence: features.fence_sync_objects,
            push_constants_size: features.max_uniform_size,
            texture_size: features.max_texture_size,
            texture_bindings: features.max_texture_image_units,
            framebuffer_size: features.max_framebuffer_size,
            framebuffer_outputs: features.max_framebuffer_outputs,
            uniform_buffer_size: features.max_uniform_buffer_size as u64,
            storage_buffer_size: features.max_storage_buffer_size as u64,
            uniform_buffer_alignment: features.uniform_buffer_offset_alignment,
            storage_buffer_alignment: features.storage_buffer_offset_alignment,
            uniform_buffer_bindings: features.max_uniform_buffer_bindings,
            storage_buffer_bindings: features.max_storage_buffer_bindings,
        }
    }

    fn create_buffer(&self, layout: BufferLayout) -> Result<Self::Buffer, Error> {
        let cx = self.0.activate()?;

        unsafe {
            if cx.features().max_buffer_size(layout.role) == 0 {
                return Err(Error::UnsupportedFeature);
            }

            let capacity: u32 = match layout.capacity.try_into() {
                Ok(capacity) => capacity,
                Err(_) => return Err(Error::UnsupportedSize),
            };

            if capacity > cx.features().max_buffer_size(layout.role) {
                return Err(Error::UnsupportedSize);
            }

            let buffer = cx.create_buffer().map_err(Error::Internal)?;
            cx.bind_buffer(buffer_target(layout.role), Some(buffer));
            cx.buffer_data_size(
                buffer_target(layout.role),
                capacity as i32,
                buffer_hint(layout.can_upload, layout.can_download),
            );

            Ok(Buffer {
                context: self.clone(),
                buffer,
                capacity,
                can_upload: layout.can_upload,
                can_download: layout.can_download,
                role: layout.role,
            })
        }
    }

    fn create_texture(&self, layout: TextureLayout) -> Result<Self::Texture, Error> {
        let cx = self.0.activate()?;

        unsafe {
            if layout.width.max(layout.height) > cx.features().max_texture_size {
                return Err(Error::UnsupportedSize);
            }

            let (format, data_type, internal_format) = color_format(layout.format);
            let texture = cx.create_texture().map_err(Error::Internal)?;

            cx.set_texture(glow::TEXTURE_2D, texture, None);
            cx.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                match layout.filter_min {
                    TextureFilter::Nearest => glow::NEAREST as i32,
                    TextureFilter::Linear => glow::LINEAR as i32,
                },
            );

            cx.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                match layout.filter_mag {
                    TextureFilter::Nearest => glow::NEAREST as i32,
                    TextureFilter::Linear => glow::LINEAR as i32,
                },
            );

            cx.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_S,
                texture_wrap(layout.wrap_x) as i32,
            );

            cx.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_T,
                texture_wrap(layout.wrap_y) as i32,
            );

            cx.tex_parameter_f32_slice(
                glow::TEXTURE_2D,
                glow::TEXTURE_BORDER_COLOR,
                match layout.wrap_border {
                    TextureBorder::Transparent => &[0.0, 0.0, 0.0, 0.0],
                    TextureBorder::Black => &[0.0, 0.0, 0.0, 1.0],
                    TextureBorder::White => &[1.0, 1.0, 1.0, 1.0],
                },
            );

            cx.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                internal_format as i32,
                layout.width as i32,
                layout.height as i32,
                0,
                format,
                data_type,
                glow::PixelUnpackData::Slice(None),
            );

            Ok(Texture {
                context: self.clone(),
                texture,
                width: layout.width,
                height: layout.height,
                format: layout.format,
                target: glow::TEXTURE_2D,
            })
        }
    }

    unsafe fn create_shader(&self, layout: ShaderLayout<'_>) -> Result<Self::Shader, Error> {
        let cx = self.0.activate()?;

        unsafe {
            let shader = match layout {
                ShaderLayout::Glsl(shader) => shader,
                _ => return Err(Error::UnsupportedFormat),
            };

            let program = DropGuard::new(cx.create_program().map_err(Error::Internal)?, |obj| {
                cx.free_program(obj)
            });

            let [vertex, fragment] = [false, true].map(|is_fragment| {
                let source = if is_fragment { shader.fragment } else { shader.vertex };
                let shader = DropGuard::new(
                    cx.create_shader(if is_fragment {
                        glow::FRAGMENT_SHADER
                    } else {
                        glow::VERTEX_SHADER
                    })
                    .map_err(Error::Internal)?,
                    |obj| cx.delete_shader(obj),
                );

                cx.shader_source(*shader, source);
                cx.compile_shader(*shader);

                if !cx.get_shader_compile_status(*shader) {
                    let log = cx.get_shader_info_log(*shader);
                    return Err(Error::Compile(
                        if is_fragment {
                            CompileStage::Fragment
                        } else {
                            CompileStage::Vertex
                        },
                        log,
                    ));
                }

                cx.attach_shader(*program, *shader);
                Ok(shader)
            });

            let vertex = vertex?;
            let fragment = fragment?;

            cx.link_program(*program);
            if !cx.get_program_link_status(*program) {
                let log = cx.get_program_info_log(*program);
                return Err(Error::Compile(CompileStage::Linking, log));
            }

            cx.detach_shader(*program, *vertex);
            cx.detach_shader(*program, *fragment);

            Ok(Shader {
                context: self.clone(),
                shader: Rc::new(shader::ShaderData::new(
                    cx,
                    DropGuard::dismiss(program),
                    shader.buffers,
                    shader.samplers,
                    shader.uniforms,
                )?),
            })
        }
    }

    fn create_pipeline(&self, shader: &Self::Shader, layout: PipelineLayout) -> Result<Self::Pipeline, Error> {
        let cx = self.0.activate()?;

        unsafe {
            let vertex_array = DropGuard::new(cx.create_vertex_array().map_err(Error::Internal)?, |obj| {
                cx.free_vertex_array(obj)
            });

            Ok(Pipeline {
                context: self.clone(),
                shader: shader.shader.clone(),
                vertex_array: DropGuard::dismiss(vertex_array),
                color_blend: layout.color_blend,
                topology: layout.topology,
                depth_test: layout.depth_test,
                depth_write: layout.depth_write,
                stencil_ccw: layout.stencil_ccw,
                stencil_cw: layout.stencil_cw,
                cull_ccw: layout.cull_ccw,
                cull_cw: layout.cull_cw,
            })
        }
    }

    fn create_framebuffer(&self, layout: FramebufferLayout) -> Result<Self::Framebuffer, Error> {
        let cx = self.0.activate()?;

        unsafe {
            if layout.width.max(layout.height) > cx.features().max_framebuffer_size {
                return Err(Error::UnsupportedSize);
            }

            if layout.color.len() > cx.features().max_framebuffer_outputs as usize {
                return Err(Error::UnsupportedFormat);
            }

            let framebuffer = DropGuard::new(cx.create_framebuffer().map_err(Error::Internal)?, |obj| {
                cx.free_framebuffer(obj)
            });

            cx.set_framebuffer(Some(*framebuffer));

            let color = layout
                .color
                .iter()
                .enumerate()
                .map(|(index, format)| {
                    let (_, _, internal_format) = color_format(*format);
                    let storage = framebuffer::FramebufferStorage::create(
                        cx,
                        glow::COLOR_ATTACHMENT0 + index as u32,
                        internal_format,
                        layout.width,
                        layout.height,
                        layout.is_color_bindable,
                    )?;

                    Ok(DropGuard::new(
                        framebuffer::FramebufferColor {
                            storage,
                            format: *format,
                        },
                        |obj| obj.storage.delete(cx),
                    ))
                })
                .collect::<Result<Vec<_>, Error>>()?;

            let depth = if let Some((format, attachment)) = depth_stencil_format(layout.depth, layout.stencil) {
                let storage = framebuffer::FramebufferStorage::create(
                    cx,
                    attachment,
                    format,
                    layout.width,
                    layout.height,
                    layout.is_color_bindable,
                )?;

                Some(DropGuard::new(
                    framebuffer::FramebufferDepthStencil {
                        storage,
                        depth: layout.depth,
                        stencil: layout.stencil,
                    },
                    |obj| obj.storage.delete(cx),
                ))
            } else {
                None
            };

            if !layout.color.is_empty() {
                let draw_buffers = (0..layout.color.len() as u32)
                    .map(|i| glow::COLOR_ATTACHMENT0 + i)
                    .collect::<Vec<_>>();
                cx.draw_buffers(&draw_buffers);
            } else {
                cx.draw_buffers(&[]);
                cx.read_buffer(glow::NONE);
            }

            match cx.check_framebuffer_status(glow::FRAMEBUFFER) {
                glow::FRAMEBUFFER_COMPLETE => {}
                _ => return Err(Error::Internal("failed to construct a framebuffer".to_string())),
            }

            Ok(Framebuffer {
                context: self.clone(),
                framebuffer: Some(DropGuard::dismiss(framebuffer)),
                color: color.into_iter().map(DropGuard::dismiss).collect(),
                depth: depth.map(DropGuard::dismiss),
            })
        }
    }

    fn copy_buffer_to_buffer(
        &self,
        dst_buffer: &Self::Buffer,
        dst_offset: u64,
        src_buffer: &Self::Buffer,
        src_offset: u64,
        size: u64,
    ) -> Result<(), Error> {
        self.check_ownership(&dst_buffer.context)?;
        self.check_ownership(&src_buffer.context)?;

        let cx = self.0.activate()?;
        unsafe {
            let size: u32 = size.try_into().map_err(|_| Error::InvalidBounds)?;
            let offset: u32 = dst_offset.try_into().map_err(|_| Error::InvalidBounds)?;
            let source_offset: u32 = src_offset.try_into().map_err(|_| Error::InvalidBounds)?;

            if !offset.is_multiple_of(cx.features().buffer_alignment(dst_buffer.role))
                || !source_offset.is_multiple_of(cx.features().buffer_alignment(src_buffer.role))
            {
                return Err(Error::InvalidBounds);
            }

            if offset.saturating_add(size) > dst_buffer.capacity
                || source_offset.saturating_add(size) > src_buffer.capacity
            {
                return Err(Error::InvalidBounds);
            }

            if dst_buffer.buffer == src_buffer.buffer
                && offset.min(source_offset).saturating_add(size) > offset.max(source_offset)
            {
                return Err(Error::InvalidBounds);
            }

            cx.bind_buffer(glow::COPY_READ_BUFFER, Some(src_buffer.buffer));
            cx.bind_buffer(glow::COPY_WRITE_BUFFER, Some(dst_buffer.buffer));
            cx.copy_buffer_sub_data(
                glow::COPY_READ_BUFFER,
                glow::COPY_WRITE_BUFFER,
                source_offset as i32,
                offset as i32,
                size as i32,
            );

            Ok(())
        }
    }

    fn copy_buffer_to_texture(
        &self,
        dst_texture: &Self::Texture,
        dst_bounds: TextureBounds,
        src_buffer: &Self::Buffer,
        src_offset: u64,
    ) -> Result<(), Error> {
        self.check_ownership(&dst_texture.context)?;
        self.check_ownership(&src_buffer.context)?;

        let cx = self.0.activate()?;
        unsafe {
            if dst_bounds.x.saturating_add(dst_bounds.width) > dst_texture.width
                || dst_bounds.y.saturating_add(dst_bounds.height) > dst_texture.height
            {
                return Err(Error::InvalidBounds);
            }

            let size = dst_bounds
                .width
                .saturating_mul(dst_bounds.height)
                .saturating_mul(dst_texture.format.bytes_per_pixel());

            let offset: u32 = src_offset.try_into().map_err(|_| Error::InvalidBounds)?;
            let (format, data_type, _) = color_format(dst_texture.format);

            if offset.saturating_add(size) > src_buffer.capacity
                || !offset.is_multiple_of(cx.features().buffer_alignment(src_buffer.role))
            {
                return Err(Error::InvalidBounds);
            }

            cx.set_texture(glow::TEXTURE_2D, dst_texture.texture, None);
            cx.bind_buffer(glow::PIXEL_UNPACK_BUFFER, Some(src_buffer.buffer));
            cx.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            cx.tex_sub_image_2d(
                glow::TEXTURE_2D,
                0,
                dst_bounds.x as i32,
                dst_bounds.y as i32,
                dst_bounds.width as i32,
                dst_bounds.height as i32,
                format,
                data_type,
                glow::PixelUnpackData::BufferOffset(offset),
            );
            // dont forget to unbind it!
            cx.bind_buffer(glow::PIXEL_UNPACK_BUFFER, None);

            Ok(())
        }
    }

    fn copy_framebuffer_to_buffer(
        &self,
        dst_buffer: &Self::Buffer,
        dst_offset: u64,
        src_framebuffer: &Self::Framebuffer,
        src_attachment: FramebufferAttachment,
        src_bounds: TextureBounds,
    ) -> Result<(), Error> {
        self.check_ownership(&dst_buffer.context)?;
        self.check_ownership(&src_framebuffer.context)?;

        let cx = self.0.activate()?;
        unsafe {
            cx.set_framebuffer(src_framebuffer.framebuffer);

            let (format, gltype, pixel_size) = match src_attachment {
                FramebufferAttachment::Stencil => {
                    if src_framebuffer.depth.as_ref().is_none_or(|d| d.stencil.is_none()) {
                        return Err(Error::InvalidOperation);
                    }

                    (glow::STENCIL_INDEX, glow::UNSIGNED_BYTE, 1)
                }

                FramebufferAttachment::Depth => {
                    if src_framebuffer.depth.as_ref().is_none_or(|d| d.depth.is_none()) {
                        return Err(Error::InvalidOperation);
                    }

                    (glow::DEPTH_COMPONENT, glow::FLOAT, 4)
                }

                FramebufferAttachment::Color(index) => {
                    let color = src_framebuffer
                        .color
                        .get(index as usize)
                        .ok_or(Error::InvalidOperation)?;

                    cx.read_buffer(glow::COLOR_ATTACHMENT0 + index as u32);
                    let (format, gl_type, _) = color_format(color.format);
                    (format, gl_type, color.format.bytes_per_pixel())
                }
            };

            if src_bounds.x.saturating_add(src_bounds.width) > cx.features().max_framebuffer_size
                || src_bounds.y.saturating_add(src_bounds.height) > cx.features().max_framebuffer_size
            {
                return Err(Error::InvalidBounds);
            }

            let offset: u32 = dst_offset.try_into().map_err(|_| Error::InvalidBounds)?;
            let size = src_bounds
                .width
                .saturating_mul(src_bounds.height)
                .saturating_mul(pixel_size);

            if offset.saturating_add(size) > dst_buffer.capacity
                || !offset.is_multiple_of(cx.features().buffer_alignment(dst_buffer.role))
            {
                return Err(Error::InvalidBounds);
            }

            cx.bind_buffer(glow::PIXEL_PACK_BUFFER, Some(dst_buffer.buffer));
            cx.pixel_store_i32(glow::PACK_ALIGNMENT, 1);
            cx.read_pixels(
                src_bounds.x as i32,
                src_bounds.y as i32,
                src_bounds.width as i32,
                src_bounds.height as i32,
                format,
                gltype,
                glow::PixelPackData::BufferOffset(offset),
            );
            // dont forget to unbind it!
            cx.bind_buffer(glow::PIXEL_PACK_BUFFER, None);

            Ok(())
        }
    }

    fn upload_buffer(&self, buffer: &Self::Buffer, offset: u64, data: &[u8]) -> Result<(), Error> {
        self.check_ownership(&buffer.context)?;

        let cx = self.0.activate()?;
        unsafe {
            let offset: u32 = offset.try_into().map_err(|_| Error::InvalidBounds)?;
            let size: u32 = data.len().try_into().map_err(|_| Error::InvalidBounds)?;

            if offset.saturating_add(size) > buffer.capacity
                || !offset.is_multiple_of(cx.features().buffer_alignment(buffer.role))
            {
                return Err(Error::InvalidBounds);
            }

            if !buffer.can_upload {
                return Err(Error::InvalidOperation);
            }

            cx.bind_buffer(buffer_target(buffer.role), Some(buffer.buffer));

            if offset == 0 && size == buffer.capacity {
                cx.buffer_data_u8_slice(
                    buffer_target(buffer.role),
                    data,
                    buffer_hint(buffer.can_upload, buffer.can_download),
                );
            } else {
                cx.buffer_sub_data_u8_slice(buffer_target(buffer.role), offset as i32, data);
            }

            Ok(())
        }
    }

    fn download_buffer(&self, buffer: &Self::Buffer, offset: u64, data: &mut [u8]) -> Result<(), Error> {
        self.check_ownership(&buffer.context)?;

        let cx = self.0.activate()?;
        unsafe {
            let offset: u32 = offset.try_into().map_err(|_| Error::InvalidBounds)?;
            let size: u32 = data.len().try_into().map_err(|_| Error::InvalidBounds)?;

            if offset.saturating_add(size) > buffer.capacity
                || !offset.is_multiple_of(cx.features().buffer_alignment(buffer.role))
            {
                return Err(Error::InvalidBounds);
            }

            if !buffer.can_download {
                return Err(Error::InvalidOperation);
            }

            cx.bind_buffer(glow::COPY_READ_BUFFER, Some(buffer.buffer));
            cx.get_buffer_sub_data(glow::COPY_READ_BUFFER, offset as i32, data);

            Ok(())
        }
    }

    fn begin_query(&self, type_: QueryType) -> Result<Self::Query, Error> {
        let cx = self.0.activate()?;
        let supported = match type_ {
            QueryType::Primitives => cx.features().query_samples_primitives,
            QueryType::Elapsed => cx.features().query_time_elapsed,
            QueryType::Occlusion(OcclusionTest::Samples) => cx.features().query_samples_primitives,
            QueryType::Occlusion(OcclusionTest::Exact) => cx.features().query_occlusion,
            QueryType::Occlusion(OcclusionTest::Conservative) => cx.features().query_occlusion_conservative,
        };

        if !supported {
            return Err(Error::UnsupportedFeature);
        }

        Ok(Query {
            context: self.clone(),
            state: Cell::new(QueryState::Begun(cx.start_query(type_)?)),
            type_,
        })
    }

    fn end_query(&self, query: &Self::Query) -> Result<(), Error> {
        self.check_ownership(&query.context)?;

        let QueryState::Begun(gl_query) = query.state.get() else {
            return Err(Error::InvalidOperation);
        };

        let cx = self.0.activate()?;
        cx.end_query(gl_query, query.type_);
        query.state.set(QueryState::Ended(gl_query));
        Ok(())
    }

    fn read_query(&self, query: &Self::Query) -> Result<Option<u64>, Error> {
        self.check_ownership(&query.context)?;

        let cx = self.0.activate()?;
        unsafe {
            match query.state.get() {
                QueryState::Available(result) => Ok(Some(result)),
                QueryState::Begun(_) => Err(Error::InvalidOperation),
                QueryState::Ended(gl_query) => {
                    let available = cx.get_query_parameter_u32(gl_query, glow::QUERY_RESULT_AVAILABLE);
                    if available == 0 {
                        return Ok(None);
                    }

                    let result = if cx.features().query_u64_result {
                        cx.get_query_parameter_u64(gl_query, glow::QUERY_RESULT)
                    } else {
                        cx.get_query_parameter_u32(gl_query, glow::QUERY_RESULT) as u64
                    };

                    cx.free_query(gl_query);
                    query.state.set(QueryState::Available(result));
                    Ok(Some(result))
                }
            }
        }
    }

    fn wait_fence(&self, fence: &Self::Fence, timeout: Duration) -> Result<bool, Error> {
        self.check_ownership(&fence.context)?;

        let cx = self.0.activate()?;
        unsafe {
            let Some(fence) = fence.fence else {
                return Err(Error::UnsupportedFeature);
            };

            if timeout == Duration::ZERO {
                let result = cx.get_sync_status(fence);
                return Ok(result == glow::SIGNALED);
            }

            // NOTE: the timeout is expected to be an i32, so if we want to wait for longer, we
            // clamp it and spuriously wake up, which is allowed
            let nanos = timeout.as_nanos().try_into().unwrap_or(i32::MAX);
            let result = cx.client_wait_sync(fence, if nanos == 0 { 0 } else { glow::SYNC_FLUSH_COMMANDS_BIT }, nanos);
            if result == glow::WAIT_FAILED {
                return Err(Error::Internal("Waiting on a fence failed".into()));
            }

            Ok(result != glow::TIMEOUT_EXPIRED)
        }
    }

    fn clear(&self, clear: ClearRequest<Self>) -> Result<(), Error> {
        self.check_ownership(&clear.target.context)?;

        let cx = self.0.activate()?;
        unsafe {
            cx.set_framebuffer(clear.target.framebuffer);
            cx.set_scissor(clear.scissor);
            cx.set_depth(true, CompareFn::Always);
            cx.set_blend(BlendMode::OVERWRITE);
            cx.set_stencil(StencilFace::default(), StencilFace::default());

            if let Some(color) = clear.color {
                cx.clear_color(color[0], color[1], color[2], color[3]);
            }

            if let Some(depth) = clear.depth {
                cx.clear_depth_f32(depth);
            }

            if let Some(stencil) = clear.stencil {
                cx.clear_stencil(stencil as i32);
            }

            let mut mask = 0;

            if clear.color.is_some() {
                mask |= glow::COLOR_BUFFER_BIT;
            }

            if clear.depth.is_some() {
                mask |= glow::DEPTH_BUFFER_BIT;
            }

            if clear.stencil.is_some() {
                mask |= glow::STENCIL_BUFFER_BIT;
            }

            cx.clear(mask);

            Ok(())
        }
    }

    fn draw(&self, draw: DrawRequest<Self>) -> Result<(), Error> {
        self.check_ownership(&draw.target.context)?;
        self.check_ownership(&draw.pipeline.context)?;

        for sampler in draw.samplers.iter() {
            match sampler {
                BindingSampler::Texture { texture } => self.check_ownership(&texture.context)?,
                BindingSampler::Framebuffer { framebuffer, .. } => self.check_ownership(&framebuffer.context)?,
            }
        }

        for buffer in draw.buffers.iter() {
            self.check_ownership(&buffer.buffer.context)?;
        }

        let cx = self.0.activate()?;
        unsafe {
            if draw.vertices == 0 {
                return Ok(());
            }

            cx.set_framebuffer(draw.target.framebuffer);
            cx.set_viewport(draw.viewport);
            cx.set_scissor(draw.scissor);
            cx.set_program(draw.pipeline.shader.program);
            cx.set_vertex_array(draw.pipeline.vertex_array);
            cx.set_blend(draw.pipeline.color_blend);
            cx.set_depth(draw.pipeline.depth_write, draw.pipeline.depth_test);
            cx.set_stencil(draw.pipeline.stencil_ccw, draw.pipeline.stencil_cw);
            cx.set_cull(draw.pipeline.cull_ccw, draw.pipeline.cull_cw);

            for (index, binding) in draw.pipeline.shader.textures.iter().enumerate() {
                let data = match draw.samplers.get(index) {
                    Some(data) => data,
                    None => return Err(Error::BindingMismatch),
                };

                let Some(binding) = binding else {
                    continue; // unbound
                };

                let (target, texture) = match data {
                    BindingSampler::Texture { texture } => (texture.target, texture.texture),
                    BindingSampler::Framebuffer {
                        framebuffer,
                        attachment,
                    } => {
                        if draw.target.framebuffer == framebuffer.framebuffer {
                            return Err(Error::FramebufferInUse);
                        }

                        let texture = match attachment {
                            FramebufferAttachment::Stencil => None,
                            FramebufferAttachment::Depth => {
                                framebuffer.depth.as_ref().and_then(|x| x.storage.texture())
                            }
                            FramebufferAttachment::Color(index) => framebuffer
                                .color
                                .get(*index as usize)
                                .and_then(|color| color.storage.texture()),
                        };

                        match texture {
                            Some((target, texture)) => (target, texture),
                            None => return Err(Error::BindingMismatch),
                        }
                    }
                };

                if binding.target != target {
                    return Err(Error::BindingMismatch);
                }

                cx.set_texture(target, texture, Some(binding.index));
            }

            for (index, binding) in draw.pipeline.shader.buffers.iter().enumerate() {
                let data = match draw.buffers.get(index) {
                    Some(data) => data,
                    None => return Err(Error::BindingMismatch),
                };

                let Some(binding) = binding else {
                    continue; // unbound
                };

                if data.buffer.role != binding.role {
                    return Err(Error::BindingMismatch);
                }

                if data.size < binding.size as u64 {
                    return Err(Error::BindingMismatch);
                }

                if data.offset.saturating_add(data.size) > data.buffer.capacity as u64 {
                    return Err(Error::BindingMismatch);
                }

                if !data
                    .offset
                    .is_multiple_of(cx.features().buffer_alignment(binding.role) as u64)
                {
                    return Err(Error::BindingMismatch);
                }

                cx.bind_buffer(buffer_target(binding.role), Some(data.buffer.buffer));
                cx.bind_buffer_range(
                    buffer_target(binding.role),
                    binding.index,
                    Some(data.buffer.buffer),
                    data.offset as i32,
                    data.size as i32,
                );
            }

            for uniform in draw.pipeline.shader.uniforms.iter() {
                let data = match draw.push_constants.get(uniform.start as usize..uniform.end as usize) {
                    Some(data) => data,
                    None => return Err(Error::BindingMismatch),
                };

                (uniform.upload)(&cx, uniform.location, data);
            }

            let topology = match draw.pipeline.topology {
                PrimitiveTopology::TriangleList => glow::TRIANGLES,
                PrimitiveTopology::TriangleStrip => glow::TRIANGLE_STRIP,
                PrimitiveTopology::TriangleFan => glow::TRIANGLE_FAN,
            };

            cx.draw_arrays(topology, 0, draw.vertices as i32);

            Ok(())
        }
    }

    fn present(&self) -> Result<Self::Fence, Error> {
        let cx = self.0.activate()?;
        let fence = cx
            .features()
            .fence_sync_objects
            .then(|| unsafe { cx.fence_sync(glow::SYNC_GPU_COMMANDS_COMPLETE, 0).ok() })
            .flatten();

        cx.swap_buffers()?;

        Ok(Fence {
            context: self.clone(),
            fence,
        })
    }
}

impl Drop for Buffer<'_> {
    fn drop(&mut self) {
        if let Ok(cx) = self.context.0.activate() {
            unsafe { cx.delete_buffer(self.buffer) };
        }
    }
}

impl Drop for Texture<'_> {
    fn drop(&mut self) {
        if let Ok(cx) = self.context.0.activate() {
            cx.free_texture(self.texture);
        }
    }
}

impl Drop for Shader<'_> {
    fn drop(&mut self) {
        if let Ok(cx) = self.context.0.activate()
            && let Some(shader) = Rc::get_mut(&mut self.shader)
        {
            cx.free_program(shader.program);
        }
    }
}

impl Drop for Pipeline<'_> {
    fn drop(&mut self) {
        if let Ok(cx) = self.context.0.activate() {
            if let Some(shader) = Rc::get_mut(&mut self.shader) {
                cx.free_program(shader.program);
            }

            cx.free_vertex_array(self.vertex_array);
        }
    }
}

impl Drop for Framebuffer<'_> {
    fn drop(&mut self) {
        if let Ok(cx) = self.context.0.activate() {
            if let Some(framebuffer) = self.framebuffer {
                cx.free_framebuffer(framebuffer);
            }

            if let Some(depth) = self.depth.take() {
                depth.storage.delete(cx);
            }

            for color in self.color.drain(..) {
                color.storage.delete(cx);
            }
        }
    }
}

impl Drop for Fence<'_> {
    fn drop(&mut self) {
        if let Ok(cx) = self.context.0.activate()
            && let Some(fence) = self.fence
        {
            unsafe { cx.delete_sync(fence) };
        }
    }
}

impl Drop for Query<'_> {
    fn drop(&mut self) {
        if let Ok(cx) = self.context.0.activate() {
            match self.state.get() {
                QueryState::Begun(gl_query) => {
                    cx.end_query(gl_query, self.type_);
                    cx.free_query(gl_query);
                }
                QueryState::Ended(gl_query) => {
                    cx.free_query(gl_query);
                }
                QueryState::Available(_) => {}
            }
        }
    }
}

impl Debug for Context<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("opengl::Context").finish_non_exhaustive()
    }
}

impl Debug for Buffer<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("opengl::Buffer")
            .field("raw", &self.buffer.0.get())
            .field("role", &self.role)
            .field("capacity", &self.capacity)
            .finish_non_exhaustive()
    }
}

impl Debug for Texture<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("opengl::Texture")
            .field("raw", &self.texture.0.get())
            .field("width", &self.width)
            .field("height", &self.height)
            .finish_non_exhaustive()
    }
}

impl Debug for Framebuffer<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("opengl::Framebuffer")
            .field("raw", &self.framebuffer.map_or_default(|x| x.0.get()))
            .finish_non_exhaustive()
    }
}

impl Debug for Shader<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("opengl::Shader")
            .field("raw", &self.shader.program.0.get())
            .finish_non_exhaustive()
    }
}

impl Debug for Fence<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("opengl::Fence")
            .field("raw", &self.fence.map_or_default(|x| x.0.addr()))
            .finish_non_exhaustive()
    }
}

impl Debug for Pipeline<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("opengl::Pipeline")
            .field("raw", &self.shader.program.0.get())
            .field("topology", &self.topology)
            .field("blend", &self.color_blend)
            .field("depth_test", &self.depth_test)
            .field("depth_write", &self.depth_write)
            .field("stencil_cw", &self.stencil_cw)
            .field("stencil_ccw", &self.stencil_ccw)
            .field("cull_cw", &self.cull_cw)
            .field("cull_ccw", &self.cull_ccw)
            .finish_non_exhaustive()
    }
}

impl Debug for Query<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        // TODO: make it nicer
        f.debug_struct("opengl::Query").finish_non_exhaustive()
    }
}
