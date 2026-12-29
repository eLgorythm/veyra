//! CSS Anchor Positioning Tier 1 grammar (M266): `anchor()`,
//! `anchor-size()`, `anchor-name`, `position-anchor` and
//! `position-area` value parsing. Pure value grammar — layout
//! resolution lives in `veyra-layout`, validation in
//! `veyra-style`. Writing mode assumption for the logical
//! keywords is horizontal-tb / LTR (recorded Tier 1 limit).

use crate::value::CssValue;

/// A `<dashed-ident>`: `--` plus a non-empty ident-ish tail.
/// Case-sensitive (custom-property-name rules).
pub fn is_dashed_ident(s: &str) -> bool {
    let Some(rest) = s.strip_prefix("--") else {
        return false;
    };
    !rest.is_empty()
        && rest
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || (c as u32) >= 0x80)
}

/// `anchor-name: none | <dashed-ident>+`. Returns the names
/// (`Some(vec![])` for `none`), `None` when invalid.
pub fn parse_anchor_name(value: &CssValue) -> Option<Vec<String>> {
    match value {
        CssValue::Keyword(k) if k == "none" => Some(Vec::new()),
        CssValue::Keyword(k) if is_dashed_ident(k) => Some(vec![k.clone()]),
        CssValue::List(items) if !items.is_empty() => {
            let mut out = Vec::new();
            for item in items {
                match item {
                    CssValue::Keyword(k) if is_dashed_ident(k) => out.push(k.clone()),
                    _ => return None,
                }
            }
            Some(out)
        }
        _ => None,
    }
}

/// `position-anchor: auto | normal | none | <dashed-ident>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PositionAnchor {
    /// Initial: the implicit anchor, if any.
    Auto,
    /// Explicitly no default anchor.
    None,
    Named(String),
}

pub fn parse_position_anchor(value: &CssValue) -> Option<PositionAnchor> {
    match value {
        CssValue::Keyword(k) if k == "auto" || k == "normal" => Some(PositionAnchor::Auto),
        CssValue::Keyword(k) if k == "none" => Some(PositionAnchor::None),
        CssValue::Keyword(k) if is_dashed_ident(k) => {
            Some(PositionAnchor::Named(k.clone()))
        }
        _ => None,
    }
}

/// `<anchor-side>`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AnchorSide {
    Top,
    Right,
    Bottom,
    Left,
    Start,
    End,
    SelfStart,
    SelfEnd,
    Inside,
    Outside,
    Percent(f64),
}

fn parse_anchor_side(value: &CssValue) -> Option<AnchorSide> {
    match value {
        CssValue::Percentage(p) if p.is_finite() => Some(AnchorSide::Percent(*p)),
        CssValue::Keyword(k) => Some(match k.as_str() {
            "top" => AnchorSide::Top,
            "right" => AnchorSide::Right,
            "bottom" => AnchorSide::Bottom,
            "left" => AnchorSide::Left,
            "start" => AnchorSide::Start,
            "end" => AnchorSide::End,
            "self-start" => AnchorSide::SelfStart,
            "self-end" => AnchorSide::SelfEnd,
            "inside" => AnchorSide::Inside,
            "outside" => AnchorSide::Outside,
            _ => return None,
        }),
        _ => None,
    }
}

/// `anchor( <anchor-name>? && <anchor-side>, <fallback>? )`.
/// The value parser drops commas, so the fallback is simply
/// the trailing component(s) after name + side.
#[derive(Debug, Clone, PartialEq)]
pub struct AnchorFn {
    pub name: Option<String>,
    pub side: AnchorSide,
    pub fallback: Option<CssValue>,
}

/// `anchor-size( <anchor-name>? && <anchor-size>, <fallback>? )`.
#[derive(Debug, Clone, PartialEq)]
pub struct AnchorSizeFn {
    pub name: Option<String>,
    /// width | height | block | inline | self-block | self-inline
    pub dimension: String,
    pub fallback: Option<CssValue>,
}

fn fallback_of(rest: &[CssValue]) -> Option<CssValue> {
    match rest.len() {
        0 => None,
        1 => Some(rest[0].clone()),
        _ => Some(CssValue::List(rest.to_vec())),
    }
}

pub fn parse_anchor_fn(value: &CssValue) -> Option<AnchorFn> {
    let CssValue::Function(name, args) = value else {
        return None;
    };
    if name != "anchor" || args.is_empty() {
        return None;
    }
    // Scan the first two components for name + side in either
    // order; everything after them is the fallback.
    let mut anchor_name: Option<String> = None;
    let mut side: Option<AnchorSide> = None;
    let mut consumed = 0usize;
    for arg in args.iter().take(2) {
        if side.is_none() {
            if let Some(s) = parse_anchor_side(arg) {
                side = Some(s);
                consumed += 1;
                continue;
            }
        }
        if anchor_name.is_none() {
            if let CssValue::Keyword(k) = arg {
                if is_dashed_ident(k) {
                    anchor_name = Some(k.clone());
                    consumed += 1;
                    continue;
                }
            }
        }
        break;
    }
    let side = side?;
    Some(AnchorFn {
        name: anchor_name,
        side,
        fallback: fallback_of(&args[consumed..]),
    })
}

pub fn parse_anchor_size_fn(value: &CssValue) -> Option<AnchorSizeFn> {
    let CssValue::Function(name, args) = value else {
        return None;
    };
    if name != "anchor-size" || args.is_empty() {
        return None;
    }
    let mut anchor_name: Option<String> = None;
    let mut dimension: Option<String> = None;
    let mut consumed = 0usize;
    for arg in args.iter().take(2) {
        if dimension.is_none() {
            if let CssValue::Keyword(k) = arg {
                if matches!(
                    k.as_str(),
                    "width" | "height" | "block" | "inline" | "self-block" | "self-inline"
                ) {
                    dimension = Some(k.clone());
                    consumed += 1;
                    continue;
                }
            }
        }
        if anchor_name.is_none() {
            if let CssValue::Keyword(k) = arg {
                if is_dashed_ident(k) {
                    anchor_name = Some(k.clone());
                    consumed += 1;
                    continue;
                }
            }
        }
        break;
    }
    // `anchor-size()` with no dimension defaults to the size
    // in the axis of the property it is used in; the caller
    // resolves `""` that way.
    Some(AnchorSizeFn {
        name: anchor_name,
        dimension: dimension.unwrap_or_default(),
        fallback: fallback_of(&args[consumed..]),
    })
}

/// Does `value` contain an `anchor()` / `anchor-size()`
/// function anywhere (top level, inside `calc()`, groups)?
pub fn contains_anchor_fn(value: &CssValue, which: &str) -> bool {
    match value {
        CssValue::Function(name, args) => {
            name == which || args.iter().any(|a| contains_anchor_fn(a, which))
        }
        CssValue::List(items) | CssValue::Group(items) => {
            items.iter().any(|a| contains_anchor_fn(a, which))
        }
        _ => false,
    }
}

/// Replace every `anchor()` / `anchor-size()` in `value` with
/// `f(parsed)` — layout uses this to substitute resolved px
/// lengths before handing the value to calc/length resolution.
/// A function `f` cannot resolve is left in place (the length
/// resolver then returns `None`, i.e. auto).
pub fn substitute_anchor_fns(
    value: &CssValue,
    f: &mut dyn FnMut(&CssValue) -> Option<CssValue>,
) -> CssValue {
    match value {
        CssValue::Function(name, _) if name == "anchor" || name == "anchor-size" => {
            f(value).unwrap_or_else(|| value.clone())
        }
        CssValue::Function(name, args) => CssValue::Function(
            name.clone(),
            args.iter().map(|a| substitute_anchor_fns(a, f)).collect(),
        ),
        CssValue::List(items) => {
            CssValue::List(items.iter().map(|a| substitute_anchor_fns(a, f)).collect())
        }
        CssValue::Group(items) => {
            CssValue::Group(items.iter().map(|a| substitute_anchor_fns(a, f)).collect())
        }
        other => other.clone(),
    }
}

/// One axis of a `position-area`: a cell range in the 3×3
/// grid around the anchor (0 = before, 1 = anchor track,
/// 2 = after; end exclusive).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AreaSpan {
    pub start: u8,
    pub end: u8,
}

impl AreaSpan {
    pub const BEFORE: AreaSpan = AreaSpan { start: 0, end: 1 };
    pub const CENTER: AreaSpan = AreaSpan { start: 1, end: 2 };
    pub const AFTER: AreaSpan = AreaSpan { start: 2, end: 3 };
    pub const SPAN_BEFORE: AreaSpan = AreaSpan { start: 0, end: 2 };
    pub const SPAN_AFTER: AreaSpan = AreaSpan { start: 1, end: 3 };
    pub const SPAN_ALL: AreaSpan = AreaSpan { start: 0, end: 3 };
}

/// Parsed `position-area` (never `none` — that is `None`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PositionArea {
    pub row: AreaSpan,
    pub col: AreaSpan,
}

enum Axis {
    Row,
    Col,
    Both,
}

fn area_keyword(k: &str) -> Option<(Axis, AreaSpan)> {
    use AreaSpan as S;
    Some(match k {
        "top" | "block-start" | "y-start" | "self-block-start" => (Axis::Row, S::BEFORE),
        "bottom" | "block-end" | "y-end" | "self-block-end" => (Axis::Row, S::AFTER),
        "left" | "inline-start" | "x-start" | "self-inline-start" => (Axis::Col, S::BEFORE),
        "right" | "inline-end" | "x-end" | "self-inline-end" => (Axis::Col, S::AFTER),
        "span-top" | "span-block-start" | "span-y-start" | "span-self-block-start" => {
            (Axis::Row, S::SPAN_BEFORE)
        }
        "span-bottom" | "span-block-end" | "span-y-end" | "span-self-block-end" => {
            (Axis::Row, S::SPAN_AFTER)
        }
        "span-left" | "span-inline-start" | "span-x-start" | "span-self-inline-start" => {
            (Axis::Col, S::SPAN_BEFORE)
        }
        "span-right" | "span-inline-end" | "span-x-end" | "span-self-inline-end" => {
            (Axis::Col, S::SPAN_AFTER)
        }
        "center" => (Axis::Both, S::CENTER),
        "span-all" => (Axis::Both, S::SPAN_ALL),
        _ => return None,
    })
}

/// Parse `position-area`. Outer `None` = invalid value;
/// inner `None` = `none`.
pub fn parse_position_area(value: &CssValue) -> Option<Option<PositionArea>> {
    let keywords: Vec<&str> = match value {
        CssValue::Keyword(k) => vec![k.as_str()],
        CssValue::List(items) => {
            let mut out = Vec::new();
            for item in items {
                match item {
                    CssValue::Keyword(k) => out.push(k.as_str()),
                    _ => return None,
                }
            }
            out
        }
        _ => return None,
    };
    if keywords == ["none"] {
        return Some(None);
    }
    if keywords.is_empty() || keywords.len() > 2 {
        return None;
    }
    let mut row: Option<AreaSpan> = None;
    let mut col: Option<AreaSpan> = None;
    for k in &keywords {
        let (axis, span) = area_keyword(k)?;
        match axis {
            Axis::Row => {
                if row.is_some() {
                    return None;
                }
                row = Some(span);
            }
            Axis::Col => {
                if col.is_some() {
                    return None;
                }
                col = Some(span);
            }
            Axis::Both => {
                // `center` / `span-all` fill whichever axis is
                // still unset (both when alone).
                if row.is_none() && col.is_none() && keywords.len() == 1 {
                    row = Some(span);
                    col = Some(span);
                } else if row.is_none() {
                    row = Some(span);
                } else if col.is_none() {
                    col = Some(span);
                } else {
                    return None;
                }
            }
        }
    }
    Some(Some(PositionArea {
        row: row.unwrap_or(AreaSpan::CENTER),
        col: col.unwrap_or(AreaSpan::CENTER),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> CssValue {
        CssValue::parse(s)
    }

    #[test]
    fn anchor_fn_grammar() {
        let f = parse_anchor_fn(&parse("anchor(--btn bottom)")).unwrap();
        assert_eq!(f.name.as_deref(), Some("--btn"));
        assert_eq!(f.side, AnchorSide::Bottom);
        assert!(f.fallback.is_none());
        // Side first, name second (&&), with fallback.
        let f = parse_anchor_fn(&parse("anchor(bottom --btn, 10px)")).unwrap();
        assert_eq!(f.name.as_deref(), Some("--btn"));
        assert_eq!(f.fallback, Some(CssValue::Length(10.0, crate::LengthUnit::Px)));
        // Default anchor + percentage side.
        let f = parse_anchor_fn(&parse("anchor(50%)")).unwrap();
        assert!(f.name.is_none());
        assert_eq!(f.side, AnchorSide::Percent(50.0));
        assert!(parse_anchor_fn(&parse("anchor(--btn)")).is_none());
        assert!(parse_anchor_fn(&parse("anchor(bogus)")).is_none());
        let s = parse_anchor_size_fn(&parse("anchor-size(--btn width, 40px)")).unwrap();
        assert_eq!(s.dimension, "width");
        assert!(s.fallback.is_some());
        let s = parse_anchor_size_fn(&parse("anchor-size(height)")).unwrap();
        assert!(s.name.is_none());
    }

    #[test]
    fn position_area_grammar() {
        let a = parse_position_area(&parse("bottom")).unwrap().unwrap();
        assert_eq!((a.row, a.col), (AreaSpan::AFTER, AreaSpan::CENTER));
        let a = parse_position_area(&parse("top left")).unwrap().unwrap();
        assert_eq!((a.row, a.col), (AreaSpan::BEFORE, AreaSpan::BEFORE));
        let a = parse_position_area(&parse("left span-bottom")).unwrap().unwrap();
        assert_eq!((a.row, a.col), (AreaSpan::SPAN_AFTER, AreaSpan::BEFORE));
        let a = parse_position_area(&parse("bottom span-all")).unwrap().unwrap();
        assert_eq!((a.row, a.col), (AreaSpan::AFTER, AreaSpan::SPAN_ALL));
        assert_eq!(parse_position_area(&parse("none")), Some(None));
        assert!(parse_position_area(&parse("top bottom")).is_none());
        assert!(parse_position_area(&parse("bogus")).is_none());
    }

    #[test]
    fn names() {
        assert_eq!(
            parse_anchor_name(&parse("--a --b")),
            Some(vec!["--a".to_string(), "--b".to_string()])
        );
        assert_eq!(parse_anchor_name(&parse("none")), Some(vec![]));
        assert!(parse_anchor_name(&parse("btn")).is_none());
        assert_eq!(
            parse_position_anchor(&parse("--btn")),
            Some(PositionAnchor::Named("--btn".into()))
        );
        assert_eq!(parse_position_anchor(&parse("auto")), Some(PositionAnchor::Auto));
    }
}
