use std::mem::DropGuard;

use crate::context::ActiveContext;
use glow::HasContext;
use picogpu_core::{BufferRole, Error};

pub struct ShaderData {
    pub program: glow::Program,
    pub buffers: Vec<Option<BindingBuffer>>,
    pub textures: Vec<Option<BindingTexture>>,
    pub uniforms: Vec<BindingUniform>,
}

impl ShaderData {
    pub fn new(
        cx: ActiveContext,
        program: glow::Program,
        buffer_bindings: &[&str],
        texture_bindings: &[&str],
        uniform_bindings: &[(u32, &str)],
    ) -> Result<Self, Error> {
        unsafe {
            let program = DropGuard::new(program, |program| {
                cx.free_program(program);
            });

            Ok(Self {
                buffers: BindingBuffer::prepare(cx, *program, buffer_bindings)?,
                textures: BindingTexture::prepare(cx, *program, texture_bindings)?,
                uniforms: BindingUniform::prepare(cx, *program, uniform_bindings)?,
                program: DropGuard::dismiss(program),
            })
        }
    }
}

/// A buffer binding of a shader program.
#[derive(Debug, Clone, Copy)]
pub struct BindingBuffer {
    pub index: u32,
    pub size: u32,
    pub role: BufferRole,
}

/// A texture binding of a shader program.
#[derive(Debug, Clone, Copy)]
pub struct BindingTexture {
    pub index: u32,
    pub target: u32,
}

/// A uniform of a shader program. Used for "implementing" push-constants in OpenGL.
#[derive(Debug, Clone, Copy)]
pub struct BindingUniform {
    pub start: u32,
    pub end: u32,

    pub location: glow::NativeUniformLocation,
    pub upload: UniformUploadFn,
}

impl BindingBuffer {
    /// Precompute index and limits for each buffer binding in the shader program.
    pub unsafe fn prepare(
        cx: ActiveContext,
        program: glow::Program,
        bindings: &[&str],
    ) -> Result<Vec<Option<Self>>, Error> {
        let mut ubo_count = 0;
        let mut ssbo_count = 0;

        let features = cx.features();
        bindings
            .iter()
            .map(|binding| unsafe {
                if features.uniform_buffers
                    && let Some(binding_point) = cx.get_uniform_block_index(program, binding)
                {
                    if ubo_count >= features.max_uniform_buffer_bindings {
                        return Err(Error::UnsupportedBinding);
                    }

                    let index = ubo_count;
                    ubo_count += 1;

                    cx.uniform_block_binding(program, binding_point, index);
                    let size = cx.get_active_uniform_block_parameter_i32(
                        program,
                        binding_point,
                        glow::UNIFORM_BLOCK_DATA_SIZE,
                    ) as u32;

                    return Ok(Some(Self {
                        index,
                        size,
                        role: BufferRole::Uniform,
                    }));
                }

                if features.storage_buffers
                    && let Some(binding_point) = cx.get_shader_storage_block_index(program, binding)
                {
                    if ssbo_count >= features.max_storage_buffer_bindings {
                        return Err(Error::UnsupportedBinding);
                    }

                    let index = ssbo_count;
                    ssbo_count += 1;

                    cx.shader_storage_block_binding(program, binding_point, index);
                    let data = cx.get_program_resource_i32(
                        program,
                        glow::SHADER_STORAGE_BLOCK,
                        binding_point,
                        &[glow::BUFFER_DATA_SIZE],
                    );

                    return Ok(Some(Self {
                        index,
                        size: data.first().copied().unwrap_or(0) as u32,
                        role: BufferRole::Storage,
                    }));
                }

                Ok(None)
            })
            .collect()
    }
}

impl BindingTexture {
    /// Precompute index for each texture binding in the shader program.
    pub unsafe fn prepare(
        cx: ActiveContext,
        program: glow::Program,
        bindings: &[&str],
    ) -> Result<Vec<Option<Self>>, Error> {
        cx.set_program(program);

        let mut texture_index = 0;
        let uniforms = unsafe { cx.get_uniform_indices(program, bindings) };

        bindings
            .iter()
            .zip(uniforms)
            .map(|(binding, uniform)| unsafe {
                let Some(uniform) = uniform else {
                    return Ok(None); // unbound
                };

                let Some(location) = cx.get_uniform_location(program, binding) else {
                    return Ok(None); // unbound
                };

                let Some(info) = cx.get_active_uniform(program, uniform) else {
                    return Ok(None); // unbound
                };

                if texture_index >= cx.features().max_texture_image_units {
                    return Err(Error::UnsupportedBinding); // too many image units
                }

                let target = match info.utype {
                    glow::SAMPLER_2D => glow::TEXTURE_2D,
                    glow::SAMPLER_2D_MULTISAMPLE => glow::TEXTURE_2D_MULTISAMPLE,
                    _ => return Err(Error::UnsupportedBinding), // wrong type
                };

                let index = texture_index;
                texture_index += 1;
                cx.uniform_1_i32(Some(&location), index as i32);
                Ok(Some(Self { index, target }))
            })
            .collect()
    }
}

impl BindingUniform {
    /// Query a list of uniforms to use as push constants for a shader program.
    pub unsafe fn prepare(
        cx: ActiveContext,
        program: glow::Program,
        uniforms: &[(u32, &str)],
    ) -> Result<Vec<Self>, Error> {
        let indices =
            unsafe { cx.get_uniform_indices(program, &uniforms.iter().map(|(_, name)| *name).collect::<Vec<_>>()) };

        uniforms
            .iter()
            .zip(indices)
            .filter_map(|((offset, name), index)| unsafe {
                let index = index?;
                let info = cx.get_active_uniform(program, index)?;
                let location = cx.get_uniform_location(program, name)?;
                let size = match uniform_element_size_for(info.utype) {
                    Some(size) => size,
                    None => return Some(Err(Error::UnsupportedBinding)),
                };

                if offset % 4 != 0 {
                    // unaligned :p
                    return Some(Err(Error::UnsupportedBinding));
                }

                if offset + size > cx.features().max_uniform_size {
                    return Some(Err(Error::UnsupportedBinding));
                }

                let upload = create_upload_fn_for_uniform(info.utype);

                Some(Ok(BindingUniform {
                    start: *offset,
                    end: offset + size,
                    location,
                    upload,
                }))
            })
            .collect()
    }
}

pub type UniformUploadFn = unsafe fn(&glow::Context, glow::NativeUniformLocation, &[u8]);

/// Get size for a single element of the given uniform type.
///
/// Returns `None` if the type is unsupported.
fn uniform_element_size_for(utype: u32) -> Option<u32> {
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
fn create_upload_fn_for_uniform(utype: u32) -> UniformUploadFn {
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
