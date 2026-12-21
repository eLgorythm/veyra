//! Damage tracking: the set of viewport regions that need
//! repainting for the next frame.
//!
//! All rects are intersected with the viewport on entry and empty
//! rects are dropped. `take_damage` coalesces the set (merging
//! rects that overlap or touch within 1 px) and collapses it to a
//! single bounding rect when more than 32 rects remain, then clears
//! the tracker.

use veyra_layout::{LayoutRect, LayoutSize};

/// Maximum rects kept after coalescing; beyond this the damage
/// collapses to one bounding rect.
pub const MAX_DAMAGE_RECTS: usize = 32;

#[derive(Debug, Default, Clone)]
pub struct DamageTracker {
    pub rects: Vec<LayoutRect>,
    pub viewport: LayoutSize,
}

impl DamageTracker {
    pub fn new(viewport: LayoutSize) -> Self {
        DamageTracker { rects: Vec::new(), viewport }
    }

    /// Intersect `rect` with the viewport; drop it when empty.
    pub fn add_rect(&mut self, rect: LayoutRect) {
        let x = rect.x.max(0.0);
        let y = rect.y.max(0.0);
        let right = rect.right().min(self.viewport.width);
        let bottom = rect.bottom().min(self.viewport.height);
        let w = right - x;
        let h = bottom - y;
        if w > 0.0 && h > 0.0 {
            self.rects.push(LayoutRect::new(x, y, w, h));
        }
    }

    /// Damage the whole viewport.
    pub fn add_full(&mut self) {
        self.rects.clear();
        self.rects.push(LayoutRect::new(
            0.0,
            0.0,
            self.viewport.width,
            self.viewport.height,
        ));
    }

    /// Coalesced damage rects; clears the tracker. Rects that
    /// overlap or touch (within 1 px) are merged; if more than
    /// [`MAX_DAMAGE_RECTS`] rects remain, they collapse into one
    /// bounding rect.
    pub fn take_damage(&mut self) -> Vec<LayoutRect> {
        let mut rects = std::mem::take(&mut self.rects);
        // Merge until fixpoint: O(n²), but n is capped by the
        // collapse below and damage sets are small in practice.
        let mut i = 0;
        while i < rects.len() {
            let mut merged = false;
            let mut j = i + 1;
            while j < rects.len() {
                if rects_touch(rects[i], rects[j]) {
                    rects[i] = rects[i].union(rects[j]);
                    rects.remove(j);
                    merged = true;
                } else {
                    j += 1;
                }
            }
            if !merged {
                i += 1;
            }
        }
        if rects.len() > MAX_DAMAGE_RECTS {
            let mut acc = rects[0];
            for r in &rects[1..] {
                acc = acc.union(*r);
            }
            rects = vec![acc];
        }
        rects
    }

    pub fn is_empty(&self) -> bool {
        self.rects.is_empty()
    }

    pub fn clear(&mut self) {
        self.rects.clear();
    }
}

/// True when the rects overlap, or their edges are within 1 px of
/// each other (touching rects merge into one damage region).
fn rects_touch(a: LayoutRect, b: LayoutRect) -> bool {
    a.x - 1.0 <= b.right()
        && b.x - 1.0 <= a.right()
        && a.y - 1.0 <= b.bottom()
        && b.y - 1.0 <= a.bottom()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vp() -> LayoutSize {
        LayoutSize::new(800.0, 600.0)
    }

    #[test]
    fn add_rect_clamps_to_viewport_and_drops_empty() {
        let mut d = DamageTracker::new(vp());
        d.add_rect(LayoutRect::new(-10.0, -10.0, 100.0, 100.0));
        assert_eq!(d.rects, vec![LayoutRect::new(0.0, 0.0, 90.0, 90.0)]);
        d.add_rect(LayoutRect::new(900.0, 0.0, 10.0, 10.0));
        d.add_rect(LayoutRect::new(0.0, 0.0, 0.0, 10.0));
        assert_eq!(d.rects.len(), 1);
    }

    #[test]
    fn take_damage_merges_overlapping_and_touching() {
        let mut d = DamageTracker::new(vp());
        d.add_rect(LayoutRect::new(0.0, 0.0, 100.0, 100.0));
        d.add_rect(LayoutRect::new(50.0, 50.0, 100.0, 100.0));
        d.add_rect(LayoutRect::new(300.0, 0.0, 10.0, 10.0));
        d.add_rect(LayoutRect::new(311.0, 0.0, 10.0, 10.0)); // touches within 1 px
        let out = d.take_damage();
        assert_eq!(out.len(), 2);
        assert!(out.contains(&LayoutRect::new(0.0, 0.0, 150.0, 150.0)));
        assert!(out.contains(&LayoutRect::new(300.0, 0.0, 21.0, 10.0)));
        assert!(d.is_empty());
        // take_damage clears: second take is empty.
        assert!(d.take_damage().is_empty());
    }

    #[test]
    fn take_damage_collapses_over_32_rects() {
        let mut d = DamageTracker::new(vp());
        for i in 0..40 {
            // 40 disjoint 10x10 rects spread over the viewport.
            let x = ((i % 8) * 100) as f32;
            let y = ((i / 8) * 100) as f32;
            d.add_rect(LayoutRect::new(x, y, 10.0, 10.0));
        }
        let out = d.take_damage();
        assert_eq!(out.len(), 1);
        assert_eq!(out[0], LayoutRect::new(0.0, 0.0, 710.0, 410.0));
    }

    #[test]
    fn add_full_damages_whole_viewport() {
        let mut d = DamageTracker::new(vp());
        d.add_rect(LayoutRect::new(10.0, 10.0, 5.0, 5.0));
        d.add_full();
        assert_eq!(d.rects, vec![LayoutRect::new(0.0, 0.0, 800.0, 600.0)]);
        d.clear();
        assert!(d.is_empty());
    }
}
