#![doc = include_str!("../README.md")]
#![warn(missing_docs, missing_debug_implementations, missing_copy_implementations)]
//#![deny(clippy::unwrap_used, clippy::expect_used)]

mod context;

// #[cfg(feature = "metal")]
// pub mod metal;
#[cfg(feature = "opengl")]
pub mod opengl;
// #[cfg(feature = "vulkan")]
// pub mod vulkan;

pub use context::*;
