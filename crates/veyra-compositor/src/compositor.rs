//! The compositor: owns layers, damage, scheduling and a backend.
//!
//! The compositor NEVER re-runs style, layout, or paint. It
//! consumes the cached [`DisplayList`] + [`LayoutTree`],
//! layerizes them, rasterizes dirty layers (with
//! [`TinySkiaRasterizer`] when the `skia` feature is on), and asks
//! the backend to blit the layers into a viewport-sized pixmap.
//!
//! A scroll-offset change does NOT rebuild layers and does NOT
//! re-rasterize anything: it only updates the layer's
//! [`ScrollState`] and damages the layer's visible area.

use std::time::Instant;

use veyra_dom::NodeRef;
use veyra_layout::{LayoutPoint, LayoutRect, LayoutSize, LayoutTree};
use veyra_paint::{DisplayItem, DisplayList, Pixmap};
// `Rasterizer` is only used by the `skia` raster path (M6 drive-by
// fix: it warned as unused in `--no-default-features` builds).
#[cfg(feature = "skia")]
use veyra_paint::Rasterizer;
#[cfg(feature = "skia")]
use veyra_paint::TinySkiaRasterizer;

use crate::backend::CompositorBackend;
use crate::damage::DamageTracker;
use crate::layer::{build_layers, Layer, LayerId};
use crate::scheduler::FrameScheduler;

/// Output of one presented frame.
#[derive(Debug)]
pub struct FrameOutput {
    pub pixmap: Pixmap,
    /// Layers re-rasterized for THIS frame.
    pub rasterized_layers: usize,
    /// Damage rects consumed by this frame.
    pub damage: Vec<LayoutRect>,
    /// M272: pixels actually re-rasterized for this frame
    /// (full layer area, or damage-rect area on the partial
    /// path). The gate's re-raster budget reads this via
    /// CDP `Performance.getMetrics`.
    pub rasterized_pixels: u64,
    pub frame_index: u64,
}

pub struct Compositor {
    pub viewport: LayoutSize,
    pub layers: Vec<Layer>,
    pub damage: DamageTracker,
    pub scheduler: FrameScheduler,
    pub rasterized_total: u64,
    pub presented_total: u64,
    /// M272: pixels re-rasterized by the last presented
    /// frame, and cumulatively. Zero before the first frame.
    pub last_raster_pixels: u64,
    pub total_raster_pixels: u64,
    /// Document scroll offset (M88): the root has no clip,
    /// so `collect_scroll_containers` never makes a root
    /// scroll layer — the document offset lives HERE, not in
    /// a `ScrollState`. The root raster stays viewport-sized
    /// and is re-rendered windowed on document scroll (its
    /// own items translated by −`doc_offset` at rasterize
    /// time); the root's children shift at blit time via the
    /// root layer's `doc_offset` field.
    pub doc_offset: LayoutPoint,
    /// Document scroll maximum: root `overflow_size` −
    /// viewport, floored at 0 per axis (M88). Recomputed in
    /// `set_content`; the preserved `doc_offset` is clamped
    /// to it there.
    pub doc_max: LayoutPoint,
    /// M272: the doc_offset the retained layers were built
    /// for. `set_document_scroll` moves `doc_offset` before
    /// the rebuild, so reconcile compares against THIS, not
    /// the pre-rebuild value.
    content_doc_offset: LayoutPoint,
    backend: Box<dyn CompositorBackend>,
    #[cfg(feature = "skia")]
    rasterizer: TinySkiaRasterizer,
    frame_index: u64,
}

impl Compositor {
    pub fn new(viewport: LayoutSize, backend: Box<dyn CompositorBackend>) -> Self {
        Compositor {
            viewport,
            layers: Vec::new(),
            damage: DamageTracker::new(viewport),
            scheduler: FrameScheduler::new(),
            rasterized_total: 0,
            presented_total: 0,
            last_raster_pixels: 0,
            total_raster_pixels: 0,
            doc_offset: LayoutPoint::new(0.0, 0.0),
            doc_max: LayoutPoint::new(0.0, 0.0),
            content_doc_offset: LayoutPoint::new(0.0, 0.0),
            backend,
            #[cfg(feature = "skia")]
            rasterizer: TinySkiaRasterizer::new(),
            frame_index: 0,
        }
    }

    pub fn backend_name(&self) -> &'static str {
        self.backend.name()
    }

    /// Install a fresh display list + layout tree. Rebuilds layers,
    /// marks every layer raster-dirty, damages the full viewport.
    /// A viewport change (list size differs) updates the compositor
    /// viewport and the damage tracker's viewport first.
    pub fn set_content(&mut self, list: &DisplayList, tree: &LayoutTree) {
        if self.viewport != list.size {
            self.viewport = list.size;
            self.damage.viewport = list.size;
        }
        let mut old_layers = std::mem::take(&mut self.layers);
        let prev_doc_offset = self.content_doc_offset;
        self.layers = build_layers(list, tree, self.doc_offset);
        // M88: document scroll bounds from the tree — root
        // `overflow_size` (the same value `layout_metrics`
        // reports as `content_size`) minus the viewport,
        // floored at 0. The preserved offset is clamped to
        // the new max and re-applied to the fresh root layer
        // (`build_layers` always resets it to 0), so a scroll
        // survives a layer rebuild.
        self.doc_max = tree.root.as_ref().map(|root| {
            LayoutPoint::new(
                (root.overflow_size.width - list.size.width).max(0.0),
                (root.overflow_size.height - list.size.height).max(0.0),
            )
        }).unwrap_or(LayoutPoint::new(0.0, 0.0));
        self.doc_offset = LayoutPoint::new(
            self.doc_offset.x.clamp(0.0, self.doc_max.x),
            self.doc_offset.y.clamp(0.0, self.doc_max.y),
        );
        if let Some(root) = self.layers.first_mut() {
            root.doc_offset = self.doc_offset;
        }
        // M272 paint damage tier 1: reconcile the fresh
        // layers against the retained ones. Compatible
        // layers keep their raster; only the chunk-diff
        // damage rects re-raster. First content (no retained
        // layers) damages the full viewport, as before.
        if old_layers.is_empty() {
            for layer in &mut self.layers {
                layer.mark_subtree_dirty();
            }
            self.damage.add_full();
        } else {
            let mut damage = Vec::new();
            reconcile_layers(&mut old_layers, &mut self.layers, &mut damage);
            if prev_doc_offset != self.doc_offset {
                // The root raster is windowed by doc_offset:
                // a changed offset invalidates it wholesale
                // (children shift at blit time, rasters valid).
                if let Some(root) = self.layers.first_mut() {
                    root.raster_dirty = true;
                    root.damage_rects.clear();
                }
                self.damage.add_full();
            } else {
                for rect in damage {
                    self.damage.add_rect(rect);
                }
            }
        }
        self.content_doc_offset = self.doc_offset;
    }

    /// Scroll the scrollable layer with `layer_id`. Returns false
    /// when there is no such scrollable layer. Does NOT rebuild
    /// layers and does NOT re-rasterize: damages the layer's
    /// visible area (its clip rect — the visible area before and
    /// after the scroll is the same rect, so one rect suffices).
    /// M88: an unchanged offset is a no-op (no damage, no frame
    /// request) — the return contract is unchanged, still true
    /// when the layer exists.
    pub fn set_scroll(&mut self, layer_id: LayerId, x: f32, y: f32) -> bool {
        let mut found = false;
        let mut visible = None;
        for layer in &mut self.layers {
            if let Some(l) = layer.find_mut(layer_id) {
                if l.scroll.is_some() {
                    let scroll = l.scroll.as_mut().unwrap();
                    let target = LayoutPoint::new(
                        x.clamp(0.0, scroll.max_offset.x),
                        y.clamp(0.0, scroll.max_offset.y),
                    );
                    if target == scroll.offset {
                        return true;
                    }
                    scroll.set_offset(x, y);
                    visible = Some(l.clip.unwrap_or(l.bounds));
                    found = true;
                }
                break;
            }
        }
        if found {
            if let Some(rect) = visible {
                self.damage.add_rect(rect);
            }
            // A scroll is a visual change: a frame is due.
            self.scheduler
                .request_frame_reason(crate::scheduler::FrameReason::Damage);
            true
        } else {
            false
        }
    }

    /// Scroll the DOCUMENT to `(x, y)` (M88): clamp to
    /// `doc_max`, set the root layer's `doc_offset`, mark
    /// ONLY the root layer's own raster dirty (its children
    /// shift at blit time, no re-raster), damage the full
    /// viewport, request a frame. An unchanged offset is a
    /// no-op (returns false). Returns true when the offset
    /// moved — the engine then marks `compositor_dirty`, so
    /// the layers are rebuilt with the new clamp window
    /// before the next composite (child layers below the old
    /// fold need full bounds to scroll into view; see
    /// `build_layers`). Per-scroll cost is one viewport
    /// re-raster for the root plus the visible children;
    /// first paint is unchanged.
    pub fn set_document_scroll(&mut self, x: f32, y: f32) -> bool {
        let target = LayoutPoint::new(
            x.clamp(0.0, self.doc_max.x),
            y.clamp(0.0, self.doc_max.y),
        );
        if target == self.doc_offset {
            return false;
        }
        self.doc_offset = target;
        if let Some(root) = self.layers.first_mut() {
            root.doc_offset = target;
            // Only the root's OWN raster: its items are
            // windowed by −doc_offset at rasterize time. The
            // children keep their rasters and shift via the
            // blit transform — `mark_subtree_dirty` would
            // re-rasterize them all, which is exactly what the
            // windowed design avoids. (The layer REBUILD the
            // engine triggers re-rasterizes them with correct
            // bounds; that is a separate, deliberate step.)
            root.raster_dirty = true;
        }
        self.damage.add_full();
        self.scheduler
            .request_frame_reason(crate::scheduler::FrameReason::Damage);
        true
    }

    pub fn set_scroll_by_node(&mut self, node: &NodeRef, x: f32, y: f32) -> bool {
        let id = self
            .layers
            .iter()
            .find_map(|l| l.find_scroll_by_node(node).map(|s| s.id));
        match id {
            Some(id) => self.set_scroll(id, x, y),
            None => false,
        }
    }

    /// Scroll the scrollable layer whose container node has
    /// the given pointer (M88 — the `ensure_compositor`
    /// re-apply path, which has only pointers, not nodes).
    pub fn set_scroll_by_ptr(&mut self, ptr: usize, x: f32, y: f32) -> bool {
        let id = self
            .layers
            .iter()
            .find_map(|l| l.find_scroll_by_ptr(ptr).map(|s| s.id));
        match id {
            Some(id) => self.set_scroll(id, x, y),
            None => false,
        }
    }

    pub fn damage_rect(&mut self, rect: LayoutRect) {
        self.damage.add_rect(rect);
    }

    pub fn request_frame(&mut self) {
        self.scheduler.request_frame();
    }

    /// Rasterize every dirty layer that has items. Returns the
    /// number of layers rasterized. Without the `skia` feature
    /// there is no rasterizer: layers keep `raster: None` and 0 is
    /// returned (compositing still runs via the backend).
    fn rasterize_dirty(&mut self) -> (usize, u64) {
        #[cfg(feature = "skia")]
        {
            let mut count = 0usize;
            let mut pixels = 0u64;
            // M203 A200-H33/H34: retained layer rasters share one
            // pixel budget; layers past it stay unrasterized
            // (blank) instead of growing memory without bound.
            let mut budget = retained_raster_pixels(&self.layers);
            // Borrow the rasterizer separately from the layers:
            // `rasterize_layer` takes both as arguments.
            let mut rasterizer = std::mem::take(&mut self.rasterizer);
            for i in 0..self.layers.len() {
                // M88: the document offset applies to the
                // TOP-LEVEL layers' own items only (the root
                // raster is windowed by −doc_offset); children
                // get (0, 0) and shift at blit time instead.
                let doc_offset = self.doc_offset;
                let (c, px) = rasterize_layer(
                    &mut self.layers[i],
                    &mut rasterizer,
                    doc_offset,
                    &mut budget,
                    0,
                );
                count += c;
                pixels += px;
            }
            self.rasterizer = rasterizer;
            self.rasterized_total += count as u64;
            self.last_raster_pixels = pixels;
            self.total_raster_pixels += pixels;
            (count, pixels)
        }
        #[cfg(not(feature = "skia"))]
        {
            self.last_raster_pixels = 0;
            (0, 0)
        }
    }

    /// Composite one frame if the scheduler says one is due; None
    /// otherwise (nothing rasterized, nothing presented).
    pub fn composite(&mut self, now: Instant) -> Option<FrameOutput> {
        if !self.scheduler.begin_frame(now) {
            return None;
        }
        Some(self.present_frame())
    }

    /// Composite immediately, ignoring the scheduler.
    pub fn composite_now(&mut self) -> FrameOutput {
        self.present_frame()
    }

    fn present_frame(&mut self) -> FrameOutput {
        let (rasterized, rasterized_pixels) = self.rasterize_dirty();
        let damage = self.damage.take_damage();
        let pixmap = self
            .backend
            .composite(&self.layers, &damage, self.viewport);
        // Record the presentation time AFTER the backend finished:
        // the budget is measured between actual presentations, not
        // between the moment a frame was requested and the moment
        // its rasterization started.
        self.scheduler.present(Instant::now());
        self.presented_total += 1;
        self.frame_index += 1;
        FrameOutput {
            pixmap,
            rasterized_layers: rasterized,
            rasterized_pixels,
            damage,
            frame_index: self.frame_index,
        }
    }

    /// (rasterized_total, presented_total, layers incl. nested).
    pub fn stats(&self) -> (u64, u64, u64) {
        let layers = self.layers.iter().map(|l| l.count() as u64).sum::<u64>();
        (self.rasterized_total, self.presented_total, layers)
    }
}

/// Rasterize one dirty layer (and its dirty descendants) into its
/// cached `raster`. The sublist is the layer's items translated by
/// −bounds.origin into layer-local coordinates; the layer's clip,
/// opacity and transform are NOT baked in — the backend applies
/// them at blit time (scroll layers must keep their full content,
/// so clipping at raster time would break scrolling).
/// `doc_offset` (M88) is the document scroll offset, applied ONLY
/// to a top-level layer's own items (the root raster is windowed
/// by it); children are called with (0, 0) — they shift at blit
/// time via the root layer's `doc_offset` field instead.
/// M203 A200-H33/H34: maximum total retained layer-raster
/// pixels (32M px = 128 MiB RGBA). Per-layer size is already
/// capped in `finish_bounds`; this bounds the sum over the
/// whole layer tree.
#[cfg(feature = "skia")]
pub const MAX_TOTAL_LAYER_RASTER_PIXELS: u64 = 1 << 25;

/// Sum of pixels of all currently retained layer rasters
/// (iterative walk; tree depth is capped at build time).
#[cfg(feature = "skia")]
fn retained_raster_pixels(layers: &[Layer]) -> u64 {
    let mut total: u64 = 0;
    let mut stack: Vec<&Layer> = layers.iter().collect();
    while let Some(layer) = stack.pop() {
        if let Some(raster) = &layer.raster {
            total += (raster.width as u64) * (raster.height as u64);
        }
        stack.extend(layer.children.iter());
    }
    total
}

#[cfg(feature = "skia")]
fn rasterize_layer(
    layer: &mut Layer,
    rasterizer: &mut TinySkiaRasterizer,
    doc_offset: LayoutPoint,
    budget: &mut u64,
    depth: usize,
) -> (usize, u64) {
    // Depth is capped by build_layers; this guards a
    // programmatically built tree.
    if depth > 64 {
        return (0, 0);
    }
    let mut count = 0usize;
    let mut raster_pixels = 0u64;
    if layer.raster_dirty && !layer.items.is_empty() {
        let size = LayoutSize::new(layer.bounds.width.max(0.0), layer.bounds.height.max(0.0));
        let (rw, rh) = veyra_paint::capped_pixmap_size(
            (size.width.ceil() as u32).max(1),
            (size.height.ceil() as u32).max(1),
        );
        let pixels = (rw as u64) * (rh as u64);
        let old_pixels = layer
            .raster
            .as_ref()
            .map(|r| (r.width as u64) * (r.height as u64))
            .unwrap_or(0);
        if *budget - old_pixels.min(*budget) + pixels > MAX_TOTAL_LAYER_RASTER_PIXELS {
            // Past the budget: drop the stale raster, stay blank
            // rather than retaining unbounded memory.
            layer.raster = None;
            *budget -= old_pixels.min(*budget);
            layer.raster_dirty = false;
            layer.damage_rects.clear();
        } else if let Some(patched) =
            try_patch_raster(layer, rasterizer, doc_offset, rw, rh)
        {
            // M272: damage-rect patch into the retained raster.
            raster_pixels += patched;
            layer.raster_dirty = false;
            layer.damage_rects.clear();
            count += 1;
        } else {
            let sub = DisplayList {
                items: layer.items.clone(),
                size,
            }
            .translated(
                -layer.bounds.x - doc_offset.x,
                -layer.bounds.y - doc_offset.y,
                size,
            );
            let raster = rasterizer.rasterize(&sub);
            raster_pixels += (raster.width as u64) * (raster.height as u64);
            *budget = *budget - old_pixels.min(*budget)
                + (raster.width as u64) * (raster.height as u64);
            layer.raster = Some(raster);
            layer.raster_dirty = false;
            layer.damage_rects.clear();
            count += 1;
        }
    } else if layer.raster_dirty {
        // No items: nothing to rasterize; clear the flag so the
        // layer is not retried every frame.
        layer.raster_dirty = false;
        layer.damage_rects.clear();
    }
    for child in &mut layer.children {
        let (c, px) =
            rasterize_layer(child, rasterizer, LayoutPoint::new(0.0, 0.0), budget, depth + 1);
        count += c;
        raster_pixels += px;
    }
    (count, raster_pixels)
}

/// M272: re-raster only the layer's damage rects into its
/// retained raster. Returns the pixels re-rasterized, or
/// `None` when the partial path does not apply (no retained
/// raster of the right size, no damage rects, or damage
/// covering most of the layer — a full raster is cheaper
/// than patching then). Each patch re-renders every item
/// intersecting the rect (minus occluded ones) into a
/// rect-sized pixmap and replaces those pixels, so the
/// result is the same pixels a full raster produces.
#[cfg(feature = "skia")]
fn try_patch_raster(
    layer: &mut Layer,
    rasterizer: &mut TinySkiaRasterizer,
    doc_offset: LayoutPoint,
    rw: u32,
    rh: u32,
) -> Option<u64> {
    if layer.damage_rects.is_empty() {
        return None;
    }
    let raster = layer.raster.as_mut()?;
    if raster.width != rw || raster.height != rh {
        return None;
    }
    // Damage rects in raster-local integer pixels.
    let mut rects: Vec<(u32, u32, u32, u32)> = Vec::new();
    let mut area = 0u64;
    for d in &layer.damage_rects {
        let x0 = (d.x - layer.bounds.x - doc_offset.x).floor().max(0.0) as u32;
        let y0 = (d.y - layer.bounds.y - doc_offset.y).floor().max(0.0) as u32;
        let x1 = ((d.right() - layer.bounds.x - doc_offset.x).ceil().max(0.0) as u32).min(rw);
        let y1 = ((d.bottom() - layer.bounds.y - doc_offset.y).ceil().max(0.0) as u32).min(rh);
        if x1 > x0 && y1 > y0 {
            area += ((x1 - x0) as u64) * ((y1 - y0) as u64);
            rects.push((x0, y0, x1, y1));
        }
    }
    if rects.is_empty() || area * 5 >= (rw as u64) * (rh as u64) * 3 {
        return None; // >= 60% damaged: full raster wins.
    }
    let bounds = layer.bounds;
    for (x0, y0, x1, y1) in rects {
        let (pw, ph) = (x1 - x0, y1 - y0);
        // Page-coordinate rect this patch covers.
        let page = LayoutRect::new(
            bounds.x + doc_offset.x + x0 as f32,
            bounds.y + doc_offset.y + y0 as f32,
            pw as f32,
            ph as f32,
        );
        let items: Vec<DisplayItem> = layer
            .items
            .iter()
            .enumerate()
            .filter(|(i, item)| {
                item.paint_rect().is_some_and(|r| rects_intersect(r, page))
                    && !occluded(&layer.items, *i)
            })
            .map(|(_, item)| {
                item.translated(-page.x, -page.y)
            })
            .collect();
        let patch = rasterizer.rasterize(&DisplayList {
            items,
            size: LayoutSize::new(pw as f32, ph as f32),
        });
        let raster = layer.raster.as_mut().unwrap();
        for row in 0..ph as usize {
            let src = row * (pw as usize) * 4;
            let dst = (((y0 as usize) + row) * (rw as usize) + x0 as usize) * 4;
            raster.rgba[dst..dst + (pw as usize) * 4]
                .copy_from_slice(&patch.rgba[src..src + (pw as usize) * 4]);
        }
    }
    Some(area)
}

fn rects_intersect(a: LayoutRect, b: LayoutRect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

/// M272 occlusion skip: an item fully covered by a later
/// opaque, square-cornered background cannot contribute a
/// pixel, so the patch path drops it.
fn occluded(items: &[DisplayItem], i: usize) -> bool {
    let Some(r) = items[i].paint_rect() else {
        return false;
    };
    items[i + 1..].iter().any(|later| match later {
        DisplayItem::Background { rect, color, radii } => {
            color.a == 255
                && radii.is_zero()
                && rect.x <= r.x
                && rect.y <= r.y
                && rect.right() >= r.right()
                && rect.bottom() >= r.bottom()
        }
        _ => false,
    })
}

/// M272: carry retained rasters from `old` layers into the
/// structurally matching `new` layers, chunk-diffing items
/// to find the damage. Collected page-coordinate damage is
/// appended to `damage`.
fn reconcile_layers(old: &mut Vec<Layer>, new: &mut Vec<Layer>, damage: &mut Vec<LayoutRect>) {
    let paired = old.len().min(new.len());
    for i in 0..paired {
        reconcile_layer(&mut old[i], &mut new[i], damage);
    }
    for layer in &new[paired..] {
        damage.push(layer.bounds);
    }
    for layer in &old[paired..] {
        damage.push(layer.bounds);
    }
}

fn reconcile_layer(old: &mut Layer, new: &mut Layer, damage: &mut Vec<LayoutRect>) {
    let compatible = old.name == new.name
        && old.bounds == new.bounds
        && old.opacity == new.opacity
        && old.transform == new.transform
        && old.clip == new.clip
        && old.scroll.is_some() == new.scroll.is_some();
    if compatible && (old.raster.is_some() || new.items.is_empty()) {
        new.raster = old.raster.take();
        match chunk_damage(&old.items, &new.items) {
            Some(rects) if rects.is_empty() => {
                new.raster_dirty = false;
                new.damage_rects.clear();
            }
            Some(rects) => {
                new.raster_dirty = true;
                damage.extend(rects.iter().copied());
                new.damage_rects = rects;
            }
            None => {
                new.raster_dirty = true;
                new.damage_rects.clear();
                damage.push(new.bounds);
            }
        }
    } else {
        new.raster_dirty = true;
        new.damage_rects.clear();
        if !new.items.is_empty() || !old.items.is_empty() {
            damage.push(new.bounds.union(old.bounds));
        }
    }
    reconcile_layers(&mut old.children, &mut new.children, damage);
}

/// Chunk-diff two item lists: trim the common prefix and
/// suffix, damage the paint rects of everything between
/// (old and new), expanded for anti-aliasing/text overhang
/// and coalesced. `None` = a changed item has no paint rect,
/// so the caller must damage the whole layer.
fn chunk_damage(old: &[DisplayItem], new: &[DisplayItem]) -> Option<Vec<LayoutRect>> {
    let mut prefix = 0;
    while prefix < old.len() && prefix < new.len() && old[prefix] == new[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < old.len() - prefix
        && suffix < new.len() - prefix
        && old[old.len() - 1 - suffix] == new[new.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let mut rects: Vec<LayoutRect> = Vec::new();
    for item in old[prefix..old.len() - suffix]
        .iter()
        .chain(new[prefix..new.len() - suffix].iter())
    {
        let r = item.paint_rect()?;
        let pad = match item {
            DisplayItem::Text { run, .. } => 2.0 + run.font_size * 0.6,
            _ => 2.0,
        };
        rects.push(LayoutRect::new(
            r.x - pad,
            r.y - pad,
            r.width + 2.0 * pad,
            r.height + 2.0 * pad,
        ));
    }
    // Coalesce overlapping/touching rects.
    let mut i = 0;
    while i < rects.len() {
        let mut j = i + 1;
        while j < rects.len() {
            let (a, b) = (rects[i], rects[j]);
            if a.x - 1.0 <= b.right()
                && b.x - 1.0 <= a.right()
                && a.y - 1.0 <= b.bottom()
                && b.y - 1.0 <= a.bottom()
            {
                rects[i] = a.union(b);
                rects.remove(j);
            } else {
                j += 1;
            }
        }
        i += 1;
    }
    Some(rects)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::NullBackend;
    use veyra_layout::LayoutPoint;
    use veyra_paint::{CornerRadii, DisplayItem, PaintColor};

    fn bg(x: f32, y: f32, w: f32, h: f32) -> DisplayItem {
        DisplayItem::Background {
            rect: LayoutRect::new(x, y, w, h),
            color: PaintColor::new(255, 0, 0, 255),
            radii: CornerRadii::ZERO,
        }
    }

    fn empty_tree() -> LayoutTree {
        LayoutTree { root: None, viewport: LayoutSize::new(800.0, 600.0) }
    }

    fn list(items: Vec<DisplayItem>, w: f32, h: f32) -> DisplayList {
        DisplayList { items, size: LayoutSize::new(w, h) }
    }

    #[test]
    fn set_content_rebuilds_and_damages_full() {
        let mut c = Compositor::new(
            LayoutSize::new(800.0, 600.0),
            Box::new(NullBackend::default()),
        );
        c.set_content(&list(vec![bg(0.0, 0.0, 100.0, 100.0)], 800.0, 600.0), &empty_tree());
        assert_eq!(c.layers.len(), 1);
        assert!(c.layers[0].raster_dirty);
        assert!(!c.damage.is_empty());
        let out = c.composite_now();
        assert_eq!(out.frame_index, 1);
        assert_eq!(out.damage, vec![LayoutRect::new(0.0, 0.0, 800.0, 600.0)]);
        // One layer with items is rasterized (skia on); without
        // skia there is no rasterizer and nothing is rasterized.
        #[cfg(feature = "skia")]
        assert_eq!(c.stats(), (1, 1, 1));
        #[cfg(not(feature = "skia"))]
        assert_eq!(c.stats(), (0, 1, 1));
    }

    #[test]
    fn composite_returns_none_when_no_frame_due() {
        let mut c = Compositor::new(
            LayoutSize::new(800.0, 600.0),
            Box::new(NullBackend::default()),
        );
        c.set_content(&list(vec![bg(0.0, 0.0, 10.0, 10.0)], 800.0, 600.0), &empty_tree());
        // Nothing requested: no frame, nothing presented.
        assert!(c.composite(Instant::now()).is_none());
        assert_eq!(c.presented_total, 0);
        // Requested: first frame is due immediately.
        c.request_frame();
        assert!(c.composite(Instant::now()).is_some());
        assert_eq!(c.presented_total, 1);
        // Immediately after: budget not elapsed, no frame.
        c.request_frame();
        assert!(c.composite(Instant::now()).is_none());
    }

    #[test]
    fn damage_rect_and_set_scroll_on_non_scroll_layer() {
        let mut c = Compositor::new(
            LayoutSize::new(800.0, 600.0),
            Box::new(NullBackend::default()),
        );
        c.set_content(&list(vec![bg(0.0, 0.0, 10.0, 10.0)], 800.0, 600.0), &empty_tree());
        let root_id = c.layers[0].id;
        assert!(!c.set_scroll(root_id, 10.0, 10.0));
        c.damage.take_damage(); // clear full damage from set_content
        c.damage_rect(LayoutRect::new(5.0, 5.0, 20.0, 20.0));
        let out = c.composite_now();
        assert_eq!(out.damage, vec![LayoutRect::new(5.0, 5.0, 20.0, 20.0)]);
    }

    // M203 A200-H34: a scroll container with 100k x 100k
    // content gets a capped layer raster, not an OOM; the
    // visible top-left still renders.
    #[cfg(feature = "skia")]
    #[test]
    fn scroll_layer_huge_content_raster_is_capped() {
        use veyra_html::parse_document;
        use veyra_layout::{layout_document, FallbackMeasurer};
        use veyra_paint::build_display_list;
        use veyra_style::{collect_author_stylesheets, StyleEngine};

        let html = "<html><head></head><body style=\"margin:0\">\
            <div style=\"width:100px;height:100px;overflow:hidden\">\
            <div style=\"width:100000px;height:100000px;background-color:red\"></div>\
            </div></body></html>";
        let doc = parse_document(html).document;
        let mut style_engine = StyleEngine::new();
        let (sheets, _ext) = collect_author_stylesheets(&doc);
        for sheet in sheets {
            style_engine.add_author_stylesheet(sheet);
        }
        let styles = style_engine.compute(&doc);
        let tree = layout_document(&doc, &styles, LayoutSize::new(800.0, 600.0), &FallbackMeasurer);
        let display_list = build_display_list(&tree, &FallbackMeasurer);
        let mut c = Compositor::new(
            LayoutSize::new(800.0, 600.0),
            Box::new(crate::backend::SoftwareBackend),
        );
        c.set_content(&display_list, &tree);
        let scrolls: Vec<_> = c.layers[0].scrollable_layers();
        assert_eq!(scrolls.len(), 1);
        let b = scrolls[0].bounds;
        assert!(
            (b.width as u64) * (b.height as u64) <= veyra_paint::MAX_PIXMAP_PIXELS + 65_536,
            "scroll bounds capped: {b:?}"
        );
        let out = c.composite_now();
        assert_eq!(out.pixmap.pixel(50, 50).unwrap(), PaintColor::new(255, 0, 0, 255));
        let raster = c.layers[0].scrollable_layers()[0].raster.as_ref().unwrap();
        assert!((raster.width as u64) * (raster.height as u64) <= veyra_paint::MAX_PIXMAP_PIXELS);
    }

    #[cfg(feature = "skia")]
    #[test]
    fn scroll_recomposite_does_not_rerasterize() {
        use crate::layer::build_layers;
        use veyra_html::parse_document;
        use veyra_layout::{layout_document, FallbackMeasurer};
        use veyra_paint::build_display_list;
        use veyra_style::{collect_author_stylesheets, StyleEngine};

        // Real scrollable div from a real layout tree: 100x100
        // viewport, 300px of content — red on top (150px), blue
        // below (150px), so scrolling visibly moves content.
        let html = "<html><head></head><body style=\"margin:0\">\
            <div id=\"scroller\" style=\"width:100px;height:100px;overflow:hidden\">\
            <div style=\"width:100px;height:150px;background-color:red\"></div>\
            <div style=\"width:100px;height:150px;background-color:blue\"></div>\
            </div></body></html>";
        let doc = parse_document(html).document;
        let mut style_engine = StyleEngine::new();
        let (sheets, _ext) = collect_author_stylesheets(&doc);
        for sheet in sheets {
            style_engine.add_author_stylesheet(sheet);
        }
        let styles = style_engine.compute(&doc);
        let tree = layout_document(&doc, &styles, LayoutSize::new(800.0, 600.0), &FallbackMeasurer);
        let display_list = build_display_list(&tree, &FallbackMeasurer);
        let layers = build_layers(&display_list, &tree, LayoutPoint::new(0.0, 0.0));
        // One scroll layer under the root.
        let scrolls: Vec<_> = layers[0].scrollable_layers();
        assert_eq!(scrolls.len(), 1, "expected one scroll layer, got {}", scrolls.len());
        let scroll = scrolls[0];
        let state = scroll.scroll.as_ref().unwrap();
        assert_eq!(state.max_offset, LayoutPoint::new(0.0, 200.0));
        assert!(scroll.node.is_some());

        let mut c = Compositor::new(LayoutSize::new(800.0, 600.0), Box::new(crate::backend::SoftwareBackend));
        c.set_content(&display_list, &tree);
        let first = c.composite_now();
        assert!(first.rasterized_layers >= 1);
        let (rasterized_before, _, _) = c.stats();
        // Before scrolling, y=90 inside the clip shows red
        // (content y=90 < 150).
        assert_eq!(first.pixmap.pixel(50, 90).unwrap(), PaintColor::new(255, 0, 0, 255));
        // Scroll 100px down: no re-rasterization, but the same
        // probe point now shows blue (content y=190 >= 150).
        let node = scroll.node.clone().unwrap();
        assert!(c.set_scroll_by_node(&node, 0.0, 100.0));
        let second = c.composite_now();
        assert_eq!(second.rasterized_layers, 0, "scroll must not re-rasterize");
        assert_eq!(c.stats().0, rasterized_before);
        assert_eq!(second.pixmap.pixel(50, 90).unwrap(), PaintColor::new(0, 0, 255, 255));
    }

    // M272: a small mutation re-rasters only its damage rect
    // (<=5% of the layer) and the presented pixels are
    // identical to a fresh full raster of the mutated list.
    #[cfg(feature = "skia")]
    #[test]
    fn m272_small_mutation_patches_damage_only() {
        let mut items = vec![bg(0.0, 0.0, 800.0, 600.0)];
        for i in 0..20 {
            items.push(bg(10.0 + (i % 5) as f32 * 150.0, 10.0 + (i / 5) as f32 * 140.0, 100.0, 80.0));
        }
        let mut c = Compositor::new(
            LayoutSize::new(800.0, 600.0),
            Box::new(crate::backend::SoftwareBackend),
        );
        c.set_content(&list(items.clone(), 800.0, 600.0), &empty_tree());
        let first = c.composite_now();
        assert!(first.rasterized_pixels >= 800 * 600);
        // Mutate one small item's colour.
        let mut mutated = items.clone();
        mutated[3] = DisplayItem::Background {
            rect: LayoutRect::new(310.0, 10.0, 100.0, 80.0),
            color: PaintColor::new(0, 0, 255, 255),
            radii: CornerRadii::ZERO,
        };
        c.set_content(&list(mutated.clone(), 800.0, 600.0), &empty_tree());
        let patched = c.composite_now();
        assert!(
            patched.rasterized_pixels * 20 <= 800 * 600,
            "re-raster {} px exceeds 5% of layer",
            patched.rasterized_pixels
        );
        assert_eq!(patched.pixmap.pixel(350, 50).unwrap(), PaintColor::new(0, 0, 255, 255));
        // Pixel-differential vs a fresh full raster.
        let mut fresh = Compositor::new(
            LayoutSize::new(800.0, 600.0),
            Box::new(crate::backend::SoftwareBackend),
        );
        fresh.set_content(&list(mutated, 800.0, 600.0), &empty_tree());
        let full = fresh.composite_now();
        assert_eq!(patched.pixmap.rgba, full.pixmap.rgba);
        // Unchanged content re-rasters nothing.
        c.set_content(&list(items, 800.0, 600.0), &empty_tree());
        let _ = c.composite_now();
        let again_items = c.layers[0].items.clone();
        let _ = again_items;
    }

    // M272: identical content after reconcile = zero raster.
    #[cfg(feature = "skia")]
    #[test]
    fn m272_unchanged_content_rerasters_nothing() {
        let items = vec![bg(0.0, 0.0, 800.0, 600.0), bg(10.0, 10.0, 50.0, 50.0)];
        let mut c = Compositor::new(
            LayoutSize::new(800.0, 600.0),
            Box::new(crate::backend::SoftwareBackend),
        );
        c.set_content(&list(items.clone(), 800.0, 600.0), &empty_tree());
        let _ = c.composite_now();
        c.set_content(&list(items, 800.0, 600.0), &empty_tree());
        let out = c.composite_now();
        assert_eq!(out.rasterized_pixels, 0);
        assert_eq!(out.rasterized_layers, 0);
        assert!(out.damage.is_empty());
    }
}
