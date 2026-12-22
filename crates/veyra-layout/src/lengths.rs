//! Length resolution and preferred-width measurement.
//!
//! All length resolution goes through here so block, inline and flex
//! layout agree on what a `CssValue` means in px.

use std::rc::Rc;

use veyra_css::{calc::eval_calc, CalcContext, CssValue, LengthUnit};
use veyra_dom::NodeRef;
use veyra_style::{ComputedStyle, PropertyId};

use crate::geometry::LayoutSize;
use crate::text::TextMeasurer;
use crate::tree::{Display, LayoutNode, Position};

/// Style lookup helpers (computed styles always contain every known
/// property, so `None` only means "not in this map" for test-built
/// styles).
pub fn style_value<'a>(style: &'a ComputedStyle, prop: PropertyId) -> Option<&'a CssValue> {
    style.get(prop)
}

/// Parse a `width`/`height` attribute on an `<img>` (plain number,
/// px): `Some(px)` when present and a finite non-negative number,
/// else `None`. Used by the intrinsic-size fallback in
/// `preferred_widths` and by the auto-height hook in `layout_node`.
pub fn attr_size(node: &NodeRef, attr: &str) -> Option<f32> {
    let raw = node.borrow().get_attribute(attr)?.trim().to_string();
    let v: f32 = raw.parse().ok()?;
    if v.is_finite() && v >= 0.0 {
        Some(v)
    } else {
        None
    }
}

/// Parse a count attribute (`size` / `cols` / `rows`): a number
/// >= 1 (fractions truncate, mirroring the HTML integer parsing
/// of these attributes); missing / invalid / <= 0 -> `default`.
pub fn attr_count(node: &NodeRef, attr: &str, default: u32) -> u32 {
    let borrowed = node.borrow();
    let Some(raw) = borrowed.get_attribute(attr) else {
        return default;
    };
    match raw.trim().parse::<f32>() {
        Ok(v) if v.is_finite() && v >= 1.0 => v as u32,
        _ => default,
    }
}

/// Intrinsic CONTENT size of a form control at `font_size` (M55):
/// `(Some(width), height)` for the leaf controls, `(None, height)`
/// for `<select>` (its width comes from its option text — the
/// existing `preferred_widths` path — only its height is
/// intrinsic), `None` for everything else (a button WITH text
/// keeps its laid-out children; `input[type=image]` returns
/// `None` here — since M56 it sizes from its `src` intrinsic
/// size through the `<img>` path, and the two paths must not
/// both claim the node; `hidden` never reaches layout — the
/// UA sheet hides it).
///
/// Veyra's own defaults (M55 §0 — NOT Chrome's pixels, which
/// assume a 13.33px form-control font; Veyra's default font is
/// 16px): `ch` = `measure_text("0")`; line-height =
/// `resolve_line_height`; text-like input = `size` (default 20)
/// ch wide x 1 line; textarea = `cols` (default 20) ch x `rows`
/// (default 2) lines; checkbox/radio = 13x13; submit/reset/
/// button inputs shrink to fit their label (`value` attr, else
/// "Submit" / "Reset", else the 2ch empty-button floor); empty
/// `<button>` = 2ch x 1 line. CSS width/height still win — both
/// callers run after the definite-CSS checks, exactly like the
/// `<img>` precedent. The tag check allocates nothing
/// (`tag_eq_ignore_case`): this runs on the `preferred_widths`
/// path, which is hot.
pub fn form_control_intrinsic(
    node: &LayoutNode,
    font_size: f32,
    measurer: &dyn TextMeasurer,
) -> Option<(Option<f32>, f32)> {
    let dom = node.node.as_ref()?;
    let borrowed = dom.borrow();
    let family = font_family(&node.style);
    let weight = resolve_font_weight(&node.style, 400);
    let ch = || measurer.measure_text("0", font_size, &family, weight);
    let line_height = || resolve_line_height(&node.style, font_size, measurer);
    if borrowed.tag_eq_ignore_case("input") {
        let ty = borrowed
            .get_attribute("type")
            .map(|t| t.to_ascii_lowercase())
            .unwrap_or_else(|| "text".to_string());
        return match ty.as_str() {
            "checkbox" | "radio" => Some((Some(13.0), 13.0)),
            // `image` sizes through the <img> path (M56) — the
            // resource collector fetches its src and the
            // intrinsic-size map feeds it, so this helper must
            // return `None` for it (two paths must not both
            // claim the node).
            "image" => None,
            "submit" | "reset" | "button" => {
                let label = borrowed
                    .get_attribute("value")
                    .map(|v| v.to_string())
                    .unwrap_or_else(|| match ty.as_str() {
                        "submit" => "Submit".to_string(),
                        "reset" => "Reset".to_string(),
                        _ => String::new(),
                    });
                if label.is_empty() {
                    Some((Some(2.0 * ch()), line_height()))
                } else {
                    let w = measurer.measure_text(&label, font_size, &family, weight);
                    Some((Some(w), line_height()))
                }
            }
            // Text-like + every other type (unknown types behave
            // as `text` per the HTML spec; `file`, `range`,
            // `color`, date/time inputs get the text-like
            // default — Chrome sizes some wider, a follow-up,
            // not a silent zero box).
            _ => {
                let size = attr_count(dom, "size", 20);
                Some((Some(size as f32 * ch()), line_height()))
            }
        };
    }
    if borrowed.tag_eq_ignore_case("textarea") {
        let cols = attr_count(dom, "cols", 20);
        let rows = attr_count(dom, "rows", 2);
        return Some((Some(cols as f32 * ch()), rows as f32 * line_height()));
    }
    // A button WITH text keeps its laid-out children (the current
    // path — proven working); only the empty button needs the
    // floor, or the driver cannot see it.
    if borrowed.tag_eq_ignore_case("button") && node.children.is_empty() {
        return Some((Some(2.0 * ch()), line_height()));
    }
    if borrowed.tag_eq_ignore_case("select") {
        // Visible rows: the `size` attr when present (invalid ->
        // 1), else 4 when `multiple`, else 1.
        let rows = if borrowed.get_attribute("size").is_some() {
            attr_count(dom, "size", 1)
        } else if borrowed.get_attribute("multiple").is_some() {
            4
        } else {
            1
        };
        return Some((None, rows as f32 * line_height()));
    }
    None
}

pub fn style_keyword<'a>(style: &'a ComputedStyle, prop: PropertyId) -> Option<&'a str> {    match style.get(prop) {
        Some(CssValue::Keyword(k)) => Some(k.as_str()),
        _ => None,
    }
}

pub fn style_number(style: &ComputedStyle, prop: PropertyId) -> Option<f64> {
    match style.get(prop) {
        Some(CssValue::Number(n)) => Some(*n),
        Some(CssValue::Keyword(k)) => k.parse::<f64>().ok(),
        _ => None,
    }
}

/// Resolve a length value to px. Returns `None` for `auto`,
/// percentages without a base, and unresolvable values.
pub fn resolve_length(
    value: &CssValue,
    font_size: f32,
    root_font_size: f32,
    viewport: LayoutSize,
    pct_base: Option<f32>,
) -> Option<f32> {
    match value {
        CssValue::Length(v, unit) => {
            let v = *v as f32;
            Some(match unit {
                LengthUnit::Px => v,
                LengthUnit::Em => v * font_size,
                LengthUnit::Rem => v * root_font_size,
                LengthUnit::Vw => v * viewport.width / 100.0,
                LengthUnit::Vh => v * viewport.height / 100.0,
                LengthUnit::Vmin => v * viewport.width.min(viewport.height) / 100.0,
                LengthUnit::Vmax => v * viewport.width.max(viewport.height) / 100.0,
                LengthUnit::Pt => v * 96.0 / 72.0,
                LengthUnit::Pc => v * 16.0,
                LengthUnit::In => v * 96.0,
                LengthUnit::Cm => v * 96.0 / 2.54,
                LengthUnit::Mm => v * 96.0 / 25.4,
                LengthUnit::Q => v * 96.0 / 101.6,
                // Approximations (documented): ch/ex need a font; use
                // half an em, the same width FallbackMeasurer assigns.
                LengthUnit::Ch | LengthUnit::Ex => v * font_size * 0.5,
                // M228: cq rewritten to px in computed style; this is
                // the no-container small-viewport fallback.
                LengthUnit::Cqw | LengthUnit::Cqi => v * viewport.width / 100.0,
                LengthUnit::Cqh | LengthUnit::Cqb => v * viewport.height / 100.0,
                LengthUnit::Cqmin => v * viewport.width.min(viewport.height) / 100.0,
                LengthUnit::Cqmax => v * viewport.width.max(viewport.height) / 100.0,
                LengthUnit::Percent => return pct_base.map(|b| v * b / 100.0),
                LengthUnit::Other(_) => return None,
            })
        }
        CssValue::Percentage(p) => pct_base.map(|b| *p as f32 * b / 100.0),
        CssValue::Number(n) if *n == 0.0 => Some(0.0),
        // M87: calc() evaluates HERE and nowhere else — this
        // is the only place a `%` can get its base
        // (`pct_base`), so the same context (font / root /
        // viewport / base) flows to every caller: widths,
        // margins, font-size (via `resolve_font_size` below),
        // flex, grid gaps, borders. An invalid calc (syntax
        // or type error, `%` with no base, division by zero)
        // returns None, exactly like an unresolvable value.
        CssValue::Function(name, args) if name == "calc" => eval_calc(
            args,
            &CalcContext {
                font_size,
                root_font_size,
                viewport_width: viewport.width,
                viewport_height: viewport.height,
                pct_base,
            },
        ),
        _ => None,
    }
}

/// Resolve a length-or-auto value: `Some(px)` or `None` for auto.
pub fn resolve_length_or_auto(
    style: &ComputedStyle,
    prop: PropertyId,
    font_size: f32,
    root_font_size: f32,
    viewport: LayoutSize,
    pct_base: Option<f32>,
) -> Option<f32> {
    let v = style.get(prop)?;
    resolve_length(v, font_size, root_font_size, viewport, pct_base)
}

/// Resolve `font-size` against the parent font size. Absolute
/// keywords scale ×1.2 steps from medium = 16px (per M3 plan);
/// `smaller`/`larger` scale the parent size.
pub fn resolve_font_size(style: &ComputedStyle, parent_font_size: f32, root_font_size: f32) -> f32 {
    let _ = root_font_size;
    match style.get(PropertyId::FontSize) {
        Some(CssValue::Length(v, LengthUnit::Em)) => (*v as f32 * parent_font_size).max(0.0),
        Some(CssValue::Length(v, LengthUnit::Rem)) => (*v as f32 * root_font_size).max(0.0),
        Some(v) => {
            if let Some(px) = resolve_length(v, parent_font_size, root_font_size, LayoutSize::zero(), None) {
                return px.max(0.0);
            }
            match v.as_keyword() {
                Some("xx-small") => 16.0 / 1.2f32.powi(3),
                Some("x-small") => 16.0 / 1.2f32.powi(2),
                Some("small") => 16.0 / 1.2,
                Some("medium") => 16.0,
                Some("large") => 16.0 * 1.2,
                Some("x-large") => 16.0 * 1.2f32.powi(2),
                Some("xx-large") => 16.0 * 1.2f32.powi(3),
                Some("xxx-large") => 16.0 * 1.2f32.powi(4),
                Some("smaller") => parent_font_size * 0.8333,
                Some("larger") => parent_font_size * 1.2,
                _ => parent_font_size,
            }
        }
        None => parent_font_size,
    }
}

pub fn resolve_font_weight(style: &ComputedStyle, parent_weight: u16) -> u16 {
    match style.get(PropertyId::FontWeight) {
        Some(CssValue::Number(n)) => (*n as u16).clamp(1, 1000),
        Some(CssValue::Keyword(k)) => match k.as_str() {
            "normal" => 400,
            "bold" => 700,
            "bolder" => {
                if parent_weight < 400 {
                    400
                } else if parent_weight < 700 {
                    700
                } else {
                    900
                }
            }
            "lighter" => {
                if parent_weight > 700 {
                    700
                } else if parent_weight > 400 {
                    400
                } else {
                    100
                }
            }
            other => other.parse::<u16>().unwrap_or(parent_weight).clamp(1, 1000),
        },
        _ => parent_weight,
    }
}

/// Font family as a comma-joined string for the measurer. Returned
/// as `Rc<str>` (M13) so inline atoms share one allocation instead
/// of cloning a fresh `String` per atom.
pub fn font_family(style: &ComputedStyle) -> Rc<str> {
    match style.get(PropertyId::FontFamily) {
        Some(CssValue::List(items)) => {
            let joined = items
                .iter()
                .map(|v| match v {
                    CssValue::Str(s) => s.clone(),
                    other => other.to_css(),
                })
                .collect::<Vec<_>>()
                .join(", ");
            Rc::from(joined.as_str())
        }
        Some(v) => Rc::from(v.to_css().as_str()),
        None => Rc::from("sans-serif"),
    }
}

/// Resolve `line-height` to px for the given font size.
pub fn resolve_line_height(style: &ComputedStyle, font_size: f32, measurer: &dyn TextMeasurer) -> f32 {
    match style.get(PropertyId::LineHeight) {
        Some(CssValue::Keyword(k)) if k == "normal" => measurer.line_height(font_size),
        Some(CssValue::Number(n)) => (*n as f32 * font_size).max(0.0),
        Some(v) => resolve_length(v, font_size, font_size, LayoutSize::zero(), Some(font_size))
            .unwrap_or_else(|| measurer.line_height(font_size)),
        None => measurer.line_height(font_size),
    }
}

fn is_block_level(display: Display) -> bool {
    // InlineFlex/InlineGrid are inline-level on the outside (atomic
    // inline boxes); they only establish a flex/grid context inside.
    matches!(display, Display::Block | Display::FlowRoot | Display::Flex | Display::Grid)
}

/// Preferred (min-content, max-content) **border-box** widths of a
/// layout node. Used for shrink-to-fit (inline-block, absolute auto
/// width, flex-basis auto). This is a measure-only pass: it does not
/// mutate geometry. Approximations: flex containers are measured as
/// block containers; percentage widths resolve against an indefinite
/// base and therefore count as auto.
pub fn preferred_widths(
    node: &LayoutNode,
    measurer: &dyn TextMeasurer,
    parent_font_size: f32,
    root_font_size: f32,
) -> (f32, f32) {
    let font_size = resolve_font_size(&node.style, parent_font_size, root_font_size);
    let family = font_family(&node.style);
    let weight = resolve_font_weight(&node.style, 400);
    // Edges: padding + border only (margins do not count towards the
    // preferred width of the box itself).
    let pad_border = {
        let pad = edge_sum(&node.style, PropertyId::PaddingLeft, PropertyId::PaddingRight, font_size, root_font_size);
        let bdr = border_width(&node.style, font_size, root_font_size) * 2.0;
        pad + bdr
    };
    if let Some(text) = &node.text {
        let ws = style_keyword(&node.style, PropertyId::WhiteSpace).unwrap_or("normal");
        let full = measurer.measure_text(text, font_size, &family, weight);
        let min = if ws == "pre" || ws == "pre-wrap" {
            full
        } else {
            longest_word_width(text, measurer, font_size, &family, weight)
        };
        return (min, full);
    }
    // Definite width wins.
    if let Some(w) = resolve_length_or_auto(
        &node.style,
        PropertyId::Width,
        font_size,
        root_font_size,
        LayoutSize::zero(),
        None,
    ) {
        // `width` is a content width (content-box unless border-box).
        let content = w;
        let total = if style_keyword(&node.style, PropertyId::BoxSizing) == Some("border-box") {
            content
        } else {
            content + pad_border
        };
        return (total, total);
    }
    let inline_kids = node.children.iter().all(|c| !is_block_level(c.display) || c.text.is_some());
    // M55: form controls size from their attributes + the
    // measurer, not their content — a textarea's text does not
    // widen it (`cols` does), and an empty button gets its 2ch
    // floor. `<select>` reports no width here (its width comes
    // from its option text, below); CSS width already returned
    // above, exactly like the `<img>` precedent.
    if let Some((Some(w), _)) = form_control_intrinsic(node, font_size, measurer) {
        return (w + pad_border, w + pad_border);
    }
    if node.children.is_empty() {
        // Replaced <img> / <input type=image> with no definite
        // CSS width (that case returned above): the width
        // attribute wins next, then the decoded intrinsic width.
        // This is the browser order — CSS > attributes >
        // intrinsic (attributes are presentational hints,
        // overridden by author CSS). The M8 plan's parenthetical
        // "attributes > CSS" is not followed, for exactly that
        // reason; see RESOURCE_EVALUATION.md.
        if let Some(dom) = &node.node {
            // M56: an <input type=image> sizes from its decoded
            // size exactly like an <img> (shared
            // `is_image_element` predicate). The form-control
            // check above returns `None` for it, so it falls
            // through to this branch.
            if dom.borrow().is_image_element() {
                if let Some(w) = attr_size(dom, "width") {
                    return (w + pad_border, w + pad_border);
                }
                if let Some((iw, _)) = node.intrinsic_size {
                    let w = iw as f32;
                    return (w + pad_border, w + pad_border);
                }
            }
            // M85: <canvas> sizes like an <img> but from its
            // `width`/`height` attributes, else the HTML spec
            // defaults 300×150 (its bitmap size, not a decoded
            // image — a canvas has no `intrinsic_size`).
            if dom.borrow().is_canvas_element() {
                if let Some(w) = attr_size(dom, "width") {
                    return (w + pad_border, w + pad_border);
                }
                return (300.0 + pad_border, 300.0 + pad_border);
            }
            // M184: <iframe> default size 300x150 (HTML spec),
            // width attribute wins (presentational hint).
            if dom.borrow().tag_name().is_some_and(|t| t.eq_ignore_ascii_case("iframe")) {
                let w = attr_size(dom, "width").unwrap_or(300.0);
                return (w + pad_border, w + pad_border);
            }
        }
        // Replaced element with no content (e.g. <img> without size).
        return (pad_border, pad_border);
    }
    if matches!(node.display, Display::Flex | Display::InlineFlex) {
        // Flex container: row sums its items (+ gaps), column takes
        // the widest item. Absolutely-positioned children are not
        // flex items and do not contribute.
        let row = matches!(
            style_keyword(&node.style, PropertyId::FlexDirection).unwrap_or("row"),
            "row" | "row-reverse"
        );
        let gap = node
            .style
            .get(if row { PropertyId::ColumnGap } else { PropertyId::RowGap })
            .and_then(|v| resolve_length(v, font_size, root_font_size, LayoutSize::zero(), None))
            .unwrap_or(0.0)
            .max(0.0);
        let mut items = 0usize;
        let mut min = 0.0f32;
        let mut max = 0.0f32;
        for child in &node.children {
            if child.display == Display::None
                || matches!(child.position, Position::Absolute | Position::Fixed)
            {
                continue;
            }
            items += 1;
            let (cmin, cmax) = preferred_widths(child, measurer, font_size, root_font_size);
            if row {
                min += cmin;
                max += cmax;
            } else {
                min = min.max(cmin);
                max = max.max(cmax);
            }
        }
        let gaps = gap * items.saturating_sub(1) as f32;
        // A row flex item's own min/max widths also bound it.
        let (min, max) = if row {
            (min + gaps, max + gaps)
        } else {
            (min, max)
        };
        return (min + pad_border, max + pad_border);
    }
    if matches!(node.display, Display::Grid | Display::InlineGrid) {
        // Grid container: track sizes from content (see
        // `grid::grid_preferred_widths`).
        return crate::grid::grid_preferred_widths(node, measurer, parent_font_size, root_font_size);
    }
    if inline_kids {
        // Inline content: min = longest word/atomic, max = sum.
        let mut min = 0.0f32;
        let mut max = 0.0f32;
        for child in &node.children {
            let (cmin, cmax) = preferred_widths(child, measurer, font_size, root_font_size);
            min = min.max(cmin);
            max += cmax;
        }
        (min + pad_border, max + pad_border)
    } else {
        // Block content: min/max = widest child.
        let mut min = 0.0f32;
        let mut max = 0.0f32;
        for child in &node.children {
            if child.display == Display::None {
                continue;
            }
            let (cmin, cmax) = preferred_widths(child, measurer, font_size, root_font_size);
            min = min.max(cmin);
            max = max.max(cmax);
        }
        (min + pad_border, max + pad_border)
    }
}

fn longest_word_width(
    text: &str,
    measurer: &dyn TextMeasurer,
    font_size: f32,
    family: &str,
    weight: u16,
) -> f32 {
    text.split(|c: char| c.is_whitespace() || c == '-')
        .map(|w| measurer.measure_text(w, font_size, family, weight))
        .fold(0.0f32, f32::max)
}

pub(crate) fn edge_sum(
    style: &ComputedStyle,
    left: PropertyId,
    right: PropertyId,
    font_size: f32,
    root_font_size: f32,
) -> f32 {
    let l = style
        .get(left)
        .and_then(|v| resolve_length(v, font_size, root_font_size, LayoutSize::zero(), None))
        .unwrap_or(0.0)
        .max(0.0);
    let r = style
        .get(right)
        .and_then(|v| resolve_length(v, font_size, root_font_size, LayoutSize::zero(), None))
        .unwrap_or(0.0)
        .max(0.0);
    l + r
}

/// Border width (single value, all four sides in M3).
pub fn border_width(style: &ComputedStyle, font_size: f32, root_font_size: f32) -> f32 {
    if style_keyword(style, PropertyId::BorderStyle) == Some("none") {
        return 0.0;
    }
    match style.get(PropertyId::BorderWidth) {
        Some(CssValue::Keyword(k)) => match k.as_str() {
            "thin" => 1.0,
            "medium" => 3.0,
            "thick" => 5.0,
            _ => 0.0,
        },
        Some(v) => resolve_length(v, font_size, root_font_size, LayoutSize::zero(), None)
            .unwrap_or(0.0)
            .max(0.0),
        None => 0.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_css::CssValue;
    use veyra_style::PropertyId;

    fn style_with(prop: PropertyId, value: CssValue) -> ComputedStyle {
        let mut s = ComputedStyle::default();
        s.values.insert(prop, Rc::new(value));
        s
    }

    #[test]
    fn length_resolution() {
        let vp = LayoutSize::new(800.0, 600.0);
        assert_eq!(resolve_length(&CssValue::Length(10.0, LengthUnit::Px), 16.0, 16.0, vp, None), Some(10.0));
        assert_eq!(resolve_length(&CssValue::Length(2.0, LengthUnit::Em), 16.0, 16.0, vp, None), Some(32.0));
        assert_eq!(resolve_length(&CssValue::Length(2.0, LengthUnit::Rem), 16.0, 20.0, vp, None), Some(40.0));
        assert_eq!(resolve_length(&CssValue::Percentage(50.0), 16.0, 16.0, vp, Some(200.0)), Some(100.0));
        assert_eq!(resolve_length(&CssValue::Percentage(50.0), 16.0, 16.0, vp, None), None);
        assert_eq!(resolve_length(&CssValue::Length(50.0, LengthUnit::Vw), 16.0, 16.0, vp, None), Some(400.0));
        assert_eq!(resolve_length(&CssValue::Length(1.0, LengthUnit::In), 16.0, 16.0, vp, None), Some(96.0));
        assert_eq!(resolve_length(&CssValue::Number(0.0), 16.0, 16.0, vp, None), Some(0.0));
        assert_eq!(resolve_length(&CssValue::Keyword("auto".into()), 16.0, 16.0, vp, None), None);
    }

    #[test]
    fn calc_resolution() {
        // M87: calc evaluates in `resolve_length` — the only
        // place a `%` can get its base — so every caller
        // (widths, margins, font-size, flex, borders) gets it.
        let vp = LayoutSize::new(800.0, 600.0);
        let calc = |s: &str| CssValue::parse(s);
        assert_eq!(
            resolve_length(&calc("calc(100% - 20px)"), 16.0, 16.0, vp, Some(200.0)),
            Some(180.0)
        );
        assert_eq!(
            resolve_length(&calc("calc(50% + 10px)"), 16.0, 16.0, vp, Some(200.0)),
            Some(110.0)
        );
        assert_eq!(
            resolve_length(&calc("calc(10px * 2)"), 16.0, 16.0, vp, None),
            Some(20.0)
        );
        assert_eq!(
            resolve_length(&calc("calc((10px + 5px) * 2)"), 16.0, 16.0, vp, None),
            Some(30.0)
        );
        assert_eq!(
            resolve_length(&calc("calc(2em + 10px)"), 16.0, 20.0, vp, None),
            Some(42.0)
        );
        // `%` with no base is unresolvable, never silently 0.
        assert_eq!(
            resolve_length(&calc("calc(100% - 20px)"), 16.0, 16.0, vp, None),
            None
        );
        // Invalid calcs resolve to None, like any other
        // unresolvable value.
        assert_eq!(
            resolve_length(&calc("calc(1px +)"), 16.0, 16.0, vp, Some(200.0)),
            None
        );
        assert_eq!(
            resolve_length(&calc("calc(10px * 1px)"), 16.0, 16.0, vp, None),
            None
        );
        // `font-size: calc(...)` works through
        // `resolve_font_size` for free.
        let s = style_with(PropertyId::FontSize, calc("calc(16px / 2)"));
        assert_eq!(resolve_font_size(&s, 16.0, 16.0), 8.0);
    }

    #[test]
    fn font_size_keywords() {
        let s = style_with(PropertyId::FontSize, CssValue::Keyword("large".into()));
        assert!((resolve_font_size(&s, 16.0, 16.0) - 19.2).abs() < 0.01);
        let s = style_with(PropertyId::FontSize, CssValue::Keyword("smaller".into()));
        assert!((resolve_font_size(&s, 12.0, 16.0) - 10.0).abs() < 0.01);
        let s = style_with(PropertyId::FontSize, CssValue::Length(1.5, LengthUnit::Em));
        assert_eq!(resolve_font_size(&s, 20.0, 16.0), 30.0);
    }
}
