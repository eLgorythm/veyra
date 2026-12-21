//! Compositor for Veyra Core (Milestone 5): layers, damage
//! tracking, frame scheduling, and software presentation.
//!
//! The compositor consumes the cached display list + layout tree
//! and never re-runs style, layout, or paint. Layers are built
//! from the display list's group markers (see [`layer`]);
//! scrolling a layer moves its cached raster without
//! re-rasterizing anything (see [`compositor`]).
//!
//! There is deliberately NO wgpu backend in M5: the wgpu spike
//! found no adapter in this sandbox (see
//! `docs/COMPOSITOR_EVALUATION.md`), so the `wgpu` feature and the
//! `WgpuBackend` type do not exist. The only presentation backend
//! is the software backend (feature `skia`, default ON).

pub mod backend;
pub mod compositor;
pub mod damage;
pub mod layer;
pub mod scheduler;

pub use backend::{CompositorBackend, NullBackend};
#[cfg(feature = "skia")]
pub use backend::SoftwareBackend;
pub use compositor::{Compositor, FrameOutput};
pub use damage::{DamageTracker, MAX_DAMAGE_RECTS};
pub use layer::{build_layers, Layer, LayerId, ScrollState};
pub use scheduler::{FrameReason, FrameScheduler, DEFAULT_FRAME_BUDGET};
