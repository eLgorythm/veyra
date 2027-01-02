//! Veyra layout engine — DOM + computed styles → layout tree + geometry.
//!
//! Own implementation (no Taffy, no other layout engine): the layout
//! tree is an owned `Vec`-based snapshot of the document at layout
//! time, rebuilt when dirty. Geometry is NOT stored in DOM nodes.
//!
//! Coordinate system: origin = top-left of the initial containing
//! block (the viewport, default 800×600 unless the caller passes
//! another size); x → right, y → down; all units CSS px (`f32`);
//! fractional px are kept, no rounding in M3.
//!
//! Text measurement goes through the `TextMeasurer` trait. The
//! default `FallbackMeasurer` is an estimator (documented in
//! `text.rs`); `RealFontMeasurer` (feature `real-text`, default off)
//! shapes with fontdb + rustybuzz.

pub mod anchor;
pub mod build;
pub mod flex;
pub mod geometry;
pub mod grid;
pub mod incremental;
pub mod inline;
pub mod layout;
pub mod lengths;
pub mod probe_stats;
pub mod text;
pub mod tree;

pub use geometry::{BoxModel, EdgeSizes, LayoutPoint, LayoutRect, LayoutSize, Px};
pub use incremental::{ReuseCache, ReuseStats};
pub use layout::{
    layout_document, layout_document_with_intrinsic, layout_document_with_reuse,
    LayoutConstraints, LayoutContext, LayoutEngine,
};
pub use probe_stats::{
    phase_stats, probe_stats, reset_phase_stats, reset_probe_stats, sub_stats,
    suppress_phase_timing, LayoutPhaseStats, Phase, PhaseStats, PhaseTimer, ProbeStats,
    SubBucket, SubStats, SuppressPhaseTiming, ALL_PHASES,
};
pub use text::{FallbackMeasurer, FixedMeasurer, MeasurerStats, TextMeasurer};
#[cfg(feature = "real-text")]
pub use text::RealFontMeasurer;
pub use tree::{Display, InlineFragment, LayoutNode, LayoutTree, LineBox, Overflow, Position};

/// The layout box type: the plan's `LayoutBox` is `LayoutNode`.
pub type LayoutBox = LayoutNode;
