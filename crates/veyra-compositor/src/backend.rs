//! Presentation backends: composite already-rasterized layers into
//! a viewport-sized pixmap.
//!
//! Backends MUST NOT re-rasterize — rasterization is the
//! compositor's job. `damage` is advisory in M5 (backends may
//! composite the full frame).
//!
//! - [`SoftwareBackend`] (feature `skia`): tiny-skia blits, each
//!   layer's cached pixmap drawn with its transform, opacity, clip
//!   and scroll offset.
//! - [`NullBackend`]: records calls, returns a blank pixmap.
//!
//! There is deliberately NO wgpu backend in M5: the wgpu spike
//! found no adapter in this sandbox (see
//! `docs/COMPOSITOR_EVALUATION.md`), so the `wgpu` feature and the
//! `WgpuBackend` type do not exist.

use veyra_layout::{LayoutRect, LayoutSize};
use veyra_paint::Pixmap;
// `Transform` is only used by the `skia` backend (M6 drive-by fix:
// it warned as unused in `--no-default-features` builds).
#[cfg(feature = "skia")]
use veyra_paint::Transform;

use crate::layer::Layer;

pub trait CompositorBackend {
    fn name(&self) -> &'static str;
    /// Composite already-rasterized layers into a viewport-sized
    /// pixmap. `damage` is advisory in M5.
    fn composite(
        &mut self,
        layers: &[Layer],
        damage: &[LayoutRect],
        viewport: LayoutSize,
    ) -> Pixmap;
}

/// Records calls, returns a blank pixmap. Always available.
#[derive(Debug, Default)]
pub struct NullBackend {
    pub composite_calls: usize,
}

impl CompositorBackend for NullBackend {
    fn name(&self) -> &'static str {
        "null"
    }

    fn composite(
        &mut self,
        _layers: &[Layer],
        _damage: &[LayoutRect],
        viewport: LayoutSize,
    ) -> Pixmap {
        self.composite_calls += 1;
        Pixmap::new(
            (viewport.width.ceil() as u32).max(1),
            (viewport.height.ceil() as u32).max(1),
        )
    }
}

/// Software backend (tiny-skia): blits each layer's cached
/// [`Pixmap`] with its transform/opacity/clip/scroll offset.
/// Always available when the `skia` feature is on.
#[cfg(feature = "skia")]
pub struct SoftwareBackend;

#[cfg(feature = "skia")]
mod skia_impl {
    use super::*;
    use tiny_skia::{
        BlendMode, Color, FillRule, FilterQuality, Mask, PathBuilder, Pixmap as SkPixmap,
        PixmapPaint, PremultipliedColorU8, Rect as SkRect, Transform as SkTransform,
    };

    fn sk_transform(t: Transform) -> SkTransform {
        SkTransform::from_row(t.a, t.b, t.c, t.d, t.e, t.f)
    }

    /// Straight-RGBA `Pixmap` → premultiplied tiny-skia pixmap.
    fn to_sk_pixmap(p: &Pixmap) -> Option<SkPixmap> {
        let mut sk = SkPixmap::new(p.width, p.height)?;
        let pixels = sk.pixels_mut();
        for (i, px) in pixels.iter_mut().enumerate() {
            let o = i * 4;
            let (r, g, b, a) = (p.rgba[o], p.rgba[o + 1], p.rgba[o + 2], p.rgba[o + 3]);
            // Premultiply: r' = r*a/255 (so r' <= a, `from_rgba`
            // never rejects the pixel).
            let rp = (r as u16 * a as u16 / 255) as u8;
            let gp = (g as u16 * a as u16 / 255) as u8;
            let bp = (b as u16 * a as u16 / 255) as u8;
            *px = PremultipliedColorU8::from_rgba(rp, gp, bp, a)
                .unwrap_or(PremultipliedColorU8::from_rgba(0, 0, 0, 0).unwrap());
        }
        Some(sk)
    }

    /// Premultiplied tiny-skia pixmap → straight-RGBA `Pixmap`.
    fn from_sk_pixmap(sk: &SkPixmap) -> Pixmap {
        let mut rgba = Vec::with_capacity((sk.width() * sk.height() * 4) as usize);
        for px in sk.pixels() {
            let c = px.demultiply();
            rgba.push(c.red());
            rgba.push(c.green());
            rgba.push(c.blue());
            rgba.push(c.alpha());
        }
        Pixmap { width: sk.width(), height: sk.height(), rgba }
    }

    /// Mask for a screen-space clip rect (rounded to device px).
    fn mask_for(rect: LayoutRect, width: u32, height: u32) -> Option<Mask> {
        let mut b = PathBuilder::new();
        let r = SkRect::from_xywh(
            rect.x.round(),
            rect.y.round(),
            rect.width.round().max(0.0),
            rect.height.round().max(0.0),
        )?;
        b.push_rect(r);
        let path = b.finish()?;
        let mut mask = Mask::new(width, height)?;
        mask.fill_path(&path, FillRule::EvenOdd, true, SkTransform::identity());
        Some(mask)
    }

    /// Bounding box of `rect`'s corners under transform `t`.
    fn transformed_bbox(rect: LayoutRect, t: Transform) -> LayoutRect {
        let corners = [
            (rect.x, rect.y),
            (rect.right(), rect.y),
            (rect.x, rect.bottom()),
            (rect.right(), rect.bottom()),
        ];
        let (mut x0, mut y0, mut x1, mut y1) =
            (f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY);
        for (x, y) in corners {
            let (tx, ty) = t.apply(x, y);
            x0 = x0.min(tx);
            y0 = y0.min(ty);
            x1 = x1.max(tx);
            y1 = y1.max(ty);
        }
        LayoutRect::new(x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0))
    }

    fn intersect(a: LayoutRect, b: LayoutRect) -> LayoutRect {
        let x = a.x.max(b.x);
        let y = a.y.max(b.y);
        let right = a.right().min(b.right());
        let bottom = a.bottom().min(b.bottom());
        LayoutRect::new(x, y, (right - x).max(0.0), (bottom - y).max(0.0))
    }

    impl CompositorBackend for SoftwareBackend {
        fn name(&self) -> &'static str {
            "software (tiny-skia)"
        }

        fn composite(
            &mut self,
            layers: &[Layer],
            _damage: &[LayoutRect],
            viewport: LayoutSize,
        ) -> Pixmap {
            // H34: cap the frame allocation like every raster.
            let (width, height) = veyra_paint::capped_pixmap_size(
                (viewport.width.ceil() as u32).max(1),
                (viewport.height.ceil() as u32).max(1),
            );
            let Some(mut target) = SkPixmap::new(width, height) else {
                return Pixmap::new(width, height);
            };
            // M88: the canvas default is opaque white. The
            // display list's viewport-sized background rect is a
            // PAGE item at the origin, so after a document scroll
            // it no longer covers the bottom of the windowed
            // root raster — without this fill, scrolled frames
            // would show transparent pixels where the page
            // background belongs (an opacity child there would
            // blend over transparent instead of white). A
            // coloured canvas background is a paint question,
            // not a scroll one: the default stays white.
            target.fill(Color::WHITE);
            let viewport_rect = LayoutRect::new(0.0, 0.0, viewport.width, viewport.height);
            for layer in layers {
                blit_layer(
                    layer,
                    &mut target,
                    Transform::identity(),
                    1.0,
                    None,
                    viewport_rect,
                    0,
                );
            }
            from_sk_pixmap(&target)
        }
    }

    /// Blit one layer and its children, depth-first (paint order).
    /// `acc_transform` / `acc_opacity` / `acc_clip` are the
    /// accumulated ancestor transform, opacity and clip (page
    /// coordinates). A layer's own transform applies to its items
    /// and its children; its clip applies to both as well.
    fn blit_layer(
        layer: &Layer,
        target: &mut SkPixmap,
        acc_transform: Transform,
        acc_opacity: f32,
        acc_clip: Option<LayoutRect>,
        viewport_rect: LayoutRect,
        depth: usize,
    ) {
        // Tree depth is capped by build_layers (H33); this
        // guards a programmatically built tree.
        if depth > 64 {
            return;
        }
        let eff_transform = acc_transform.multiply(&layer.transform);
        let eff_opacity = acc_opacity * layer.opacity;
        let eff_clip = match (acc_clip, layer.clip) {
            (Some(a), Some(b)) => Some(intersect(a, b)),
            (Some(a), None) => Some(a),
            (None, b) => b,
        };
        if let Some(raster) = &layer.raster {
            if let Some(sk) = to_sk_pixmap(raster) {
                // Pixmap-local q -> page p = q + bounds.origin,
                // scrolled by -offset, then the effective
                // transform: M = eff * T(-offset) * T(origin).
                let (ox, oy) = match &layer.scroll {
                    Some(s) => (s.offset.x, s.offset.y),
                    None => (0.0, 0.0),
                };
                let m = eff_transform
                    .multiply(&Transform::translate(-ox, -oy))
                    .multiply(&Transform::translate(layer.bounds.x, layer.bounds.y));
                let paint = PixmapPaint {
                    opacity: eff_opacity.clamp(0.0, 1.0),
                    blend_mode: BlendMode::SourceOver,
                    quality: FilterQuality::Nearest,
                };
                // Clip mask in screen space: the effective clip
                // bbox under the effective transform, intersected
                // with the viewport. Exact when no ancestor
                // transform is active; a bbox approximation under
                // rotation (documented).
                let mask = eff_clip.and_then(|c| {
                    let bbox = transformed_bbox(c, eff_transform);
                    let clipped = intersect(bbox, viewport_rect);
                    if clipped.width <= 0.0 || clipped.height <= 0.0 {
                        Some(Mask::new(target.width(), target.height())?)
                    } else {
                        mask_for(clipped, target.width(), target.height())
                    }
                });
                target.draw_pixmap(
                    0,
                    0,
                    sk.as_ref(),
                    &paint,
                    sk_transform(m),
                    mask.as_ref(),
                );
            }
        }
        for child in &layer.children {
            // M88: the root layer's `doc_offset` shifts its
            // children at blit time (their rasters are page-
            // coordinate; the root's OWN raster was pre-shifted
            // at rasterize time, so it gets no extra transform
            // here). Non-root layers have doc_offset (0, 0),
            // so this is identity for them. A scroll layer's
            // own offset is applied to its own raster only, NOT
            // M209 A200-M31: a scroll layer's offset DOES
            // propagate to children — nested layers inside a
            // scroll container scroll with its content.
            let (sx, sy) = match &layer.scroll {
                Some(s) => (s.offset.x, s.offset.y),
                None => (0.0, 0.0),
            };
            let child_transform = eff_transform
                .multiply(&Transform::translate(-layer.doc_offset.x - sx, -layer.doc_offset.y - sy));
            blit_layer(child, target, child_transform, eff_opacity, eff_clip, viewport_rect, depth + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_layout::LayoutSize;
    use veyra_paint::DisplayItem;
    use veyra_paint::{CornerRadii, DisplayList, PaintColor};

    fn bg(x: f32, y: f32, w: f32, h: f32, r: u8, g: u8, b: u8) -> DisplayItem {
        DisplayItem::Background {
            rect: LayoutRect::new(x, y, w, h),
            color: PaintColor::new(r, g, b, 255),
            radii: CornerRadii::ZERO,
        }
    }

    fn empty_tree() -> veyra_layout::LayoutTree {
        veyra_layout::LayoutTree { root: None, viewport: LayoutSize::new(800.0, 600.0) }
    }

    #[test]
    fn null_backend_returns_blank_and_counts() {
        let mut b = NullBackend::default();
        assert_eq!(b.name(), "null");
        let px = b.composite(&[], &[], LayoutSize::new(4.0, 3.0));
        assert_eq!((px.width, px.height), (4, 3));
        assert!(px.is_blank());
        assert_eq!(b.composite_calls, 1);
    }

    #[cfg(feature = "skia")]
    #[test]
    fn software_backend_blends_opacity_layers() {
        use crate::compositor::Compositor;
        // Red under a blue 0.5-opacity layer: (127, 0, 127)-ish.
        let list = DisplayList {
            items: vec![
                bg(0.0, 0.0, 100.0, 100.0, 255, 0, 0),
                DisplayItem::PushOpacity { opacity: 0.5 },
                bg(0.0, 0.0, 100.0, 100.0, 0, 0, 255),
                DisplayItem::PopOpacity,
            ],
            size: LayoutSize::new(100.0, 100.0),
        };
        let mut comp = Compositor::new(LayoutSize::new(100.0, 100.0), Box::new(SoftwareBackend));
        comp.set_content(&list, &empty_tree());
        let out = comp.composite_now();
        let px = out.pixmap.pixel(50, 50).unwrap();
        // 0.5 blue over red: r ≈ 127, b ≈ 127 (tiny-skia rounds).
        assert!((px.r as i32 - 127).abs() <= 2, "r={}", px.r);
        assert_eq!(px.g, 0);
        assert!((px.b as i32 - 127).abs() <= 2, "b={}", px.b);
        assert_eq!(px.a, 255);
    }

    #[cfg(feature = "skia")]
    #[test]
    fn software_backend_applies_clip_and_transform() {
        use crate::compositor::Compositor;
        // Clip layer: red rect 200x200 clipped to 100x100.
        let list = DisplayList {
            items: vec![
                DisplayItem::PushClip { rect: LayoutRect::new(0.0, 0.0, 100.0, 100.0) },
                bg(0.0, 0.0, 200.0, 200.0, 255, 0, 0),
                DisplayItem::PopClip,
            ],
            size: LayoutSize::new(200.0, 200.0),
        };
        let mut comp = Compositor::new(LayoutSize::new(200.0, 200.0), Box::new(SoftwareBackend));
        comp.set_content(&list, &empty_tree());
        let out = comp.composite_now();
        assert_eq!(out.pixmap.pixel(50, 50).unwrap().r, 255);
        // M88: the canvas default is opaque white — outside the
        // clip the frame is white, not transparent.
        let outside = out.pixmap.pixel(150, 150).unwrap();
        assert_eq!((outside.r, outside.g, outside.b, outside.a), (255, 255, 255, 255));

        // Transform layer: translate(10, 0) moves the red rect right.
        let list = DisplayList {
            items: vec![
                DisplayItem::PushTransform { transform: Transform::translate(10.0, 0.0) },
                bg(0.0, 0.0, 50.0, 50.0, 255, 0, 0),
                DisplayItem::PopTransform,
            ],
            size: LayoutSize::new(100.0, 100.0),
        };
        let mut comp = Compositor::new(LayoutSize::new(100.0, 100.0), Box::new(SoftwareBackend));
        comp.set_content(&list, &empty_tree());
        let out = comp.composite_now();
        // M88: outside the translated rect the frame is opaque
        // white (canvas default), not transparent.
        let before = out.pixmap.pixel(5, 25).unwrap();
        assert_eq!((before.r, before.g, before.b, before.a), (255, 255, 255, 255));
        assert_eq!(out.pixmap.pixel(15, 25).unwrap().r, 255);
    }
}
