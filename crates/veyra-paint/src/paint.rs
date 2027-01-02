//! Paint engine: owns the cached display list (Milestone 4).
//!
//! The display list is built fresh from the layout tree and cached
//! behind a dirty flag — paint never re-runs style or layout. The
//! engine only repaints when dirty, or when the layout tree pointer
//! changed.

use std::collections::HashMap;
use std::rc::Rc;

use veyra_layout::{LayoutTree, TextMeasurer};
use veyra_resource::DecodedImage;

use crate::display::{
    build_display_list_with_shaper_and_images, DisplayList,
};
use crate::text::{FallbackShaper, TextShaper};

/// Owns the cached display list for one document.
#[derive(Debug)]
pub struct PaintEngine {
    dirty: bool,
    cached_list: Option<DisplayList>,
    cached_tree_ptr: usize,
    cached_viewport: veyra_layout::LayoutSize,
    /// Decoded images by absolute URL (M8), shared with the
    /// engine's image cache. Setting them marks the engine dirty
    /// so `<img>` / `background-image` items are rebuilt.
    images: HashMap<String, Rc<DecodedImage>>,
    /// Canvas bitmaps by DOM-node pointer (M85). Replaced whole
    /// on every canvas composite — the snapshot is the map, so
    /// stale entries cannot linger past a navigation.
    canvas_bitmaps: HashMap<usize, Rc<DecodedImage>>,
    /// Document URL, for resolving relative image URLs.
    base_url: Option<String>,
    /// M215: device pixel ratio for picture/srcset choice.
    device_pixel_ratio: f32,
    /// How many times the display list was actually rebuilt
    /// (used by the no-rebuild test and by benchmarks).
    pub paint_count: usize,
}

impl Default for PaintEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PaintEngine {
    pub fn new() -> Self {
        PaintEngine {
            dirty: true,
            cached_list: None,
            cached_tree_ptr: 0,
            cached_viewport: veyra_layout::LayoutSize::zero(),
            images: HashMap::new(),
            canvas_bitmaps: HashMap::new(),
            base_url: None,
            device_pixel_ratio: 1.0,
            paint_count: 0,
        }
    }

    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    /// Drop the cached display list (M47 Phase 2): the list holds
    /// the old document's resolved text runs, so keeping it across
    /// a style recompute pins that memory through the rebuild peak.
    /// The next `paint()` call rebuilds (`cached_list.is_none()`
    /// forces it). Also marks the engine dirty: the cache key is
    /// the layout-tree root pointer, and a rebuilt tree can reuse
    /// the old root's address — without the dirty flag a stale list
    /// could be returned for the new tree.
    pub fn clear_cache(&mut self) {
        self.cached_list = None;
        self.dirty = true;
    }

    /// Replace the decoded-image map (absolute URL → image).
    /// Marks the engine dirty: the next paint rebuilds the list
    /// so `<img>` / `background-image` items appear.
    pub fn set_images(&mut self, images: HashMap<String, Rc<DecodedImage>>) {
        self.images = images;
        self.dirty = true;
    }

    /// Replace the canvas-bitmap map (DOM-node pointer → bitmap,
    /// M85). Marks the engine dirty — paint only, NOT style or
    /// layout: a `fillRect` must not trigger a full style+layout
    /// rebuild (the engine calls this from `after_js_for`, which
    /// sets paint-dirty only on the canvas path).
    pub fn set_canvas_bitmaps(&mut self, canvas_bitmaps: HashMap<usize, Rc<DecodedImage>>) {
        self.canvas_bitmaps = canvas_bitmaps;
        self.dirty = true;
    }

    /// Set the document URL used to resolve relative image URLs.
    /// Marks the engine dirty (same reason as `set_images`).
    pub fn set_base_url(&mut self, base_url: Option<String>) {
        self.base_url = base_url;
        self.dirty = true;
    }

    pub fn set_device_pixel_ratio(&mut self, dpr: f32) {
        self.device_pixel_ratio = if dpr > 0.0 { dpr } else { 1.0 };
        self.dirty = true;
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Whether `paint(tree)` would rebuild (M273 metrics).
    pub fn will_rebuild(&self, tree: &LayoutTree) -> bool {
        let ptr = tree.root.as_ref().map_or(0, |r| r as *const _ as usize);
        self.dirty || self.cached_list.is_none()
            || ptr != self.cached_tree_ptr || tree.viewport != self.cached_viewport
    }

    /// Paint the layout tree, rebuilding the display list only when
    /// dirty or when the tree changed. Returns the cached list.
    ///
    /// The cache key is (tree root pointer, viewport): the layout engine
    /// rebuilds its tree in place, so the root address is stable across
    /// rebuilds — without the viewport in the key, a viewport change
    /// (e.g. `veyra paint --width 400 --height 300` after a paint at
    /// the default 800x600) silently returned the stale 800x600 list.
    pub fn paint<'a>(
        &'a mut self,
        tree: &LayoutTree,
        _measurer: &dyn TextMeasurer,
    ) -> &'a DisplayList {
        let ptr = tree.root.as_ref().map_or(0, |r| r as *const _ as usize);
        if self.dirty
            || self.cached_list.is_none()
            || ptr != self.cached_tree_ptr
            || tree.viewport != self.cached_viewport
        {
            self.cached_list = Some(build_display_list_with_shaper_and_images(
                tree,
                &FallbackShaper,
                &self.images,
                self.base_url.as_deref(),
                &self.canvas_bitmaps,
                self.device_pixel_ratio,
            ));
            self.cached_tree_ptr = ptr;
            self.cached_viewport = tree.viewport;
            self.paint_count += 1;
            self.dirty = false;
        }
        self.cached_list.as_ref().expect("display list built")
    }

    /// Same as [`PaintEngine::paint`] but shapes text with `shaper`.
    pub fn paint_with_shaper<'a>(
        &'a mut self,
        tree: &LayoutTree,
        shaper: &dyn TextShaper,
    ) -> &'a DisplayList {
        let ptr = tree.root.as_ref().map_or(0, |r| r as *const _ as usize);
        if self.dirty
            || self.cached_list.is_none()
            || ptr != self.cached_tree_ptr
            || tree.viewport != self.cached_viewport
        {
            self.cached_list = Some(build_display_list_with_shaper_and_images(
                tree,
                shaper,
                &self.images,
                self.base_url.as_deref(),
                &self.canvas_bitmaps,
                self.device_pixel_ratio,
            ));
            self.cached_tree_ptr = ptr;
            self.cached_viewport = tree.viewport;
            self.paint_count += 1;
            self.dirty = false;
        }
        self.cached_list.as_ref().expect("display list built")
    }

    /// The cached list, if one has been built.
    pub fn display_list(&self) -> Option<&DisplayList> {
        self.cached_list.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_layout::FixedMeasurer;

    #[test]
    fn dirty_flag_and_rebuild_count() {
        let mut engine = PaintEngine::new();
        assert!(engine.is_dirty());
        assert!(engine.display_list().is_none());
        let tree = LayoutTree {
            root: None,
            viewport: veyra_layout::LayoutSize::new(800.0, 600.0),
        };
        let measurer = FixedMeasurer(0.5);
        let list = engine.paint(&tree, &measurer);
        assert!(list.is_empty());
        assert_eq!(engine.paint_count, 1);
        assert!(!engine.is_dirty());
        // Second paint with no changes: no rebuild.
        let _ = engine.paint(&tree, &measurer);
        assert_eq!(engine.paint_count, 1);
        // Dirty again: rebuild.
        engine.mark_dirty();
        let _ = engine.paint(&tree, &measurer);
        assert_eq!(engine.paint_count, 2);
    }

    #[test]
    fn clear_cache_forces_rebuild() {
        // M47 Phase 2: clearing the cache must drop the list and
        // force exactly one rebuild on the next paint — even with
        // the SAME tree value (same root pointer, same viewport),
        // the case where a rebuilt layout tree reuses the old
        // root's address.
        let mut engine = PaintEngine::new();
        let measurer = FixedMeasurer(0.5);
        let tree = LayoutTree {
            root: None,
            viewport: veyra_layout::LayoutSize::new(800.0, 600.0),
        };
        let _ = engine.paint(&tree, &measurer);
        assert_eq!(engine.paint_count, 1);
        assert!(engine.display_list().is_some());
        engine.clear_cache();
        assert!(engine.display_list().is_none());
        assert!(engine.is_dirty());
        {
            let list = engine.paint(&tree, &measurer);
            assert_eq!(list.size.width, 800.0);
        }
        assert_eq!(engine.paint_count, 2);
        // No change after the rebuild: cached again.
        let _ = engine.paint(&tree, &measurer);
        assert_eq!(engine.paint_count, 2);
    }

    #[test]
    fn viewport_change_rebuilds_despite_stable_tree_address() {
        // Regression test: the layout engine rebuilds its tree in place,
        // so the root address is stable across viewport changes. The
        // paint cache must key on the viewport too, or `veyra paint
        // --width 400 --height 300` after a paint at 800x600 silently
        // returns the stale 800x600 display list.
        let mut engine = PaintEngine::new();
        let measurer = FixedMeasurer(0.5);
        let mut tree = LayoutTree {
            root: None,
            viewport: veyra_layout::LayoutSize::new(800.0, 600.0),
        };
        let list = engine.paint(&tree, &measurer);
        assert_eq!(list.size.width, 800.0);
        assert_eq!(engine.paint_count, 1);
        // Same tree value, new viewport — as after an in-place rebuild.
        tree.viewport = veyra_layout::LayoutSize::new(400.0, 300.0);
        let list = engine.paint(&tree, &measurer);
        assert_eq!(list.size.width, 400.0);
        assert_eq!(list.size.height, 300.0);
        assert_eq!(engine.paint_count, 2);
        // No change: no rebuild.
        let _ = engine.paint(&tree, &measurer);
        assert_eq!(engine.paint_count, 2);
    }
}
