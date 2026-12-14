// SPDX-License-Identifier: Apache-2.0
//! pcbcraft's placement on the GPU, natively: the driver (wgpu: Metal on a Mac, Vulkan or DX12
//! elsewhere) of the shader in the engine's `gplace` module, kept out of the engine so that the
//! engine needs nothing but the standard library. Everything else of the way is the engine's,
//! here again under the same names.

pub use pcbcraft::gplace::*;

pub mod gpu;
