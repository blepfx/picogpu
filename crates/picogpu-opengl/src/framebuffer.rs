use crate::context::ActiveContext;
use glow::HasContext;
use picogpu_core::{DepthFormat, Error, StencilFormat, TextureFormat};
use std::mem::DropGuard;

pub struct FramebufferColor {
    pub storage: FramebufferStorage,
    pub format: TextureFormat,
}

pub struct FramebufferDepthStencil {
    pub storage: FramebufferStorage,
    pub depth: Option<DepthFormat>,
    pub stencil: Option<StencilFormat>,
}

#[derive(Debug, Clone, Copy)]
pub enum FramebufferStorage {
    Texture { texture: glow::Texture, target: u32 },
    Renderbuffer { renderbuffer: glow::Renderbuffer },
}

impl FramebufferStorage {
    #[allow(clippy::too_many_arguments)]
    pub fn create(
        cx: ActiveContext,
        attachment: u32,
        format: u32,
        width: u32,
        height: u32,
        bindable: bool,
    ) -> Result<Self, Error> {
        unsafe {
            if bindable {
                let texture = DropGuard::new(cx.create_texture().map_err(Error::Internal)?, |obj| {
                    cx.free_texture(obj)
                });

                cx.set_texture(glow::TEXTURE_2D, *texture, None);

                // dummy values because data is null, opengl is allowed to generate errors
                // if it doesnt match though :/
                let (dummy_format, dummy_ty) = match attachment {
                    glow::DEPTH_ATTACHMENT => (glow::DEPTH_COMPONENT, glow::FLOAT),
                    glow::STENCIL_ATTACHMENT => (glow::STENCIL_INDEX, glow::UNSIGNED_BYTE),
                    glow::DEPTH_STENCIL_ATTACHMENT => (
                        glow::DEPTH_STENCIL,
                        match format {
                            glow::DEPTH24_STENCIL8 => glow::UNSIGNED_INT_24_8,
                            glow::DEPTH32F_STENCIL8 => glow::FLOAT_32_UNSIGNED_INT_24_8_REV,
                            _ => unreachable!(),
                        },
                    ),
                    _ => (glow::RGBA, glow::UNSIGNED_BYTE),
                };

                cx.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    format as i32,
                    width as i32,
                    height as i32,
                    0,
                    dummy_format,
                    dummy_ty,
                    glow::PixelUnpackData::Slice(None),
                );

                cx.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
                cx.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                cx.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
                cx.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
                cx.framebuffer_texture_2d(glow::FRAMEBUFFER, attachment, glow::TEXTURE_2D, Some(*texture), 0);

                Ok(FramebufferStorage::Texture {
                    texture: DropGuard::dismiss(texture),
                    target: glow::TEXTURE_2D,
                })
            } else {
                let buffer = DropGuard::new(cx.create_renderbuffer().map_err(Error::Internal)?, |obj| {
                    cx.delete_renderbuffer(obj)
                });

                cx.bind_renderbuffer(glow::RENDERBUFFER, Some(*buffer));
                cx.renderbuffer_storage(glow::RENDERBUFFER, format, width as i32, height as i32);
                cx.framebuffer_renderbuffer(glow::FRAMEBUFFER, attachment, glow::RENDERBUFFER, Some(*buffer));

                Ok(FramebufferStorage::Renderbuffer {
                    renderbuffer: DropGuard::dismiss(buffer),
                })
            }
        }
    }

    pub fn texture(&self) -> Option<(u32, glow::Texture)> {
        match self {
            FramebufferStorage::Texture { target, texture } => Some((*target, *texture)),
            FramebufferStorage::Renderbuffer { .. } => None,
        }
    }

    pub fn delete(&self, cx: ActiveContext) {
        unsafe {
            match self {
                FramebufferStorage::Texture { texture, .. } => cx.free_texture(*texture),
                FramebufferStorage::Renderbuffer { renderbuffer } => cx.delete_renderbuffer(*renderbuffer),
            }
        }
    }
}
