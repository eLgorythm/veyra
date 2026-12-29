//! Measurement harness for the `values` maps (M69 audit).
//!
//! Pure, no I/O, no mutation: `StyleMap::audit()` walks a finished
//! `StyleMap` and returns `StyleStats`. It works on ANY `StyleMap`
//! (hand-built fixtures, `StyleEngine::compute` output, the live
//! engine's map via `Engine::computed_styles`), so the same code
//! measures fixtures and live loads.
//!
//! What is measured, and the rules (see `docs/VALUES_MAPS_AUDIT.md`
//! §1.1 for the full statement):
//! - `values_entries`: sum of `values.len()` over elements. Every
//!   element built by `build_style` (M74 Phase B) carries exactly the 72
//!   `all_props` entries, so this must equal
//!   `styled_elements * 72` on a real map.
//! - `customs_entries`: sum of `len()` over DISTINCT
//!   `custom_properties` maps, distinct by `Rc` pointer identity.
//!   (The M47 CoW already shares the `Rc`; counting distinct maps
//!   is what makes the 1,781,116 → 8,344 comparison meaningful.
//!   `customs_entries_unshared` is the per-element sum — what the
//!   count would be without sharing.)
//! - `distinct_styles`: number of DISTINCT style identities, where
//!   an identity is a deterministic (FxHash, zero-seeded) hash of a
//!   style's FULL contents — all `values` entries (sorted by
//!   `PropertyId` declaration order; M70 changed this from the M69
//!   debug-name sort, grouping-identical) + the `custom_properties` contents
//!   (sorted by name). Two elements share an identity iff their
//!   computed styles are byte-identical. Customs join the key, so
//!   sharing one `Rc<ComputedStyle>` per identity would require
//!   the customs to match too. Identities are counted by CONTENT,
//!   never by `Rc` pointer identity, or the sharing ceiling would
//!   be understated.
//! - `heap_values` / `heap_bytes`: `CssValue`s holding heap
//!   payloads (`Keyword`/`Url`/`Str`/`Var` strings, `Function`
//!   name + args, `List` items, `Length` with `Other(String)`),
//!   counted over a FULL walk (not a sample), with bytes = sum of
//!   `String`/`Vec` capacities.
//! - Per-property distribution: for each property, how many
//!   elements carry the initial value, an inherited value equal
//!   to the parent's, vs a distinct authored/winning value.
//!   (Classification order: initial first, then
//!   inherited-equal, else distinct. Absent entries — impossible
//!   on a real map — are counted separately as `absent`.)
//! - `values_bytes_accounting`: see `StyleStats::accounting_formula`
//!   in the eval doc §2.3; the struct carries every term so the
//!   arithmetic is reproducible from `report()` alone.
//!
//! This module changes NO engine behavior: it only reads finished
//! maps. No new dependency (`FxHasher` is the crate's own).

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use veyra_css::{CssValue, LengthUnit};
use veyra_dom::NodeRef;

use crate::computed::{style_identity, ComputedStyle, StyleMap};
use crate::properties::PropertyId;

/// The 72 properties `build_style` inserts for every element,
/// in the same order as the `all_props` loop in `computed.rs`.
/// Duplicated here because the loop's array is a private local;
/// `all_props_matches_compute` (test) guards drift by asserting
/// every style in a computed map has exactly this key set.
pub const ALL_PROPS: [PropertyId; 72] = [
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
    PropertyId::RowGap,
    PropertyId::ColumnGap,
    PropertyId::ZIndex,
    PropertyId::VerticalAlign,
    PropertyId::GridTemplateColumns,
    PropertyId::GridTemplateRows,
    PropertyId::GridAutoColumns,
    PropertyId::GridAutoRows,
    PropertyId::GridAutoFlow,
    PropertyId::GridColumnStart,
    PropertyId::GridColumnEnd,
    PropertyId::GridRowStart,
    PropertyId::GridRowEnd,
    PropertyId::JustifyItems,
    PropertyId::JustifySelf,
    PropertyId::BackgroundImage,
    PropertyId::BorderTopLeftRadius,
    PropertyId::BorderTopRightRadius,
    PropertyId::BorderBottomRightRadius,
    PropertyId::BorderBottomLeftRadius,
    PropertyId::BoxShadow,
    PropertyId::TextShadow,
    PropertyId::Transform,
    PropertyId::TransformOrigin,
];

/// CSS name for a property (`font-size`, `margin-top`, …).
/// `css_name_round_trips` (test) asserts
/// `PropertyId::from_name(&css_name(p)) == p` for every named
/// variant, so a typo here fails loudly instead of silently
/// mislabeling the §2.5 table.
pub fn css_name(prop: &PropertyId) -> String {
    match prop {
        PropertyId::Display => "display".to_string(),
        PropertyId::Color => "color".to_string(),
        PropertyId::BackgroundColor => "background-color".to_string(),
        PropertyId::Background => "background".to_string(),
        PropertyId::FontFamily => "font-family".to_string(),
        PropertyId::FontSize => "font-size".to_string(),
        PropertyId::FontWeight => "font-weight".to_string(),
        PropertyId::FontStyle => "font-style".to_string(),
        PropertyId::LineHeight => "line-height".to_string(),
        PropertyId::TextAlign => "text-align".to_string(),
        PropertyId::Width => "width".to_string(),
        PropertyId::Height => "height".to_string(),
        PropertyId::MarginTop => "margin-top".to_string(),
        PropertyId::MarginRight => "margin-right".to_string(),
        PropertyId::MarginBottom => "margin-bottom".to_string(),
        PropertyId::MarginLeft => "margin-left".to_string(),
        PropertyId::PaddingTop => "padding-top".to_string(),
        PropertyId::PaddingRight => "padding-right".to_string(),
        PropertyId::PaddingBottom => "padding-bottom".to_string(),
        PropertyId::PaddingLeft => "padding-left".to_string(),
        PropertyId::BorderWidth => "border-width".to_string(),
        PropertyId::BorderStyle => "border-style".to_string(),
        PropertyId::BorderColor => "border-color".to_string(),
        PropertyId::Opacity => "opacity".to_string(),
        PropertyId::Visibility => "visibility".to_string(),
        PropertyId::WhiteSpace => "white-space".to_string(),
        PropertyId::Position => "position".to_string(),
        PropertyId::Top => "top".to_string(),
        PropertyId::Right => "right".to_string(),
        PropertyId::Bottom => "bottom".to_string(),
        PropertyId::Left => "left".to_string(),
        PropertyId::Overflow => "overflow".to_string(),
        PropertyId::OverflowX => "overflow-x".to_string(),
        PropertyId::OverflowY => "overflow-y".to_string(),
        PropertyId::BoxSizing => "box-sizing".to_string(),
        PropertyId::MinWidth => "min-width".to_string(),
        PropertyId::MaxWidth => "max-width".to_string(),
        PropertyId::MinHeight => "min-height".to_string(),
        PropertyId::MaxHeight => "max-height".to_string(),
        PropertyId::FlexDirection => "flex-direction".to_string(),
        PropertyId::FlexWrap => "flex-wrap".to_string(),
        PropertyId::JustifyContent => "justify-content".to_string(),
        PropertyId::AlignItems => "align-items".to_string(),
        PropertyId::AlignContent => "align-content".to_string(),
        PropertyId::AlignSelf => "align-self".to_string(),
        PropertyId::FlexGrow => "flex-grow".to_string(),
        PropertyId::FlexShrink => "flex-shrink".to_string(),
        PropertyId::FlexBasis => "flex-basis".to_string(),
        PropertyId::Order => "order".to_string(),
        PropertyId::Flex => "flex".to_string(),
        PropertyId::FlexFlow => "flex-flow".to_string(),
        PropertyId::Gap => "gap".to_string(),
        PropertyId::RowGap => "row-gap".to_string(),
        PropertyId::ColumnGap => "column-gap".to_string(),
        PropertyId::ZIndex => "z-index".to_string(),
        PropertyId::VerticalAlign => "vertical-align".to_string(),
        PropertyId::GridTemplateColumns => "grid-template-columns".to_string(),
        PropertyId::GridTemplateRows => "grid-template-rows".to_string(),
        PropertyId::GridAutoColumns => "grid-auto-columns".to_string(),
        PropertyId::GridAutoRows => "grid-auto-rows".to_string(),
        PropertyId::GridAutoFlow => "grid-auto-flow".to_string(),
        PropertyId::GridColumn => "grid-column".to_string(),
        PropertyId::GridRow => "grid-row".to_string(),
        PropertyId::GridColumnStart => "grid-column-start".to_string(),
        PropertyId::GridColumnEnd => "grid-column-end".to_string(),
        PropertyId::GridRowStart => "grid-row-start".to_string(),
        PropertyId::GridRowEnd => "grid-row-end".to_string(),
        PropertyId::JustifyItems => "justify-items".to_string(),
        PropertyId::JustifySelf => "justify-self".to_string(),
        PropertyId::BackgroundImage => "background-image".to_string(),
        PropertyId::BorderRadius => "border-radius".to_string(),
        PropertyId::BorderTopLeftRadius => "border-top-left-radius".to_string(),
        PropertyId::BorderTopRightRadius => "border-top-right-radius".to_string(),
        PropertyId::BorderBottomRightRadius => "border-bottom-right-radius".to_string(),
        PropertyId::BorderBottomLeftRadius => "border-bottom-left-radius".to_string(),
        PropertyId::BoxShadow => "box-shadow".to_string(),
        PropertyId::TextShadow => "text-shadow".to_string(),
        PropertyId::Transform => "transform".to_string(),
        PropertyId::TransformOrigin => "transform-origin".to_string(),
        PropertyId::ContainerType => "container-type".to_string(),
        PropertyId::ContainerName => "container-name".to_string(),
        PropertyId::AnimationName => "animation-name".to_string(),
        PropertyId::AnimationDuration => "animation-duration".to_string(),
        PropertyId::AnimationTimingFunction => "animation-timing-function".to_string(),
        PropertyId::AnimationDelay => "animation-delay".to_string(),
        PropertyId::AnimationIterationCount => "animation-iteration-count".to_string(),
        PropertyId::AnimationDirection => "animation-direction".to_string(),
        PropertyId::AnimationFillMode => "animation-fill-mode".to_string(),
        PropertyId::AnimationPlayState => "animation-play-state".to_string(),
        PropertyId::TransitionProperty => "transition-property".to_string(),
        PropertyId::TransitionDuration => "transition-duration".to_string(),
        PropertyId::TransitionTimingFunction => "transition-timing-function".to_string(),
        PropertyId::TransitionDelay => "transition-delay".to_string(),
        PropertyId::AnchorName => "anchor-name".to_string(),
        PropertyId::PositionAnchor => "position-anchor".to_string(),
        PropertyId::PositionArea => "position-area".to_string(),
        PropertyId::Custom(name) => name.clone(),
        PropertyId::Unknown(name) => name.clone(),
    }
}

/// One property's distribution over the audited map.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyStats {
    /// CSS name (`font-size`, …).
    pub name: String,
    /// Elements whose value equals `PropertyId::initial_value()`.
    pub initial: usize,
    /// Elements with an inherited property whose value equals
    /// the parent's value (and is not the initial value).
    pub inherited_equal: usize,
    /// Everything else: an authored/winning value distinct from
    /// both the initial value and the parent's value.
    pub distinct: usize,
    /// Elements whose map lacks the property entirely (0 on a
    /// real `compute_map` map; hand-built maps may differ).
    pub absent: usize,
}

/// The audit result for one finished `StyleMap`.
#[derive(Debug, Clone)]
pub struct StyleStats {
    /// Elements in the map.
    pub styled_elements: usize,
    /// Sum of `values.len()` over elements (must equal
    /// `styled_elements * 72` on a real map).
    pub values_entries: usize,
    /// Sum of `len()` over DISTINCT `custom_properties` maps
    /// (distinct by `Rc` pointer identity).
    pub customs_entries: usize,
    /// Sum of `custom_properties.len()` over elements (what the
    /// count would be without the M47 CoW sharing).
    pub customs_entries_unshared: usize,
    /// Number of distinct `custom_properties` maps.
    pub distinct_customs_maps: usize,
    /// Number of distinct style identities (content hash).
    pub distinct_styles: usize,
    /// Measured `HashMap::capacity()` over the live maps
    /// (min / max — equal on a real map).
    pub map_capacity_min: usize,
    pub map_capacity_max: usize,
    /// Hashbrown buckets per map, derived from the measured
    /// capacity: smallest power of two with `buckets * 7 / 8 >=
    /// capacity` (the 7/8 load factor).
    pub buckets_per_map: usize,
    /// Bytes per hashbrown slot: `size_of::<(PropertyId,
    /// CssValue)>()` + 1 control byte.
    pub slot_bytes: usize,
    /// Table allocation per map: `buckets_per_map * slot_bytes`.
    pub table_bytes_per_map: usize,
    /// `size_of::<ComputedStyle>()` (the `Rc` payload, inline
    /// part of the per-element `Rc` allocation).
    pub size_of_computed_style: usize,
    /// `CssValue`s holding heap payloads, over the `values`
    /// maps (full walk, not a sample).
    pub heap_values: usize,
    /// Sum of `String`/`Vec` capacities over the `values`
    /// maps (full walk).
    pub heap_bytes: u64,
    /// Sum of `String`/`Vec` capacities over the DISTINCT
    /// `custom_properties` maps.
    pub customs_heap_bytes: u64,
    /// Accounting total (see the eval doc §2.3 for the
    /// line-by-line arithmetic):
    /// `elements * (table_bytes_per_map + rc_alloc) +
    /// heap_bytes + entries_vec_bytes`, where `rc_alloc =
    /// size_of::<ComputedStyle>() + 16` (RcBox strong+weak
    /// counters) and `entries_vec_bytes = elements *
    /// size_of::<(NodeRef, Rc<ComputedStyle>)>()`. Allocator
    /// rounding (≤15 B per allocation) is ignored as negligible
    /// and stated as such.
    pub values_bytes_accounting: u64,
    /// Heap payloads summed over DISTINCT styles only (each
    /// distinct identity's representative counted once) — the
    /// stored heap after M70 sharing, vs `heap_bytes` (logical,
    /// per-element sum).
    pub stored_heap_values: usize,
    /// Stored heap bytes (distinct styles only).
    pub stored_heap_bytes: u64,
    /// Stored accounting total: `distinct_styles *
    /// (table_bytes_per_map + rc_alloc) + stored_heap_bytes +
    /// entries_vec_bytes`. The memory the maps actually occupy
    /// once identical styles share one `Rc` (M70), vs
    /// `values_bytes_accounting` (what unshared per-element maps
    /// would cost).
    pub stored_values_bytes_accounting: u64,
    /// One entry per property in `ALL_PROPS` order, plus any
    /// extra keys found (sorted by name) appended.
    pub per_property: Vec<PropertyStats>,
    /// Top-10 most-shared identities: (identity hash, element
    /// count), sorted by count desc, then hash asc.
    pub top_shared: Vec<(u64, usize)>,
}

impl StyleStats {
    /// Deterministic `key=value` report (one line per scalar,
    /// then the top-10 shared identities, then the per-property
    /// table). The live test prints this verbatim; the driver
    /// log is the measurement record.
    pub fn report(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("styled_elements={}\n", self.styled_elements));
        out.push_str(&format!("values_entries={}\n", self.values_entries));
        out.push_str(&format!("customs_entries={}\n", self.customs_entries));
        out.push_str(&format!(
            "customs_entries_unshared={}\n",
            self.customs_entries_unshared
        ));
        out.push_str(&format!(
            "distinct_customs_maps={}\n",
            self.distinct_customs_maps
        ));
        out.push_str(&format!("distinct_styles={}\n", self.distinct_styles));
        out.push_str(&format!("map_capacity_min={}\n", self.map_capacity_min));
        out.push_str(&format!("map_capacity_max={}\n", self.map_capacity_max));
        out.push_str(&format!("buckets_per_map={}\n", self.buckets_per_map));
        out.push_str(&format!("slot_bytes={}\n", self.slot_bytes));
        out.push_str(&format!(
            "table_bytes_per_map={}\n",
            self.table_bytes_per_map
        ));
        out.push_str(&format!(
            "size_of_computed_style={}\n",
            self.size_of_computed_style
        ));
        out.push_str(&format!("heap_values={}\n", self.heap_values));
        out.push_str(&format!("heap_bytes={}\n", self.heap_bytes));
        out.push_str(&format!(
            "customs_heap_bytes={}\n",
            self.customs_heap_bytes
        ));
        out.push_str(&format!(
            "values_bytes_accounting={}\n",
            self.values_bytes_accounting
        ));
        out.push_str(&format!(
            "stored_heap_values={}\n",
            self.stored_heap_values
        ));
        out.push_str(&format!(
            "stored_heap_bytes={}\n",
            self.stored_heap_bytes
        ));
        out.push_str(&format!(
            "stored_values_bytes_accounting={}\n",
            self.stored_values_bytes_accounting
        ));
        out.push_str("top_shared:\n");
        for (hash, count) in &self.top_shared {
            out.push_str(&format!("  {hash:016x} {count}\n"));
        }
        out.push_str("per_property:\n");
        for p in &self.per_property {
            out.push_str(&format!(
                "  {} initial={} inherited_equal={} distinct={} absent={}\n",
                p.name, p.initial, p.inherited_equal, p.distinct, p.absent
            ));
        }
        out
    }
}

/// Heap payload of one `CssValue`: (number of heap-allocating
/// values, sum of `String`/`Vec` capacities), recursing into
/// `Function`/`List`. Inline variants contribute (0, 0).
fn heap_of_value(v: &CssValue) -> (usize, u64) {
    match v {
        CssValue::Keyword(s) | CssValue::Url(s) | CssValue::Str(s) | CssValue::Var(s) => {
            (1, s.capacity() as u64)
        }
        CssValue::Length(_, LengthUnit::Other(s)) => (1, s.capacity() as u64),
        CssValue::Function(name, args) => {
            let mut count = 1;
            let mut bytes = name.capacity() as u64;
            for a in args {
                let (c, b) = heap_of_value(a);
                count += c;
                bytes += b;
            }
            (count, bytes)
        }
        CssValue::List(items) => {
            let mut count = 0;
            let mut bytes = 0u64;
            for it in items {
                let (c, b) = heap_of_value(it);
                count += c;
                bytes += b;
            }
            (count, bytes)
        }
        // M87: groups hold the same heap values as a List.
        CssValue::Group(items) => {
            let mut count = 0;
            let mut bytes = 0u64;
            for it in items {
                let (c, b) = heap_of_value(it);
                count += c;
                bytes += b;
            }
            (count, bytes)
        }
        _ => (0, 0),
    }
}

/// Classification of one (element, property) value for §2.5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Class {
    Initial,
    InheritedEqual,
    Distinct,
}

impl StyleMap {
    /// Audit this finished map. Pure: reads only, no I/O.
    pub fn audit(&self) -> StyleStats {
        let styled_elements = self.entries.len();
        let mut values_entries = 0usize;
        let mut customs_entries_unshared = 0usize;
        let mut heap_values = 0usize;
        let mut heap_bytes = 0u64;
        let mut map_capacity_min = usize::MAX;
        let mut map_capacity_max = 0usize;

        // Distinct customs maps by Rc pointer identity.
        let mut customs_seen: HashSet<usize> = HashSet::new();
        let mut customs_entries = 0usize;
        let mut customs_heap_bytes = 0u64;

        // Identity counts: hash -> element count.
        let mut identity_counts: HashMap<u64, usize> = HashMap::new();
        // One representative style per identity, for the stored
        // (post-sharing) heap: each distinct style's heap is
        // counted once, not once per element.
        let mut identity_rep: HashMap<u64, &ComputedStyle> = HashMap::new();

        // Parent lookup: node pointer -> style.
        let mut by_ptr: HashMap<usize, &ComputedStyle> = HashMap::new();
        for (node, style) in &self.entries {
            by_ptr.insert(Rc::as_ptr(node) as usize, style);
        }

        // Initial values, computed once (they allocate).
        let initial_map: HashMap<PropertyId, CssValue> = ALL_PROPS
            .iter()
            .map(|p| (p.clone(), p.initial_value()))
            .collect();

        // Classify one (element, property) value: initial first,
        // then inherited-equal, else distinct.
        let classify = |value: &CssValue,
                        prop: &PropertyId,
                        parent_style: Option<&ComputedStyle>|
         -> Class {
            if initial_map.get(prop).map(|init| init == value).unwrap_or(false) {
                return Class::Initial;
            }
            if prop.is_inherited() {
                let parent_same = parent_style
                    .and_then(|ps| ps.values.get(prop))
                    .map(|pv| pv.as_ref() == value)
                    .unwrap_or(false);
                if parent_same {
                    return Class::InheritedEqual;
                }
            }
            Class::Distinct
        };

        // Per-property accumulators, in ALL_PROPS order.
        let mut per_property: Vec<PropertyStats> = ALL_PROPS
            .iter()
            .map(|p| PropertyStats {
                name: css_name(p),
                initial: 0,
                inherited_equal: 0,
                distinct: 0,
                absent: 0,
            })
            .collect();
        let mut extra_props: HashMap<String, PropertyStats> = HashMap::new();

        for (node, style) in &self.entries {
            values_entries += style.values.len();
            customs_entries_unshared += style.custom_properties.len();
            let cap = style.values.capacity();
            map_capacity_min = map_capacity_min.min(cap);
            map_capacity_max = map_capacity_max.max(cap);
            for value in style.values.values() {
                let (c, b) = heap_of_value(value.as_ref());
                heap_values += c;
                heap_bytes += b;
            }
            let customs_ptr = Rc::as_ptr(&style.custom_properties) as usize;
            if customs_seen.insert(customs_ptr) {
                customs_entries += style.custom_properties.len();
                for value in style.custom_properties.values() {
                    let (_, b) = heap_of_value(value);
                    customs_heap_bytes += b;
                }
            }
            let identity = style_identity(style);
            *identity_counts.entry(identity).or_insert(0) += 1;
            identity_rep.entry(identity).or_insert(style);

            // Per-property classification.
            let parent_style = veyra_dom::parent_node(node).and_then(|p| {
                by_ptr.get(&(Rc::as_ptr(&p) as usize)).copied()
            });
            // Union of this element's keys, in ALL_PROPS order
            // first, extras appended.
            for (idx, prop) in ALL_PROPS.iter().enumerate() {
                let slot = &mut per_property[idx];
                match style.values.get(prop) {
                    None => slot.absent += 1,
                    Some(value) => match classify(value.as_ref(), prop, parent_style) {
                        Class::Initial => slot.initial += 1,
                        Class::InheritedEqual => slot.inherited_equal += 1,
                        Class::Distinct => slot.distinct += 1,
                    },
                }
            }
            for (prop, value) in style.values.iter() {
                if ALL_PROPS.contains(prop) {
                    continue;
                }
                let slot = extra_props.entry(css_name(prop)).or_insert_with(|| {
                    PropertyStats {
                        name: css_name(prop),
                        initial: 0,
                        inherited_equal: 0,
                        distinct: 0,
                        absent: 0,
                    }
                });
                match classify(value.as_ref(), prop, parent_style) {
                    Class::Initial => slot.initial += 1,
                    Class::InheritedEqual => slot.inherited_equal += 1,
                    Class::Distinct => slot.distinct += 1,
                }
            }
        }
        if styled_elements == 0 {
            map_capacity_min = 0;
        }
        let mut extra: Vec<PropertyStats> = extra_props.into_values().collect();
        extra.sort_by(|a, b| a.name.cmp(&b.name));
        per_property.extend(extra);

        let distinct_styles = identity_counts.len();
        let mut top_shared: Vec<(u64, usize)> = identity_counts.into_iter().collect();
        top_shared.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        top_shared.truncate(10);

        // Table accounting: buckets derived from the measured
        // capacity (smallest power of two with buckets*7/8 >=
        // capacity); slot = pair + 1 control byte.
        let capacity = map_capacity_max;
        let mut buckets = 4usize;
        while buckets * 7 / 8 < capacity {
            buckets *= 2;
        }
        if styled_elements == 0 {
            buckets = 0;
        }
        let slot_bytes = std::mem::size_of::<(PropertyId, CssValue)>() + 1;
        let table_bytes_per_map = buckets * slot_bytes;
        let size_of_computed_style = std::mem::size_of::<ComputedStyle>();
        // RcBox: strong + weak counters (16 B) + the payload.
        let rc_alloc = size_of_computed_style + 16;
        let entries_vec_bytes =
            styled_elements * std::mem::size_of::<(NodeRef, Rc<ComputedStyle>)>();
        let values_bytes_accounting = (styled_elements as u64)
            * ((table_bytes_per_map + rc_alloc) as u64)
            + heap_bytes
            + (entries_vec_bytes as u64);
        // Stored (post-sharing) accounting: one table + Rc box
        // per DISTINCT style, heap counted once per distinct
        // identity's representative, same entries vec.
        //
        // M92 (c): values are `Rc<CssValue>` shared across
        // styles (initial values via the per-pass cache,
        // inherited values via `Rc::clone` of the parent's), so
        // the stored heap is counted once per distinct `Rc`
        // allocation — the same pointer-dedup the customs maps
        // already use (`customs_seen`) — instead of once per
        // distinct style that references it. Without this the
        // stored accounting would count one shared `"inline"`
        // string once per distinct style that holds it, even
        // though it exists once in memory. The per-entry
        // `heap_values` / `heap_bytes` above stay LOGICAL
        // (per occurrence), as documented.
        let mut stored_heap_values = 0usize;
        let mut stored_heap_bytes = 0u64;
        let mut seen_values: HashSet<usize> = HashSet::new();
        for rep in identity_rep.values() {
            for value in rep.values.values() {
                if !seen_values.insert(Rc::as_ptr(value) as usize) {
                    continue;
                }
                let (c, b) = heap_of_value(value.as_ref());
                stored_heap_values += c;
                stored_heap_bytes += b;
            }
        }
        let stored_values_bytes_accounting = (distinct_styles as u64)
            * ((table_bytes_per_map + rc_alloc) as u64)
            + stored_heap_bytes
            + (entries_vec_bytes as u64);

        StyleStats {
            styled_elements,
            values_entries,
            customs_entries,
            customs_entries_unshared,
            distinct_customs_maps: customs_seen.len(),
            distinct_styles,
            map_capacity_min,
            map_capacity_max,
            buckets_per_map: buckets,
            slot_bytes,
            table_bytes_per_map,
            size_of_computed_style,
            heap_values,
            heap_bytes,
            customs_heap_bytes,
            values_bytes_accounting,
            stored_heap_values,
            stored_heap_bytes,
            stored_values_bytes_accounting,
            per_property,
            top_shared,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::computed::{collect_author_stylesheets, StyleEngine};
    use crate::fxhash::fx_map_with_capacity;
    use veyra_css::{Color, CssValue, LengthUnit, Stylesheet};

    fn doc_from(html: &str) -> veyra_dom::Document {
        veyra_html::parse_document(html).document
    }

    /// A `StyleEngine` with the document's own `<style>` sheets added.
    /// `StyleEngine::new()` carries the UA sheet only — a test that
    /// wants authored values must add the author sheets explicitly
    /// (the engine does this at load time via `collect_author_stylesheets`).
    fn engine_with_author_sheets(doc: &veyra_dom::Document) -> StyleEngine {
        let mut engine = StyleEngine::new();
        let (sheets, _) = collect_author_stylesheets(doc);
        for sheet in sheets {
            engine.add_author_stylesheet(sheet);
        }
        engine
    }

    fn style_with(entries: Vec<(PropertyId, CssValue)>) -> ComputedStyle {
        let mut values = fx_map_with_capacity(80);
        for (p, v) in entries {
            values.insert(p, Rc::new(v));
        }
        ComputedStyle {
            values,
            custom_properties: Rc::new(HashMap::new()),
        }
    }

    fn map_of(styles: Vec<(NodeRef, ComputedStyle)>) -> StyleMap {
        StyleMap {
            entries: styles
                .into_iter()
                .map(|(n, s)| (n, Rc::new(s)))
                .collect(),
        }
    }

    #[test]
    fn empty_map_audits_to_zeros() {
        let stats = StyleMap::default().audit();
        assert_eq!(stats.styled_elements, 0);
        assert_eq!(stats.values_entries, 0);
        assert_eq!(stats.customs_entries, 0);
        assert_eq!(stats.customs_entries_unshared, 0);
        assert_eq!(stats.distinct_customs_maps, 0);
        assert_eq!(stats.distinct_styles, 0);
        assert_eq!(stats.heap_values, 0);
        assert_eq!(stats.heap_bytes, 0);
        assert_eq!(stats.values_bytes_accounting, 0);
        assert_eq!(stats.stored_heap_values, 0);
        assert_eq!(stats.stored_heap_bytes, 0);
        assert_eq!(stats.stored_values_bytes_accounting, 0);
        assert_eq!(stats.per_property.len(), 72);
        assert!(stats.per_property.iter().all(|p| p.initial == 0
            && p.inherited_equal == 0
            && p.distinct == 0
            && p.absent == 0));
        assert!(stats.top_shared.is_empty());
    }

    #[test]
    fn identical_elements_share_one_identity() {
        let doc = doc_from("<div>a</div><div>b</div>");
        let divs = doc.get_elements_by_tag_name("div");
        let s1 = style_with(vec![
            (PropertyId::Display, CssValue::Keyword("block".to_string())),
            (PropertyId::Color, CssValue::Color(Color::rgb(0, 0, 0))),
        ]);
        let s2 = style_with(vec![
            (PropertyId::Display, CssValue::Keyword("block".to_string())),
            (PropertyId::Color, CssValue::Color(Color::rgb(0, 0, 0))),
        ]);
        let stats = map_of(vec![(divs[0].clone(), s1), (divs[1].clone(), s2)]).audit();
        assert_eq!(stats.styled_elements, 2);
        assert_eq!(stats.values_entries, 4);
        assert_eq!(stats.distinct_styles, 1);
        assert_eq!(stats.top_shared, vec![(stats.top_shared[0].0, 2)]);
    }

    #[test]
    fn differing_elements_are_distinct() {
        let doc = doc_from("<div>a</div><div>b</div>");
        let divs = doc.get_elements_by_tag_name("div");
        let s1 = style_with(vec![(
            PropertyId::Display,
            CssValue::Keyword("block".to_string()),
        )]);
        let s2 = style_with(vec![(
            PropertyId::Display,
            CssValue::Keyword("inline".to_string()),
        )]);
        let stats = map_of(vec![(divs[0].clone(), s1), (divs[1].clone(), s2)]).audit();
        assert_eq!(stats.distinct_styles, 2);
    }

    #[test]
    fn custom_properties_join_the_identity() {
        let doc = doc_from("<div>a</div><div>b</div>");
        let divs = doc.get_elements_by_tag_name("div");
        let base = vec![(
            PropertyId::Display,
            CssValue::Keyword("block".to_string()),
        )];
        let mut with_red = style_with(base.clone());
        with_red.custom_properties = Rc::new(HashMap::from([(
            "--c".to_string(),
            CssValue::Keyword("red".to_string()),
        )]));
        let mut with_red_too = style_with(base.clone());
        with_red_too.custom_properties = Rc::clone(&with_red.custom_properties);
        let mut with_blue = style_with(base);
        with_blue.custom_properties = Rc::new(HashMap::from([(
            "--c".to_string(),
            CssValue::Keyword("blue".to_string()),
        )]));
        // Same values + same customs (shared Rc) -> one identity.
        let stats = map_of(vec![
            (divs[0].clone(), with_red.clone()),
            (divs[1].clone(), with_red_too),
        ])
        .audit();
        assert_eq!(stats.distinct_styles, 1);
        // Same values + different customs -> distinct.
        let stats = map_of(vec![
            (divs[0].clone(), with_red),
            (divs[1].clone(), with_blue),
        ])
        .audit();
        assert_eq!(stats.distinct_styles, 2);
    }

    #[test]
    fn customs_entries_count_distinct_maps() {
        let doc = doc_from("<div>a</div><div>b</div><div>c</div>");
        let divs = doc.get_elements_by_tag_name("div");
        let shared: Rc<HashMap<String, CssValue>> = Rc::new(HashMap::from([
            ("--a".to_string(), CssValue::Keyword("x".to_string())),
            ("--b".to_string(), CssValue::Number(1.0)),
        ]));
        let mut s1 = style_with(vec![]);
        s1.custom_properties = Rc::clone(&shared);
        let mut s2 = style_with(vec![]);
        s2.custom_properties = Rc::clone(&shared);
        let mut s3 = style_with(vec![]);
        s3.custom_properties = Rc::new(HashMap::from([(
            "--a".to_string(),
            CssValue::Keyword("y".to_string()),
        )]));
        let stats = map_of(vec![
            (divs[0].clone(), s1),
            (divs[1].clone(), s2),
            (divs[2].clone(), s3),
        ])
        .audit();
        // Distinct maps: {--a, --b} + {--a} = 3 entries; the
        // per-element sum counts the shared map twice: 2+2+1.
        assert_eq!(stats.distinct_customs_maps, 2);
        assert_eq!(stats.customs_entries, 3);
        assert_eq!(stats.customs_entries_unshared, 5);
    }

    #[test]
    fn heap_values_counted() {
        let doc = doc_from("<div>a</div>");
        let divs = doc.get_elements_by_tag_name("div");
        let s = style_with(vec![
            (PropertyId::Display, CssValue::Keyword("block".to_string())),
            (PropertyId::FontSize, CssValue::Length(16.0, LengthUnit::Px)),
            (
                PropertyId::FontFamily,
                CssValue::List(vec![CssValue::Keyword("sans-serif".to_string())]),
            ),
            (
                PropertyId::BackgroundImage,
                CssValue::Function(
                    "linear-gradient".to_string(),
                    vec![
                        CssValue::Keyword("red".to_string()),
                        CssValue::Keyword("blue".to_string()),
                    ],
                ),
            ),
            (
                PropertyId::Width,
                CssValue::Length(10.0, LengthUnit::Other("q".to_string())),
            ),
            (PropertyId::Opacity, CssValue::Number(1.0)),
            (PropertyId::Color, CssValue::Color(Color::rgb(0, 0, 0))),
        ]);
        let stats = map_of(vec![(divs[0].clone(), s)]).audit();
        // Heap: Keyword "block" (1), List>Keyword "sans-serif" (1),
        // Function name + 2 Keyword args (3), Length Other "q" (1).
        // Inline: Length Px, Number, Color.
        assert_eq!(stats.heap_values, 6);
        assert!(stats.heap_bytes > 0);
    }

    #[test]
    fn per_property_classification() {
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(
            "body { color: red; font-size: 20px; margin: 5px; }",
        ));
        let doc = doc_from("<body><p>hi</p></body>");
        let map = engine.compute(&doc);
        let stats = map.audit();
        let get = |name: &str| {
            stats
                .per_property
                .iter()
                .find(|p| p.name == name)
                .unwrap()
                .clone()
        };
        // Elements: html, head, body, p (4 styled).
        assert_eq!(stats.styled_elements, 4);
        assert_eq!(stats.values_entries, 4 * 72);
        // color is inherited: html/head/body/p — body wins red,
        // p inherits red (inherited_equal), html/head initial black.
        let color = get("color");
        assert_eq!(color.initial, 2, "color: {color:?}");
        assert_eq!(color.inherited_equal, 1, "color: {color:?}");
        assert_eq!(color.distinct, 1, "color: {color:?}");
        // display is never inherited and never equal to initial
        // on all four (html/body/p block, head none) -> distinct 4.
        let display = get("display");
        assert_eq!(display.distinct, 4, "display: {display:?}");
        assert_eq!(display.initial, 0, "display: {display:?}");
        // font-size: body wins 20px (distinct), p inherits 20px,
        // html/head initial 16px.
        let size = get("font-size");
        assert_eq!(size.initial, 2, "font-size: {size:?}");
        assert_eq!(size.inherited_equal, 1, "font-size: {size:?}");
        assert_eq!(size.distinct, 1, "font-size: {size:?}");
        // margin-top is not inherited: body wins 5px (distinct),
        // the rest initial 0px — except p, whose UA margin is
        // 16px (distinct, not initial).
        let mt = get("margin-top");
        assert_eq!(mt.initial, 2, "margin-top: {mt:?}");
        assert_eq!(mt.distinct, 2, "margin-top: {mt:?}");
    }

    #[test]
    fn all_props_matches_compute() {
        // Guards drift between audit.rs ALL_PROPS and the
        // build_style all_props loop: every style in a
        // computed map must have exactly this key set.
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(
            "div { color: red; --x: 1; } p { margin: 3px; }",
        ));
        let doc = doc_from("<div><p>x</p><span>y</span></div>");
        let map = engine.compute(&doc);
        let expected: HashSet<&PropertyId> = ALL_PROPS.iter().collect();
        for (_, style) in &map.entries {
            let keys: HashSet<&PropertyId> = style.values.keys().collect();
            assert_eq!(keys, expected);
            assert_eq!(style.values.len(), 72);
            assert_eq!(style.values.capacity(), 112);
        }
        let stats = map.audit();
        assert_eq!(stats.values_entries, stats.styled_elements * 72);
        assert_eq!(stats.map_capacity_min, 112);
        assert_eq!(stats.map_capacity_max, 112);
        assert_eq!(stats.buckets_per_map, 128);
    }

    #[test]
    fn capacity_probe() {
        // with_capacity(80) — the pre-size build_style uses.
        let m = fx_map_with_capacity::<PropertyId, CssValue>(80);
        assert_eq!(m.capacity(), 112);
        let mut m = m;
        for i in 0..72 {
            m.insert(ALL_PROPS[i].clone(), CssValue::Number(i as f64));
        }
        assert_eq!(m.len(), 72);
        assert_eq!(m.capacity(), 112, "72 entries must not grow the table");
        m.insert(PropertyId::Custom("--probe".to_string()), CssValue::Number(0.0));
        // 73rd entry still fits (capacity 112).
        assert_eq!(m.capacity(), 112);
        // Fill past 112 -> the table grows.
        for i in 0..60 {
            m.insert(
                PropertyId::Unknown(format!("u{i}")),
                CssValue::Number(i as f64),
            );
        }
        assert!(m.capacity() > 112);
    }

    #[test]
    fn size_of_probe() {
        // Recorded in the eval doc §2.2 (not asserted exactly:
        // layout is compiler-version dependent, but the audit's
        // accounting must use the measured numbers).
        println!("M69-SIZES size_of_CssValue={}", std::mem::size_of::<CssValue>());
        println!("M69-SIZES size_of_PropertyId={}", std::mem::size_of::<PropertyId>());
        println!(
            "M69-SIZES size_of_pair={}",
            std::mem::size_of::<(PropertyId, CssValue)>()
        );
        println!(
            "M69-SIZES size_of_ComputedStyle={}",
            std::mem::size_of::<ComputedStyle>()
        );
        println!(
            "M69-SIZES size_of_FxHashMap={}",
            std::mem::size_of::<crate::fxhash::FxHashMap<PropertyId, CssValue>>()
        );
        println!("M69-SIZES size_of_Color={}", std::mem::size_of::<Color>());
        println!(
            "M69-SIZES size_of_LengthUnit={}",
            std::mem::size_of::<LengthUnit>()
        );
        println!(
            "M69-SIZES size_of_StyleMapEntry={}",
            std::mem::size_of::<(NodeRef, Rc<ComputedStyle>)>()
        );
        assert_eq!(std::mem::size_of::<CssValue>() % 8, 0);
        assert_eq!(std::mem::size_of::<PropertyId>() % 8, 0);
        assert_eq!(std::mem::size_of::<ComputedStyle>() % 8, 0);
    }

    #[test]
    fn css_name_round_trips() {
        for prop in ALL_PROPS.iter() {
            assert_eq!(&PropertyId::from_name(&css_name(prop)), prop);
        }
        assert_eq!(css_name(&PropertyId::Custom("--x".to_string())), "--x");
    }

    #[test]
    fn audit_is_pure_and_deterministic() {
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(
            "div { color: red; } p { color: blue; } span { color: red; }",
        ));
        let doc = doc_from("<div><p>x</p><span>y</span></div><div>z</div>");
        let map = engine.compute(&doc);
        let a = map.audit();
        let b = map.audit();
        assert_eq!(a.report(), b.report());
        // Elements: html, head, body, div, p, span, div = 7.
        // The two divs match `div { color: red; }` identically,
        // so they share one identity: 7 - 1 = 6 distinct.
        assert_eq!(a.distinct_styles, 6);
    }

    /// M70: two identically-styled elements share one `Rc` in
    /// the map produced by `compute_map`.
    #[test]
    fn shared_styles_share_one_rc() {
        let doc = doc_from("<div>a</div><div>b</div>");
        let mut engine = StyleEngine::new();
        let map = engine.compute(&doc);
        let divs = doc.get_elements_by_tag_name("div");
        let s0 = map.get_rc(&divs[0]).expect("div 0 styled");
        let s1 = map.get_rc(&divs[1]).expect("div 1 styled");
        assert!(
            Rc::ptr_eq(&s0, &s1),
            "identically-styled divs must share one Rc"
        );
        assert_eq!(
            crate::computed::style_identity(&s0),
            crate::computed::style_identity(&s1)
        );
        let stats = map.audit();
        assert!(stats.distinct_styles < stats.styled_elements);
    }

    /// M70: two elements differing in exactly one property value
    /// are NOT shared — the equality-on-hit policy must not
    /// over-merge.
    #[test]
    fn differ_by_one_value_not_shared() {
        let doc = doc_from(
            "<html><head><style>.r{color:red}.b{color:blue}</style></head>\
             <body><div class=\"r\">a</div><div class=\"b\">b</div></body></html>",
        );
        let mut engine = engine_with_author_sheets(&doc);
        let map = engine.compute(&doc);
        let divs = doc.get_elements_by_tag_name("div");
        let s0 = map.get_rc(&divs[0]).expect("div 0 styled");
        let s1 = map.get_rc(&divs[1]).expect("div 1 styled");
        assert!(
            !Rc::ptr_eq(&s0, &s1),
            "divs differing in color must not share one Rc"
        );
        assert_ne!(
            crate::computed::style_identity(&s0),
            crate::computed::style_identity(&s1)
        );
    }

    /// M70: stored accounting on the pinned fixture. Logical pins
    /// unchanged from M69; the stored pin is established from the
    /// probe (see the eval doc §2.7).
    #[test]
    fn stored_accounting_falls() {
        let doc = doc_from(FIXTURE_HTML);
        let mut engine = engine_with_author_sheets(&doc);
        let map = engine.compute(&doc);
        let stats = map.audit();
        // Logical pins unchanged from M69.
        assert_eq!(stats.distinct_styles, 7);
        assert_eq!(stats.heap_values, 588);
        assert_eq!(stats.heap_bytes, 3071);
        assert_eq!(stats.values_bytes_accounting, 12 * (10368 + 56) + 3071 + 12 * 16);
        // Stored: 7 distinct maps + stored heap + same entries vec.
        println!(
            "M70-STORED stored_heap_values={} stored_heap_bytes={} stored_values_bytes_accounting={}",
            stats.stored_heap_values, stats.stored_heap_bytes, stats.stored_values_bytes_accounting
        );
        assert!(stats.stored_values_bytes_accounting < stats.values_bytes_accounting);
        assert_eq!(
            stats.stored_values_bytes_accounting,
            7 * (10368 + 56) + stats.stored_heap_bytes + 12 * 16
        );
    }

    /// M70-TIMING: median `compute_map` time over 5 full passes
    /// on a fixed synthetic doc (2,000 identical divs + 5
    /// distinct). Run BEFORE the `compute_map` change (pre-change
    /// median) and again after; post-change must not be >10%
    /// slower than pre-change in the same session. `compute_node`
    /// runs the full pass every call (no `compute` cache), so it
    /// is the honest timer.
    #[test]
    fn compute_timing_probe() {
        let mut html = String::from(
            "<html><head><style>.a{color:red}.b{color:blue}.c{color:green}\
             .d{color:#123456}.e{color:rgb(1,2,3)}</style></head><body>",
        );
        for _ in 0..2000 {
            html.push_str("<div>x</div>");
        }
        html.push_str(
            "<div class=\"a\">a</div><div class=\"b\">b</div><div class=\"c\">c</div>\
             <div class=\"d\">d</div><div class=\"e\">e</div></body></html>",
        );
        let doc = doc_from(&html);
        let mut engine = engine_with_author_sheets(&doc);
        let divs = doc.get_elements_by_tag_name("div");
        let target = divs.last().unwrap().clone();
        // Warm the compiled rules once (not timed).
        let _ = engine.compute_node(&doc, &target);
        let mut times: Vec<std::time::Duration> = Vec::new();
        for _ in 0..5 {
            let t0 = std::time::Instant::now();
            let _ = engine.compute_node(&doc, &target);
            times.push(t0.elapsed());
        }
        times.sort();
        let median = times[2];
        println!("M70-TIMING compute_ms={:.3}", median.as_secs_f64() * 1000.0);
    }

    /// §2.7 fixture: hand-written, 12 elements, mixed inherited /
    /// authored / custom properties, nested depth. The expected
    /// stats are pinned by hand (see the eval doc §2.7 for the
    /// derivation) — the fix milestone (M70) must keep them
    /// identical except for the deliberately-changed fields.
    const FIXTURE_HTML: &str = "<html><head><style>\
        :root { --brand: #336699; --gap: 12px; } \
        .card { color: var(--brand); margin: 10px; } \
        .big { font-size: 24px; } \
        #hero { color: red; } \
        </style></head><body>\
        <div id=\"hero\"><p class=\"card\">a</p><p class=\"card\">b</p>\
        <span class=\"big\">c</span></div>\
        <ul><li>1</li><li>2</li><li>3</li></ul>\
        </body></html>";

    #[test]
    fn pinned_fixture_stats() {
        let doc = doc_from(FIXTURE_HTML);
        let mut engine = engine_with_author_sheets(&doc);
        let map = engine.compute(&doc);
        let stats = map.audit();
        // Elements: html, head, style, body, div#hero, p.card x2,
        // span.big, ul, li x3 = 12.
        assert_eq!(stats.styled_elements, 12);
        assert_eq!(stats.values_entries, 12 * 72);
        // Distinct: html+li share (li has no authored rules and
        // matches html on all 72 values + the same customs map),
        // head+style share (both display:none, all else initial),
        // body, div#hero, p.card (x2 share), span.big, ul = 7.
        assert_eq!(stats.distinct_styles, 7);
        // Customs: :root defines 2; nobody else defines any, so
        // every element shares the one 2-entry map.
        assert_eq!(stats.customs_entries, 2);
        assert_eq!(stats.distinct_customs_maps, 1);
        assert_eq!(stats.customs_entries_unshared, 12 * 2);
        // Heap: 588 of the 864 values carry a heap payload
        // (mostly short Keyword strings: "block", "none", "auto",
        // "normal", ...), totalling 3,071 bytes of payload.
        // Pinned by probe (probe-fixture2.log): the author rules
        // change only inline values (Color/Length), so the heap
        // count is identical to the UA-only map.
        assert_eq!(stats.heap_values, 588);
        assert_eq!(stats.heap_bytes, 3071);
        // Table: every map pre-sized to capacity 112.
        assert_eq!(stats.map_capacity_min, 112);
        assert_eq!(stats.map_capacity_max, 112);
    }
}
