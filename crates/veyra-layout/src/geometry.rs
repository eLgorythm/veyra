//! Geometry primitives for layout.
//!
//! Coordinate system: origin = top-left of the initial containing
//! block (the viewport); x grows right, y grows down; all units are
//! CSS px as `f32`. Fractional px are kept — no rounding in layout
//! (paint may round later). Rects in a `LayoutNode` are in absolute
//! page coordinates unless a doc comment says otherwise.

/// CSS px.
pub type Px = f32;

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LayoutPoint {
    pub x: f32,
    pub y: f32,
}

impl LayoutPoint {
    pub fn new(x: f32, y: f32) -> Self {
        LayoutPoint { x, y }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LayoutSize {
    pub width: f32,
    pub height: f32,
}

impl LayoutSize {
    pub fn new(width: f32, height: f32) -> Self {
        LayoutSize { width, height }
    }
    pub fn zero() -> Self {
        LayoutSize { width: 0.0, height: 0.0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LayoutRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl LayoutRect {
    pub fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        LayoutRect { x, y, width, height }
    }
    pub fn right(&self) -> f32 {
        self.x + self.width
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }
    pub fn contains_point(&self, p: LayoutPoint) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }
    /// Smallest rect containing both rects (empty rects — zero area at
    /// the origin — are ignored so they do not drag the union to 0,0).
    pub fn union(&self, other: LayoutRect) -> LayoutRect {
        if self.width <= 0.0 && self.height <= 0.0 {
            return other;
        }
        if other.width <= 0.0 && other.height <= 0.0 {
            return *self;
        }
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        let right = self.right().max(other.right());
        let bottom = self.bottom().max(other.bottom());
        LayoutRect { x, y, width: right - x, height: bottom - y }
    }
    /// Shrink by edges (clamped at 0 size).
    pub fn inset(&self, e: EdgeSizes) -> LayoutRect {
        LayoutRect {
            x: self.x + e.left,
            y: self.y + e.top,
            width: (self.width - e.left - e.right).max(0.0),
            height: (self.height - e.top - e.bottom).max(0.0),
        }
    }
    /// Expand by edges.
    pub fn outset(&self, e: EdgeSizes) -> LayoutRect {
        LayoutRect {
            x: self.x - e.left,
            y: self.y - e.top,
            width: self.width + e.left + e.right,
            height: self.height + e.top + e.bottom,
        }
    }
}

/// Sizes of the four edges of a box (top/right/bottom/left).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct EdgeSizes {
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    pub left: f32,
}

impl EdgeSizes {
    pub fn zero() -> Self {
        EdgeSizes::default()
    }
    pub fn all(v: f32) -> Self {
        EdgeSizes { top: v, right: v, bottom: v, left: v }
    }
    pub fn horizontal(&self) -> f32 {
        self.left + self.right
    }
    pub fn vertical(&self) -> f32 {
        self.top + self.bottom
    }
}

/// The CSS box model: content rect + the edge sizes around it.
/// Invariant: border box ⊇ padding box ⊇ content box; margin box ⊇
/// border box. All rects are in absolute page coordinates.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct BoxModel {
    pub content: LayoutRect,
    pub padding: EdgeSizes,
    pub border: EdgeSizes,
    pub margin: EdgeSizes,
}

impl BoxModel {
    /// Content expanded by padding + border.
    pub fn border_box(&self) -> LayoutRect {
        self.content.outset(EdgeSizes {
            top: self.padding.top + self.border.top,
            right: self.padding.right + self.border.right,
            bottom: self.padding.bottom + self.border.bottom,
            left: self.padding.left + self.border.left,
        })
    }
    /// Content expanded by padding.
    pub fn padding_box(&self) -> LayoutRect {
        self.content.outset(self.padding)
    }
    /// Border box expanded by margin.
    pub fn margin_box(&self) -> LayoutRect {
        self.border_box().outset(self.margin)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rect_ops() {
        let a = LayoutRect::new(10.0, 20.0, 100.0, 50.0);
        assert_eq!(a.right(), 110.0);
        assert_eq!(a.bottom(), 70.0);
        assert!(a.contains_point(LayoutPoint::new(10.0, 20.0)));
        assert!(!a.contains_point(LayoutPoint::new(110.0, 20.0)));
        let b = LayoutRect::new(50.0, 40.0, 100.0, 50.0);
        let u = a.union(b);
        assert_eq!(u, LayoutRect::new(10.0, 20.0, 140.0, 70.0));
        let i = a.inset(EdgeSizes::all(5.0));
        assert_eq!(i, LayoutRect::new(15.0, 25.0, 90.0, 40.0));
        // Inset past zero clamps.
        let z = a.inset(EdgeSizes::all(100.0));
        assert_eq!(z.width, 0.0);
        assert_eq!(z.height, 0.0);
    }

    #[test]
    fn box_model_conversions() {
        let b = BoxModel {
            content: LayoutRect::new(20.0, 30.0, 100.0, 40.0),
            padding: EdgeSizes { top: 5.0, right: 6.0, bottom: 7.0, left: 8.0 },
            border: EdgeSizes::all(2.0),
            margin: EdgeSizes { top: 10.0, right: 10.0, bottom: 10.0, left: 10.0 },
        };
        assert_eq!(b.padding_box(), LayoutRect::new(12.0, 25.0, 114.0, 52.0));
        assert_eq!(b.border_box(), LayoutRect::new(10.0, 23.0, 118.0, 56.0));
        assert_eq!(b.margin_box(), LayoutRect::new(0.0, 13.0, 138.0, 76.0));
    }
}
