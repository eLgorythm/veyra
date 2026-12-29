//! Cascade: collect matched declarations, pick winners.
//!
//! Rank order (lowest → highest), per CSS Cascade 5 with no user origin
//! in M2:
//!   normal UA < normal Author < normal Inline
//!   < !important Author < !important Inline < !important UA
//!
//! M75: winner selection is SINGLE-PASS, no sort. The cascade
//! comparison is a total order for one element's declaration
//! stream — `order` is unique per declaration (`collect_
//! matched_declarations` increments it per push; inline decls
//! use a disjoint `1_000_000 + order` range) — and the
//! downstream only needs the winner SET, so one pass over the
//! stream keeping the best declaration per property is exact.
//! On a full tie the LATER declaration in the stream wins
//! (`>=`, not `>`), matching the old stable-sort + last-wins
//! behavior.
//! Collection runs over *compiled* rules (`crate::compiled`):
//! shorthand expansion, property-id resolution, validation,
//! specificity, and `@media` evaluation all happen once per rule
//! at compile time; the per-element path only tests the indexed
//! candidates and copies already-validated declarations.
use veyra_css::{media_query_applies, CssStyleDeclaration, CssValue, Viewport};
use veyra_dom::NodeRef;

use crate::compiled::{CompiledRule, RuleIndex};
use crate::matching::{matches_selector_list_ctx, MatchContext};
use crate::properties::{expand_shorthand, validate_value, PropertyId};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin {
    UserAgent,
    Author,
    Inline,
    /// M258: WAAPI animated values (CSS Cascade 5 animation
    /// origin — above normal inline, below author
    /// `!important`).
    Animation,
    /// M265: CSS transition values (CSS Cascade 5
    /// transition origin — above author AND inline
    /// `!important`, below UA `!important`).
    Transition,
}

#[derive(Debug, Clone)]
pub struct MatchedDeclaration {
    pub property: PropertyId,
    pub value: CssValue,
    pub important: bool,
    pub origin: Origin,
    pub specificity: (u32, u32, u32),
    pub order: usize,
    /// M219: cascade-layer order index; `None` = unlayered.
    pub layer: Option<usize>,
}

/// M219: layer tie-break key within one rank (CSS Cascade 5
/// §3.2). Normal: unlayered beats layered, later layer beats
/// earlier. `!important` reverses: layered beats unlayered,
/// earlier beats later.
fn layer_key(important: bool, layer: Option<usize>) -> usize {
    match (important, layer) {
        (false, None) => usize::MAX,
        (false, Some(idx)) => idx,
        (true, None) => 0,
        (true, Some(idx)) => usize::MAX - idx,
    }
}

fn rank(important: bool, origin: Origin) -> u32 {
    match (important, origin) {
        (false, Origin::UserAgent) => 0,
        (false, Origin::Author) => 1,
        (false, Origin::Inline) => 2,
        // M258: normal animations sit between normal inline
        // and author !important (CSS Cascade 5). Animated
        // declarations are never important themselves.
        (false, Origin::Animation) => 3,
        (true, Origin::Author) => 4,
        (true, Origin::Inline) => 5,
        (true, Origin::Animation) => 3,
        // M265: transitions beat author/inline !important;
        // only UA !important sits above them.
        (false, Origin::Transition) => 6,
        (true, Origin::Transition) => 6,
        (true, Origin::UserAgent) => 7,
    }
}

/// Does this `@media` condition apply at `viewport`? Full
/// evaluation (M12 Fase B): `max/min-width/height` (px),
/// `orientation`, `and`/`,`/`not`/`only`, media types
/// `all`/`screen`. See `veyra_css::media_query_applies` for the
/// exact coverage and the fail-closed rules for malformed or
/// unsupported conditions.
pub fn media_applies(condition: &str, viewport: &Viewport) -> bool {
    media_query_applies(condition, viewport)
}

/// Collect the declarations that match `node`, in cascade order.
/// `compiled` is the flat compiled rule list (document order) and
/// `index` its rule index; only indexed candidates are tested, in
/// `seq` order, so the pushed declarations come out in exactly the
/// order the old per-rule scan produced them (same `order` values
/// relative to each other — the cascade sort only compares them).
/// Inline styles are still expanded per element: they are
/// per-node by nature (see `parse_inline_style_for`).
pub fn collect_matched_declarations(
    node: &NodeRef,
    compiled: &[CompiledRule],
    index: &RuleIndex,
    inline: Option<&CssStyleDeclaration>,
    order_base: usize,
    ctx: &mut MatchContext,
) -> Vec<MatchedDeclaration> {
    collect_matched_filtered(node, compiled, index, inline, order_base, ctx, &|_| true)
}

/// M223: like `collect_matched_declarations`, with a per-rule
/// gate (the `@container` filter for this element).
#[allow(clippy::too_many_arguments)]
pub fn collect_matched_filtered(
    node: &NodeRef,
    compiled: &[CompiledRule],
    index: &RuleIndex,
    inline: Option<&CssStyleDeclaration>,
    order_base: usize,
    ctx: &mut MatchContext,
    rule_gate: &dyn Fn(&crate::compiled::CompiledRule) -> bool,
) -> Vec<MatchedDeclaration> {
    let mut out = Vec::new();
    let mut order = order_base;
    for &i in &index.candidates(node) {
        let rule = &compiled[i];
        if !rule.containers.is_empty() && !rule_gate(rule) {
            continue;
        }
        // M200: specificity from matching selectors only;
        // pseudo-element rules don't cascade onto the element.
        // M222: ::backdrop background cascades into an internal
        // custom property the paint layer reads (tier 1).
        if let Some(bspec) = crate::matching::backdrop_specificity(node, &rule.selectors, ctx) {
            for decl in &rule.decls {
                if matches!(decl.property, PropertyId::BackgroundColor | PropertyId::Background) {
                    out.push(MatchedDeclaration {
                        property: PropertyId::Custom("--veyra-backdrop".to_string()),
                        value: decl.value.clone(),
                        important: decl.important,
                        origin: rule.origin,
                        specificity: bspec,
                        order,
                        layer: rule.layer,
                    });
                    order += 1;
                }
            }
        }
        let Some(specificity) = crate::matching::matching_specificity(node, &rule.selectors, ctx)
        else {
            continue;
        };
        for decl in &rule.decls {
            out.push(MatchedDeclaration {
                property: decl.property.clone(),
                value: decl.value.clone(),
                important: decl.important,
                origin: rule.origin,
                specificity,
                order,
                layer: rule.layer,
            });
            order += 1;
        }
    }
    if let Some(inline) = inline {
        for decl in &inline.declarations {
            for expanded in expand_shorthand(decl) {
                let prop = PropertyId::from_name(&expanded.property);
                if matches!(prop, PropertyId::Unknown(_)) {
                    continue;
                }
                if !validate_value(&prop, &expanded.value) {
                    continue;
                }
                out.push(MatchedDeclaration {
                    property: prop,
                    value: expanded.value.clone(),
                    important: expanded.important,
                    origin: Origin::Inline,
                    specificity: (1, 0, 0),
                    order: 1_000_000 + order,
                    layer: None,
                });
                order += 1;
            }
        }
    }
    // M258: WAAPI animated values from the overlay, in
    // composite order (later animations win ties via the
    // disjoint order range above inline's).
    for (property, value, kind) in crate::animation::animated_declarations_kind(node) {
        let origin = match kind {
            crate::animation::OverlayKind::Animation => Origin::Animation,
            crate::animation::OverlayKind::Transition => Origin::Transition,
        };
        let decls = veyra_css::parse_inline_style(&format!("{property}: {value}"));
        for decl in &decls.declarations {
            for expanded in expand_shorthand(decl) {
                let prop = PropertyId::from_name(&expanded.property);
                if matches!(prop, PropertyId::Unknown(_)) {
                    continue;
                }
                if !validate_value(&prop, &expanded.value) {
                    continue;
                }
                out.push(MatchedDeclaration {
                    property: prop,
                    value: expanded.value.clone(),
                    important: false,
                    origin,
                    specificity: (1, 0, 0),
                    order: 2_000_000 + order,
                    layer: None,
                });
                order += 1;
            }
        }
    }
    out
}

/// M75: does `a` win over `b` by the cascade total order
/// (rank, specificity, order)? `>=`, not `>`: on a full tie
/// the LATER declaration in the stream wins, matching the old
/// stable `cascade_sort` + last-wins dedup.
fn cascade_beats(a: &MatchedDeclaration, b: &MatchedDeclaration) -> bool {
    let ka = (rank(a.important, a.origin), layer_key(a.important, a.layer), a.specificity, a.order);
    let kb = (rank(b.important, b.origin), layer_key(b.important, b.layer), b.specificity, b.order);
    ka >= kb
}

/// M75: single-pass winner selection, no sort. One pass over
/// the stream keeps the best declaration per property in a
/// 79-slot best-tracker indexed by `PropertyId::slot()`
/// (O(1), no `HashMap`); `Custom` / `Unknown` declarations
/// have no slot and go to a small side list with the same
/// `>=` rule (they are deduped by property equality, as
/// before). Winners are moved out of the input with
/// descending `swap_remove`, their indices collected on the
/// stack (no second pass over the stream, no keep-mask
/// allocation — the keep-mask fallback only triggers for
/// pathological custom counts). The returned winners are the
/// same SET the old sort + find-dedup produced; their Vec
/// ORDER is irrelevant downstream (`compute_winners` sorts
/// `regular` by `PropertyId` and puts customs in a `HashMap`).
pub fn winning_declarations(mut decls: Vec<MatchedDeclaration>) -> Vec<MatchedDeclaration> {
    // Best declaration index per known-property slot.
    let mut best: [Option<usize>; PropertyId::KNOWN_SLOT_COUNT] = [None; PropertyId::KNOWN_SLOT_COUNT];
    // Winner indices for slot-less properties (Custom/Unknown),
    // one per distinct property name.
    let mut side: Vec<usize> = Vec::new();
    for (i, d) in decls.iter().enumerate() {
        match d.property.slot() {
            Some(s) => match best[s] {
                Some(j) if !cascade_beats(d, &decls[j]) => {}
                _ => best[s] = Some(i),
            },
            None => match side.iter().position(|&j| decls[j].property == d.property) {
                Some(k) => {
                    let j = side[k];
                    if cascade_beats(d, &decls[j]) {
                        side[k] = i;
                    }
                }
                None => side.push(i),
            },
        }
    }
    // Move the winners out, largest index first: each
    // `swap_remove` moves the last element into the hole, and
    // every not-yet-removed index is smaller, so no remaining
    // index is ever disturbed.
    let total = best.iter().flatten().count() + side.len();
    if total <= 128 {
        let mut buf = [0usize; 128];
        let mut n = 0;
        for j in best.into_iter().flatten().chain(side) {
            buf[n] = j;
            n += 1;
        }
        buf[..n].sort_unstable_by(|a, b| b.cmp(a));
        let mut winners = Vec::with_capacity(n);
        for &j in &buf[..n] {
            winners.push(decls.swap_remove(j));
        }
        winners
    } else {
        // Pathological custom count: keep-mask fallback.
        let mut keep = vec![false; decls.len()];
        for j in best.into_iter().flatten().chain(side) {
            keep[j] = true;
        }
        decls
            .into_iter()
            .enumerate()
            .filter(|(i, _)| keep[*i])
            .map(|(_, d)| d)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compiled::compile_sheets;
    use veyra_css::Stylesheet;
    use veyra_dom::Node;

    fn node_with(html_tag: &str) -> NodeRef {
        let el = Node::element(html_tag);
        el.borrow_mut().set_attribute("id", "x");
        el.borrow_mut().set_attribute("class", "c");
        el
    }

    #[test]
    fn specificity_beats_order_and_important_beats_inline() {
        let sheet = Stylesheet::parse("p { color: red } #x { color: blue } p { color: green }");
        let node = node_with("p");
        let compiled = compile_sheets(&[(sheet, Origin::Author)], &Viewport::default());
        let index = RuleIndex::new(&compiled);
        let decls = collect_matched_declarations(&node, &compiled, &index, None, 0, &mut MatchContext::new());
        let winners = winning_declarations(decls);
        let color = winners.iter().find(|w| w.property == PropertyId::Color).unwrap();
        assert_eq!(color.value.to_css(), "#0000ff"); // blue via #x specificity
    }

    #[test]
    fn important_author_beats_normal_inline() {
        let sheet = Stylesheet::parse("p { color: red !important }");
        let node = node_with("p");
        let inline = veyra_css::parse_inline_style("color: green;");
        let compiled = compile_sheets(&[(sheet, Origin::Author)], &Viewport::default());
        let index = RuleIndex::new(&compiled);
        let decls = collect_matched_declarations(&node, &compiled, &index, Some(&inline), 0, &mut MatchContext::new());
        let winners = winning_declarations(decls);
        let color = winners.iter().find(|w| w.property == PropertyId::Color).unwrap();
        assert_eq!(color.value.to_css(), "#ff0000");
    }

    #[test]
    fn inline_beats_author_normal_and_ua_loses() {
        let ua = Stylesheet::parse("p { color: black }");
        let author = Stylesheet::parse("p { color: blue }");
        let node = node_with("p");
        let inline = veyra_css::parse_inline_style("color: green;");
        let compiled = compile_sheets(&[(ua, Origin::UserAgent), (author, Origin::Author)], &Viewport::default());
        let index = RuleIndex::new(&compiled);
        let decls = collect_matched_declarations(
            &node,
            &compiled,
            &index,
            Some(&inline),
            0,
            &mut MatchContext::new(),
        );
        let winners = winning_declarations(decls);
        let color = winners.iter().find(|w| w.property == PropertyId::Color).unwrap();
        assert_eq!(color.value.to_css(), "#008000"); // green is named color
    }

    // --- M75 unit tests for the single-pass tracker ---

    fn decl(
        property: PropertyId,
        value: &str,
        important: bool,
        origin: Origin,
        specificity: (u32, u32, u32),
        order: usize,
    ) -> MatchedDeclaration {
        MatchedDeclaration {
            property,
            value: CssValue::Keyword(value.to_string()),
            important,
            origin,
            specificity,
            order,
            layer: None,
        }
    }

    fn winner_value<'a>(winners: &'a [MatchedDeclaration], prop: &PropertyId) -> &'a str {
        match &winners.iter().find(|w| &w.property == prop).unwrap().value {
            CssValue::Keyword(s) => s,
            v => panic!("expected keyword, got {:?}", v),
        }
    }

    fn winner_set(winners: &[MatchedDeclaration]) -> Vec<(String, String)> {
        let mut set: Vec<(String, String)> = winners
            .iter()
            .map(|w| (format!("{:?}", w.property), w.value.to_css()))
            .collect();
        set.sort();
        set
    }

    #[test]
    fn rank_ladder_full_important_order() {
        // The whole !important ladder (plan §2.1): the highest
        // rank wins regardless of stream order or specificity.
        // Deliberately adversarial: the top-ranked decl has the
        // LOWEST specificity and order, and sits first in the
        // stream — the tracker must not depend on either.
        let combos = [
            (false, Origin::UserAgent, "ua"),
            (false, Origin::Author, "author"),
            (false, Origin::Inline, "inline"),
            (true, Origin::Author, "author-imp"),
            (true, Origin::Inline, "inline-imp"),
            (false, Origin::Animation, "animation"),
            (false, Origin::Transition, "transition"),
            (true, Origin::UserAgent, "ua-imp"),
        ];
        let decls: Vec<MatchedDeclaration> = combos
            .iter()
            .enumerate()
            .map(|(i, &(imp, org, v))| {
                let spec = if v == "ua-imp" { (0, 0, 0) } else { (9, 9, 9) };
                decl(PropertyId::Color, v, imp, org, spec, 100 - i)
            })
            .collect();
        let winners = winning_declarations(decls);
        assert_eq!(winners.len(), 1);
        assert_eq!(winner_value(&winners, &PropertyId::Color), "ua-imp");
    }

    #[test]
    fn m265_transition_beats_important_animation_loses() {
        // CSS Cascade 5: transition origin sits above author
        // !important; animation origin below it.
        let decls = vec![
            decl(PropertyId::Opacity, "author-imp", true, Origin::Author, (9, 9, 9), 3),
            decl(PropertyId::Opacity, "animation", false, Origin::Animation, (0, 0, 0), 2),
            decl(PropertyId::Opacity, "transition", false, Origin::Transition, (0, 0, 0), 1),
        ];
        let winners = winning_declarations(decls);
        assert_eq!(winner_value(&winners, &PropertyId::Opacity), "transition");
        let decls = vec![
            decl(PropertyId::Opacity, "animation", false, Origin::Animation, (9, 9, 9), 2),
            decl(PropertyId::Opacity, "author-imp", true, Origin::Author, (0, 0, 0), 1),
        ];
        let winners = winning_declarations(decls);
        assert_eq!(winner_value(&winners, &PropertyId::Opacity), "author-imp");
    }

    #[test]
    fn specificity_beats_order() {
        let decls = vec![
            decl(PropertyId::Color, "low-spec-late", false, Origin::Author, (0, 0, 1), 50),
            decl(PropertyId::Color, "high-spec-early", false, Origin::Author, (1, 0, 0), 1),
        ];
        let winners = winning_declarations(decls);
        assert_eq!(winner_value(&winners, &PropertyId::Color), "high-spec-early");
    }

    #[test]
    fn inline_beats_author_despite_specificity() {
        let decls = vec![
            decl(PropertyId::Color, "author-id", false, Origin::Author, (1, 0, 0), 1),
            decl(PropertyId::Color, "inline-tag", false, Origin::Inline, (0, 0, 1), 1_000_001),
        ];
        let winners = winning_declarations(decls);
        assert_eq!(winner_value(&winners, &PropertyId::Color), "inline-tag");
    }

    #[test]
    fn full_tie_later_stream_position_wins() {
        // Two declarations identical in (rank, specificity,
        // order) — the plan's >= rule: the LATER one in the
        // stream wins, matching stable-sort + last-wins. Real
        // streams never produce a full tie (order is unique
        // per push), but the tracker must implement the rule
        // for any input.
        let decls = vec![
            decl(PropertyId::Color, "first", false, Origin::Author, (0, 1, 0), 7),
            decl(PropertyId::Color, "second", false, Origin::Author, (0, 1, 0), 7),
        ];
        let winners = winning_declarations(decls);
        assert_eq!(winners.len(), 1);
        assert_eq!(winner_value(&winners, &PropertyId::Color), "second");
        // And reversed: the new later one wins.
        let decls = vec![
            decl(PropertyId::Color, "second", false, Origin::Author, (0, 1, 0), 7),
            decl(PropertyId::Color, "first", false, Origin::Author, (0, 1, 0), 7),
        ];
        let winners = winning_declarations(decls);
        assert_eq!(winner_value(&winners, &PropertyId::Color), "first");
    }

    #[test]
    fn order_insensitive_same_set_different_stream_order() {
        let base = vec![
            decl(PropertyId::Color, "c1", false, Origin::Author, (0, 1, 0), 1),
            decl(PropertyId::Color, "c2", false, Origin::Author, (0, 0, 1), 2),
            decl(PropertyId::Width, "w1", false, Origin::Author, (0, 0, 1), 3),
            decl(PropertyId::Width, "w2", true, Origin::Author, (0, 0, 0), 4),
            decl(PropertyId::Display, "d1", false, Origin::UserAgent, (0, 0, 0), 5),
        ];
        let expected = winner_set(&winning_declarations(base.clone()));
        // Reversed stream order (orders stay attached to their
        // declarations — only the STREAM order changes).
        let mut reversed = base.clone();
        reversed.reverse();
        assert_eq!(winner_set(&winning_declarations(reversed)), expected);
        // Rotated stream order.
        let mut rotated = base.clone();
        rotated.rotate_left(2);
        assert_eq!(winner_set(&winning_declarations(rotated)), expected);
    }

    #[test]
    fn customs_dedup_by_name_and_keep_distinct_names() {
        let decls = vec![
            decl(PropertyId::Custom("--x".into()), "red", false, Origin::Author, (0, 1, 0), 1),
            decl(PropertyId::Custom("--x".into()), "blue", false, Origin::Author, (0, 0, 1), 2),
            decl(PropertyId::Custom("--y".into()), "green", false, Origin::Author, (0, 0, 1), 3),
        ];
        let winners = winning_declarations(decls);
        assert_eq!(winners.len(), 2);
        assert_eq!(
            winner_value(&winners, &PropertyId::Custom("--x".into())),
            "red"
        );
        assert_eq!(
            winner_value(&winners, &PropertyId::Custom("--y".into())),
            "green"
        );
    }

    #[test]
    fn unknown_passthrough_no_panic_no_collision() {
        // Unknown properties are not dropped and never land in
        // a known property's slot.
        let decls = vec![
            decl(PropertyId::Unknown("foo".into()), "a", false, Origin::Author, (0, 0, 1), 1),
            decl(PropertyId::Unknown("foo".into()), "b", false, Origin::Author, (0, 1, 0), 2),
            decl(PropertyId::Unknown("bar".into()), "c", false, Origin::Author, (0, 0, 1), 3),
            decl(PropertyId::Color, "red", false, Origin::Author, (0, 0, 1), 4),
        ];
        let winners = winning_declarations(decls);
        assert_eq!(winners.len(), 3);
        assert_eq!(
            winner_value(&winners, &PropertyId::Unknown("foo".into())),
            "b"
        );
        assert_eq!(
            winner_value(&winners, &PropertyId::Unknown("bar".into())),
            "c"
        );
        assert_eq!(winner_value(&winners, &PropertyId::Color), "red");
    }

    #[test]
    fn slot_covers_all_known_properties() {
        // Every known variant has a slot in range, and no two
        // known variants share one; Custom/Unknown have none.
        let all = [
            PropertyId::Display,
            PropertyId::Color,
            PropertyId::BackgroundColor,
            PropertyId::Background,
            PropertyId::FontFamily,
            PropertyId::FontSize,
            PropertyId::FontWeight,
            PropertyId::FontStyle,
            PropertyId::LineHeight,
            PropertyId::TextAlign,
            PropertyId::Width,
            PropertyId::Height,
            PropertyId::MarginTop,
            PropertyId::MarginRight,
            PropertyId::MarginBottom,
            PropertyId::MarginLeft,
            PropertyId::PaddingTop,
            PropertyId::PaddingRight,
            PropertyId::PaddingBottom,
            PropertyId::PaddingLeft,
            PropertyId::BorderWidth,
            PropertyId::BorderStyle,
            PropertyId::BorderColor,
            PropertyId::Opacity,
            PropertyId::Visibility,
            PropertyId::WhiteSpace,
            PropertyId::Position,
            PropertyId::Top,
            PropertyId::Right,
            PropertyId::Bottom,
            PropertyId::Left,
            PropertyId::Overflow,
            PropertyId::OverflowX,
            PropertyId::OverflowY,
            PropertyId::BoxSizing,
            PropertyId::MinWidth,
            PropertyId::MaxWidth,
            PropertyId::MinHeight,
            PropertyId::MaxHeight,
            PropertyId::FlexDirection,
            PropertyId::FlexWrap,
            PropertyId::JustifyContent,
            PropertyId::AlignItems,
            PropertyId::AlignContent,
            PropertyId::AlignSelf,
            PropertyId::FlexGrow,
            PropertyId::FlexShrink,
            PropertyId::FlexBasis,
            PropertyId::Order,
            PropertyId::Flex,
            PropertyId::FlexFlow,
            PropertyId::Gap,
            PropertyId::RowGap,
            PropertyId::ColumnGap,
            PropertyId::ZIndex,
            PropertyId::VerticalAlign,
            PropertyId::GridTemplateColumns,
            PropertyId::GridTemplateRows,
            PropertyId::GridAutoColumns,
            PropertyId::GridAutoRows,
            PropertyId::GridAutoFlow,
            PropertyId::GridColumn,
            PropertyId::GridRow,
            PropertyId::GridColumnStart,
            PropertyId::GridColumnEnd,
            PropertyId::GridRowStart,
            PropertyId::GridRowEnd,
            PropertyId::JustifyItems,
            PropertyId::JustifySelf,
            PropertyId::BackgroundImage,
            PropertyId::BorderRadius,
            PropertyId::BorderTopLeftRadius,
            PropertyId::BorderTopRightRadius,
            PropertyId::BorderBottomRightRadius,
            PropertyId::BorderBottomLeftRadius,
            PropertyId::BoxShadow,
            PropertyId::TextShadow,
            PropertyId::Transform,
            PropertyId::TransformOrigin,
            PropertyId::ContainerType,
            PropertyId::ContainerName,
            PropertyId::AnimationName,
            PropertyId::AnimationDuration,
            PropertyId::AnimationTimingFunction,
            PropertyId::AnimationDelay,
            PropertyId::AnimationIterationCount,
            PropertyId::AnimationDirection,
            PropertyId::AnimationFillMode,
            PropertyId::AnimationPlayState,
            PropertyId::TransitionProperty,
            PropertyId::TransitionDuration,
            PropertyId::TransitionTimingFunction,
            PropertyId::TransitionDelay,
            PropertyId::AnchorName,
            PropertyId::PositionAnchor,
            PropertyId::PositionArea,
        ];
        assert_eq!(all.len(), PropertyId::KNOWN_SLOT_COUNT);
        let mut seen = [false; PropertyId::KNOWN_SLOT_COUNT];
        for p in &all {
            let s = p.slot().expect("known property must have a slot");
            assert!(!seen[s], "slot collision at {s}");
            seen[s] = true;
        }
        assert!(PropertyId::Custom("--x".into()).slot().is_none());
        assert!(PropertyId::Unknown("x".into()).slot().is_none());
    }
}
