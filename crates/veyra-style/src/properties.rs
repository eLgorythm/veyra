//! Property identities, initial values, typed validation and
//! shorthand expansion.
use veyra_css::anchor::{
    contains_anchor_fn, parse_anchor_fn, parse_anchor_name, parse_anchor_size_fn,
    parse_position_anchor, parse_position_area, substitute_anchor_fns,
};
use veyra_css::{calc_is_length_percentage, calc_type, CalcType, CssValue, Declaration, LengthUnit};

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum PropertyId {
    Display, Color, BackgroundColor, Background, FontFamily, FontSize,
    FontWeight, FontStyle, LineHeight, TextAlign, Width, Height,
    MarginTop, MarginRight, MarginBottom, MarginLeft,
    PaddingTop, PaddingRight, PaddingBottom, PaddingLeft,
    BorderWidth, BorderStyle, BorderColor,
    Opacity, Visibility, WhiteSpace,
    // --- Milestone 3: layout properties ---
    Position, Top, Right, Bottom, Left,
    Overflow, OverflowX, OverflowY, BoxSizing,
    MinWidth, MaxWidth, MinHeight, MaxHeight,
    FlexDirection, FlexWrap, JustifyContent, AlignItems, AlignContent,
    AlignSelf, FlexGrow, FlexShrink, FlexBasis, Order, Flex, FlexFlow,
    Gap, RowGap, ColumnGap, ZIndex, VerticalAlign,
    // --- Milestone 9: grid properties ---
    GridTemplateColumns, GridTemplateRows, GridAutoColumns, GridAutoRows,
    GridAutoFlow, GridColumn, GridRow, GridColumnStart, GridColumnEnd,
    GridRowStart, GridRowEnd, JustifyItems, JustifySelf,
    // --- Milestone 4: paint properties ---
    BackgroundImage,
    BorderRadius, BorderTopLeftRadius, BorderTopRightRadius,
    BorderBottomRightRadius, BorderBottomLeftRadius,
    BoxShadow, TextShadow, Transform, TransformOrigin,
    // --- M223: container queries ---
    ContainerType, ContainerName,
    // --- M265: CSS Animations + Transitions longhands ---
    AnimationName, AnimationDuration, AnimationTimingFunction,
    AnimationDelay, AnimationIterationCount, AnimationDirection,
    AnimationFillMode, AnimationPlayState,
    TransitionProperty, TransitionDuration,
    TransitionTimingFunction, TransitionDelay,
    // --- M266: CSS Anchor Positioning Tier 1 ---
    AnchorName, PositionAnchor, PositionArea,
    Custom(String),
    Unknown(String),
}

impl PropertyId {
    pub fn from_name(name: &str) -> PropertyId {
        if let Some(custom) = name.strip_prefix("--") {
            let _ = custom;
            return PropertyId::Custom(name.to_string());
        }
        match name.to_ascii_lowercase().as_str() {
            "display" => PropertyId::Display,
            "color" => PropertyId::Color,
            "background-color" => PropertyId::BackgroundColor,
            "background" => PropertyId::Background,
            "font-family" => PropertyId::FontFamily,
            "font-size" => PropertyId::FontSize,
            "font-weight" => PropertyId::FontWeight,
            "font-style" => PropertyId::FontStyle,
            "line-height" => PropertyId::LineHeight,
            "text-align" => PropertyId::TextAlign,
            "width" => PropertyId::Width,
            "height" => PropertyId::Height,
            "margin" => PropertyId::MarginTop, // shorthand marker; expanded before use
            "margin-top" => PropertyId::MarginTop,
            "margin-right" => PropertyId::MarginRight,
            "margin-bottom" => PropertyId::MarginBottom,
            "margin-left" => PropertyId::MarginLeft,
            "padding" => PropertyId::PaddingTop,
            "padding-top" => PropertyId::PaddingTop,
            "padding-right" => PropertyId::PaddingRight,
            "padding-bottom" => PropertyId::PaddingBottom,
            "padding-left" => PropertyId::PaddingLeft,
            "border" => PropertyId::BorderWidth,
            "border-width" => PropertyId::BorderWidth,
            "border-style" => PropertyId::BorderStyle,
            "border-color" => PropertyId::BorderColor,
            "opacity" => PropertyId::Opacity,
            "visibility" => PropertyId::Visibility,
            "white-space" => PropertyId::WhiteSpace,
            // M3 layout properties.
            "position" => PropertyId::Position,
            "top" => PropertyId::Top,
            "right" => PropertyId::Right,
            "bottom" => PropertyId::Bottom,
            "left" => PropertyId::Left,
            "overflow" => PropertyId::Overflow, // shorthand marker; expanded before use
            "overflow-x" => PropertyId::OverflowX,
            "overflow-y" => PropertyId::OverflowY,
            "box-sizing" => PropertyId::BoxSizing,
            "min-width" => PropertyId::MinWidth,
            "max-width" => PropertyId::MaxWidth,
            "min-height" => PropertyId::MinHeight,
            "max-height" => PropertyId::MaxHeight,
            "flex-direction" => PropertyId::FlexDirection,
            "flex-wrap" => PropertyId::FlexWrap,
            "justify-content" => PropertyId::JustifyContent,
            "align-items" => PropertyId::AlignItems,
            "align-content" => PropertyId::AlignContent,
            "align-self" => PropertyId::AlignSelf,
            "flex-grow" => PropertyId::FlexGrow,
            "flex-shrink" => PropertyId::FlexShrink,
            "flex-basis" => PropertyId::FlexBasis,
            "order" => PropertyId::Order,
            "flex" => PropertyId::Flex, // shorthand marker; expanded before use
            "flex-flow" => PropertyId::FlexFlow, // shorthand marker; expanded before use
            "gap" => PropertyId::Gap, // shorthand marker; expanded before use
            "row-gap" => PropertyId::RowGap,
            "column-gap" => PropertyId::ColumnGap,
            "z-index" => PropertyId::ZIndex,
            "vertical-align" => PropertyId::VerticalAlign,
            // M9 grid properties.
            "grid-template-columns" => PropertyId::GridTemplateColumns,
            "grid-template-rows" => PropertyId::GridTemplateRows,
            "grid-auto-columns" => PropertyId::GridAutoColumns,
            "grid-auto-rows" => PropertyId::GridAutoRows,
            "grid-auto-flow" => PropertyId::GridAutoFlow,
            "grid-column" => PropertyId::GridColumn, // shorthand marker; expanded before use
            "grid-row" => PropertyId::GridRow, // shorthand marker; expanded before use
            "grid-column-start" => PropertyId::GridColumnStart,
            "grid-column-end" => PropertyId::GridColumnEnd,
            "grid-row-start" => PropertyId::GridRowStart,
            "grid-row-end" => PropertyId::GridRowEnd,
            "justify-items" => PropertyId::JustifyItems,
            "justify-self" => PropertyId::JustifySelf,
            // M4 paint properties.
            "background-image" => PropertyId::BackgroundImage,
            "border-radius" => PropertyId::BorderRadius, // shorthand marker; expanded before use
            "border-top-left-radius" => PropertyId::BorderTopLeftRadius,
            "border-top-right-radius" => PropertyId::BorderTopRightRadius,
            "border-bottom-right-radius" => PropertyId::BorderBottomRightRadius,
            "border-bottom-left-radius" => PropertyId::BorderBottomLeftRadius,
            "box-shadow" => PropertyId::BoxShadow,
            "text-shadow" => PropertyId::TextShadow,
            "transform" => PropertyId::Transform,
            "transform-origin" => PropertyId::TransformOrigin,
            "container-type" => PropertyId::ContainerType,
            "container-name" => PropertyId::ContainerName,
            "container" => PropertyId::ContainerType, // shorthand marker; expanded before use
            // M265 animation/transition longhands; the
            // shorthands map to their first longhand as the
            // marker (expanded before use, margin pattern).
            "animation" => PropertyId::AnimationName,
            "animation-name" => PropertyId::AnimationName,
            "animation-duration" => PropertyId::AnimationDuration,
            "animation-timing-function" => PropertyId::AnimationTimingFunction,
            "animation-delay" => PropertyId::AnimationDelay,
            "animation-iteration-count" => PropertyId::AnimationIterationCount,
            "animation-direction" => PropertyId::AnimationDirection,
            "animation-fill-mode" => PropertyId::AnimationFillMode,
            "animation-play-state" => PropertyId::AnimationPlayState,
            "transition" => PropertyId::TransitionProperty,
            "transition-property" => PropertyId::TransitionProperty,
            "transition-duration" => PropertyId::TransitionDuration,
            "transition-timing-function" => PropertyId::TransitionTimingFunction,
            "transition-delay" => PropertyId::TransitionDelay,
            "anchor-name" => PropertyId::AnchorName,
            "position-anchor" => PropertyId::PositionAnchor,
            "position-area" => PropertyId::PositionArea,
            other => PropertyId::Unknown(other.to_string()),
        }
    }

    pub fn name(&self) -> &str {
        match self {
            PropertyId::Display => "display",
            PropertyId::Color => "color",
            PropertyId::BackgroundColor => "background-color",
            PropertyId::Background => "background",
            PropertyId::FontFamily => "font-family",
            PropertyId::FontSize => "font-size",
            PropertyId::FontWeight => "font-weight",
            PropertyId::FontStyle => "font-style",
            PropertyId::LineHeight => "line-height",
            PropertyId::TextAlign => "text-align",
            PropertyId::Width => "width",
            PropertyId::Height => "height",
            PropertyId::MarginTop => "margin-top",
            PropertyId::MarginRight => "margin-right",
            PropertyId::MarginBottom => "margin-bottom",
            PropertyId::MarginLeft => "margin-left",
            PropertyId::PaddingTop => "padding-top",
            PropertyId::PaddingRight => "padding-right",
            PropertyId::PaddingBottom => "padding-bottom",
            PropertyId::PaddingLeft => "padding-left",
            PropertyId::BorderWidth => "border-width",
            PropertyId::BorderStyle => "border-style",
            PropertyId::BorderColor => "border-color",
            PropertyId::Opacity => "opacity",
            PropertyId::Visibility => "visibility",
            PropertyId::WhiteSpace => "white-space",
            PropertyId::Position => "position",
            PropertyId::Top => "top",
            PropertyId::Right => "right",
            PropertyId::Bottom => "bottom",
            PropertyId::Left => "left",
            PropertyId::Overflow => "overflow",
            PropertyId::OverflowX => "overflow-x",
            PropertyId::OverflowY => "overflow-y",
            PropertyId::BoxSizing => "box-sizing",
            PropertyId::MinWidth => "min-width",
            PropertyId::MaxWidth => "max-width",
            PropertyId::MinHeight => "min-height",
            PropertyId::MaxHeight => "max-height",
            PropertyId::FlexDirection => "flex-direction",
            PropertyId::FlexWrap => "flex-wrap",
            PropertyId::JustifyContent => "justify-content",
            PropertyId::AlignItems => "align-items",
            PropertyId::AlignContent => "align-content",
            PropertyId::AlignSelf => "align-self",
            PropertyId::FlexGrow => "flex-grow",
            PropertyId::FlexShrink => "flex-shrink",
            PropertyId::FlexBasis => "flex-basis",
            PropertyId::Order => "order",
            PropertyId::Flex => "flex",
            PropertyId::FlexFlow => "flex-flow",
            PropertyId::Gap => "gap",
            PropertyId::RowGap => "row-gap",
            PropertyId::ColumnGap => "column-gap",
            PropertyId::ZIndex => "z-index",
            PropertyId::VerticalAlign => "vertical-align",
            PropertyId::GridTemplateColumns => "grid-template-columns",
            PropertyId::GridTemplateRows => "grid-template-rows",
            PropertyId::GridAutoColumns => "grid-auto-columns",
            PropertyId::GridAutoRows => "grid-auto-rows",
            PropertyId::GridAutoFlow => "grid-auto-flow",
            PropertyId::GridColumn => "grid-column",
            PropertyId::GridRow => "grid-row",
            PropertyId::GridColumnStart => "grid-column-start",
            PropertyId::GridColumnEnd => "grid-column-end",
            PropertyId::GridRowStart => "grid-row-start",
            PropertyId::GridRowEnd => "grid-row-end",
            PropertyId::JustifyItems => "justify-items",
            PropertyId::JustifySelf => "justify-self",
            PropertyId::BackgroundImage => "background-image",
            PropertyId::BorderRadius => "border-radius",
            PropertyId::BorderTopLeftRadius => "border-top-left-radius",
            PropertyId::BorderTopRightRadius => "border-top-right-radius",
            PropertyId::BorderBottomRightRadius => "border-bottom-right-radius",
            PropertyId::BorderBottomLeftRadius => "border-bottom-left-radius",
            PropertyId::BoxShadow => "box-shadow",
            PropertyId::TextShadow => "text-shadow",
            PropertyId::Transform => "transform",
            PropertyId::TransformOrigin => "transform-origin",
            PropertyId::ContainerType => "container-type",
            PropertyId::ContainerName => "container-name",
            PropertyId::AnimationName => "animation-name",
            PropertyId::AnimationDuration => "animation-duration",
            PropertyId::AnimationTimingFunction => "animation-timing-function",
            PropertyId::AnimationDelay => "animation-delay",
            PropertyId::AnimationIterationCount => "animation-iteration-count",
            PropertyId::AnimationDirection => "animation-direction",
            PropertyId::AnimationFillMode => "animation-fill-mode",
            PropertyId::AnimationPlayState => "animation-play-state",
            PropertyId::TransitionProperty => "transition-property",
            PropertyId::TransitionDuration => "transition-duration",
            PropertyId::TransitionTimingFunction => "transition-timing-function",
            PropertyId::TransitionDelay => "transition-delay",
            PropertyId::AnchorName => "anchor-name",
            PropertyId::PositionAnchor => "position-anchor",
            PropertyId::PositionArea => "position-area",
            PropertyId::Custom(s) | PropertyId::Unknown(s) => s.as_str(),
        }
    }

    /// M75: O(1) slot index for the single-pass winner tracker
    /// (`cascade::winning_declarations`). One slot per KNOWN
    /// property (79: the 72 in the `all_props` fill plus the 7
    /// shorthand markers — `Overflow`, `Flex`, `FlexFlow`, `Gap`,
    /// `GridColumn`, `GridRow`, `BorderRadius` — which can still
    /// reach the tracker even though the fill never reads them).
    /// `Custom` / `Unknown` have no slot (`None`): the tracker
    /// keeps them in a small side list instead, so they can
    /// never panic or collide with a known property.
    pub fn slot(&self) -> Option<usize> {
        Some(match self {
            PropertyId::Display => 0,
            PropertyId::Color => 1,
            PropertyId::BackgroundColor => 2,
            PropertyId::Background => 3,
            PropertyId::FontFamily => 4,
            PropertyId::FontSize => 5,
            PropertyId::FontWeight => 6,
            PropertyId::FontStyle => 7,
            PropertyId::LineHeight => 8,
            PropertyId::TextAlign => 9,
            PropertyId::Width => 10,
            PropertyId::Height => 11,
            PropertyId::MarginTop => 12,
            PropertyId::MarginRight => 13,
            PropertyId::MarginBottom => 14,
            PropertyId::MarginLeft => 15,
            PropertyId::PaddingTop => 16,
            PropertyId::PaddingRight => 17,
            PropertyId::PaddingBottom => 18,
            PropertyId::PaddingLeft => 19,
            PropertyId::BorderWidth => 20,
            PropertyId::BorderStyle => 21,
            PropertyId::BorderColor => 22,
            PropertyId::Opacity => 23,
            PropertyId::Visibility => 24,
            PropertyId::WhiteSpace => 25,
            PropertyId::Position => 26,
            PropertyId::Top => 27,
            PropertyId::Right => 28,
            PropertyId::Bottom => 29,
            PropertyId::Left => 30,
            PropertyId::Overflow => 31,
            PropertyId::OverflowX => 32,
            PropertyId::OverflowY => 33,
            PropertyId::BoxSizing => 34,
            PropertyId::MinWidth => 35,
            PropertyId::MaxWidth => 36,
            PropertyId::MinHeight => 37,
            PropertyId::MaxHeight => 38,
            PropertyId::FlexDirection => 39,
            PropertyId::FlexWrap => 40,
            PropertyId::JustifyContent => 41,
            PropertyId::AlignItems => 42,
            PropertyId::AlignContent => 43,
            PropertyId::AlignSelf => 44,
            PropertyId::FlexGrow => 45,
            PropertyId::FlexShrink => 46,
            PropertyId::FlexBasis => 47,
            PropertyId::Order => 48,
            PropertyId::Flex => 49,
            PropertyId::FlexFlow => 50,
            PropertyId::Gap => 51,
            PropertyId::RowGap => 52,
            PropertyId::ColumnGap => 53,
            PropertyId::ZIndex => 54,
            PropertyId::VerticalAlign => 55,
            PropertyId::GridTemplateColumns => 56,
            PropertyId::GridTemplateRows => 57,
            PropertyId::GridAutoColumns => 58,
            PropertyId::GridAutoRows => 59,
            PropertyId::GridAutoFlow => 60,
            PropertyId::GridColumn => 61,
            PropertyId::GridRow => 62,
            PropertyId::GridColumnStart => 63,
            PropertyId::GridColumnEnd => 64,
            PropertyId::GridRowStart => 65,
            PropertyId::GridRowEnd => 66,
            PropertyId::JustifyItems => 67,
            PropertyId::JustifySelf => 68,
            PropertyId::BackgroundImage => 69,
            PropertyId::BorderRadius => 70,
            PropertyId::BorderTopLeftRadius => 71,
            PropertyId::BorderTopRightRadius => 72,
            PropertyId::BorderBottomRightRadius => 73,
            PropertyId::BorderBottomLeftRadius => 74,
            PropertyId::BoxShadow => 75,
            PropertyId::TextShadow => 76,
            PropertyId::Transform => 77,
            PropertyId::TransformOrigin => 78,
            PropertyId::ContainerType => 79,
            PropertyId::ContainerName => 80,
            PropertyId::AnimationName => 81,
            PropertyId::AnimationDuration => 82,
            PropertyId::AnimationTimingFunction => 83,
            PropertyId::AnimationDelay => 84,
            PropertyId::AnimationIterationCount => 85,
            PropertyId::AnimationDirection => 86,
            PropertyId::AnimationFillMode => 87,
            PropertyId::AnimationPlayState => 88,
            PropertyId::TransitionProperty => 89,
            PropertyId::TransitionDuration => 90,
            PropertyId::TransitionTimingFunction => 91,
            PropertyId::TransitionDelay => 92,
            PropertyId::AnchorName => 93,
            PropertyId::PositionAnchor => 94,
            PropertyId::PositionArea => 95,
            PropertyId::Custom(_) | PropertyId::Unknown(_) => return None,
        })
    }

    /// M75: number of slots `PropertyId::slot` can return
    /// (`0..KNOWN_SLOT_COUNT`).
    pub const KNOWN_SLOT_COUNT: usize = 96;

    /// M95: all 79 known properties in slot order — the single
    /// enumeration of the property universe. `name()` stays the
    /// source of truth for names; this is only the iteration
    /// order, and the `all_known_slots` test below pins it to
    /// `slot()` (a drift between the two fails the test, not
    /// silently). The JS side (`Element.style`) derives every
    /// camelCase name from this list — it hand-writes no second
    /// list.
    pub fn all_known() -> [PropertyId; Self::KNOWN_SLOT_COUNT] {
        [
            PropertyId::Display, PropertyId::Color, PropertyId::BackgroundColor,
            PropertyId::Background, PropertyId::FontFamily, PropertyId::FontSize,
            PropertyId::FontWeight, PropertyId::FontStyle, PropertyId::LineHeight,
            PropertyId::TextAlign, PropertyId::Width, PropertyId::Height,
            PropertyId::MarginTop, PropertyId::MarginRight, PropertyId::MarginBottom,
            PropertyId::MarginLeft, PropertyId::PaddingTop, PropertyId::PaddingRight,
            PropertyId::PaddingBottom, PropertyId::PaddingLeft, PropertyId::BorderWidth,
            PropertyId::BorderStyle, PropertyId::BorderColor, PropertyId::Opacity,
            PropertyId::Visibility, PropertyId::WhiteSpace,
            PropertyId::Position, PropertyId::Top, PropertyId::Right, PropertyId::Bottom,
            PropertyId::Left, PropertyId::Overflow, PropertyId::OverflowX,
            PropertyId::OverflowY, PropertyId::BoxSizing, PropertyId::MinWidth,
            PropertyId::MaxWidth, PropertyId::MinHeight, PropertyId::MaxHeight,
            PropertyId::FlexDirection, PropertyId::FlexWrap, PropertyId::JustifyContent,
            PropertyId::AlignItems, PropertyId::AlignContent, PropertyId::AlignSelf,
            PropertyId::FlexGrow, PropertyId::FlexShrink, PropertyId::FlexBasis,
            PropertyId::Order, PropertyId::Flex, PropertyId::FlexFlow, PropertyId::Gap,
            PropertyId::RowGap, PropertyId::ColumnGap, PropertyId::ZIndex,
            PropertyId::VerticalAlign,
            PropertyId::GridTemplateColumns, PropertyId::GridTemplateRows,
            PropertyId::GridAutoColumns, PropertyId::GridAutoRows, PropertyId::GridAutoFlow,
            PropertyId::GridColumn, PropertyId::GridRow, PropertyId::GridColumnStart,
            PropertyId::GridColumnEnd, PropertyId::GridRowStart, PropertyId::GridRowEnd,
            PropertyId::JustifyItems, PropertyId::JustifySelf,
            PropertyId::BackgroundImage, PropertyId::BorderRadius,
            PropertyId::BorderTopLeftRadius, PropertyId::BorderTopRightRadius,
            PropertyId::BorderBottomRightRadius, PropertyId::BorderBottomLeftRadius,
            PropertyId::BoxShadow, PropertyId::TextShadow, PropertyId::Transform,
            PropertyId::TransformOrigin,
            PropertyId::ContainerType, PropertyId::ContainerName,
            PropertyId::AnimationName, PropertyId::AnimationDuration,
            PropertyId::AnimationTimingFunction, PropertyId::AnimationDelay,
            PropertyId::AnimationIterationCount, PropertyId::AnimationDirection,
            PropertyId::AnimationFillMode, PropertyId::AnimationPlayState,
            PropertyId::TransitionProperty, PropertyId::TransitionDuration,
            PropertyId::TransitionTimingFunction, PropertyId::TransitionDelay,
            PropertyId::AnchorName, PropertyId::PositionAnchor, PropertyId::PositionArea,
        ]
    }

    pub fn is_inherited(&self) -> bool {
        matches!(
            self,
            PropertyId::Color
                | PropertyId::FontFamily
                | PropertyId::FontSize
                | PropertyId::FontWeight
                | PropertyId::FontStyle
                | PropertyId::LineHeight
                | PropertyId::TextAlign
                | PropertyId::Visibility
                | PropertyId::WhiteSpace
                | PropertyId::Custom(_)
        )
    }

    pub fn initial_value(&self) -> CssValue {
        use veyra_css::Color;
        match self {
            PropertyId::Display => CssValue::Keyword("inline".to_string()),
            PropertyId::Color => CssValue::Color(Color::rgb(0, 0, 0)),
            PropertyId::BackgroundColor => CssValue::Keyword("transparent".to_string()),
            PropertyId::Background => CssValue::Keyword("none".to_string()),
            PropertyId::FontFamily => CssValue::List(vec![CssValue::Keyword("sans-serif".to_string())]),
            PropertyId::FontSize => CssValue::Length(16.0, LengthUnit::Px),
            PropertyId::FontWeight => CssValue::Number(400.0),
            PropertyId::FontStyle => CssValue::Keyword("normal".to_string()),
            PropertyId::LineHeight => CssValue::Keyword("normal".to_string()),
            PropertyId::TextAlign => CssValue::Keyword("start".to_string()),
            PropertyId::Width | PropertyId::Height => CssValue::Keyword("auto".to_string()),
            PropertyId::MarginTop | PropertyId::MarginRight | PropertyId::MarginBottom
            | PropertyId::MarginLeft | PropertyId::PaddingTop | PropertyId::PaddingRight
            | PropertyId::PaddingBottom | PropertyId::PaddingLeft | PropertyId::BorderWidth => {
                CssValue::Length(0.0, LengthUnit::Px)
            }
            PropertyId::BorderStyle => CssValue::Keyword("none".to_string()),
            PropertyId::BorderColor => CssValue::Keyword("currentcolor".to_string()),
            PropertyId::Opacity => CssValue::Number(1.0),
            PropertyId::Visibility => CssValue::Keyword("visible".to_string()),
            PropertyId::WhiteSpace => CssValue::Keyword("normal".to_string()),
            // M3 layout initials (all non-inherited).
            PropertyId::Position => CssValue::Keyword("static".to_string()),
            PropertyId::Top | PropertyId::Right | PropertyId::Bottom | PropertyId::Left => {
                CssValue::Keyword("auto".to_string())
            }
            PropertyId::Overflow | PropertyId::OverflowX | PropertyId::OverflowY => {
                CssValue::Keyword("visible".to_string())
            }
            PropertyId::BoxSizing => CssValue::Keyword("content-box".to_string()),
            PropertyId::MinWidth | PropertyId::MinHeight => CssValue::Keyword("auto".to_string()),
            PropertyId::MaxWidth | PropertyId::MaxHeight => CssValue::Keyword("none".to_string()),
            PropertyId::FlexDirection => CssValue::Keyword("row".to_string()),
            PropertyId::FlexWrap => CssValue::Keyword("nowrap".to_string()),
            PropertyId::JustifyContent => CssValue::Keyword("normal".to_string()),
            PropertyId::AlignItems => CssValue::Keyword("stretch".to_string()),
            PropertyId::AlignContent => CssValue::Keyword("normal".to_string()),
            PropertyId::AlignSelf => CssValue::Keyword("auto".to_string()),
            PropertyId::FlexGrow => CssValue::Number(0.0),
            PropertyId::FlexShrink => CssValue::Number(1.0),
            PropertyId::FlexBasis => CssValue::Keyword("auto".to_string()),
            PropertyId::Order => CssValue::Number(0.0),
            PropertyId::Flex => CssValue::Keyword("none".to_string()),
            PropertyId::FlexFlow => CssValue::Keyword("row nowrap".to_string()),
            PropertyId::Gap | PropertyId::RowGap | PropertyId::ColumnGap => {
                CssValue::Length(0.0, LengthUnit::Px)
            }
            PropertyId::ZIndex => CssValue::Keyword("auto".to_string()),
            PropertyId::VerticalAlign => CssValue::Keyword("baseline".to_string()),
            // M9 grid initials (all non-inherited). `justify-content`
            // initial is `normal` (CSS Align §3.2): flex treats it as
            // flex-start, grid treats it as stretch.
            PropertyId::GridTemplateColumns | PropertyId::GridTemplateRows => {
                CssValue::Keyword("none".to_string())
            }
            PropertyId::GridAutoColumns | PropertyId::GridAutoRows => {
                CssValue::Keyword("auto".to_string())
            }
            PropertyId::GridAutoFlow => CssValue::Keyword("row".to_string()),
            PropertyId::GridColumn | PropertyId::GridRow => {
                CssValue::Keyword("auto".to_string())
            }
            PropertyId::GridColumnStart | PropertyId::GridColumnEnd
            | PropertyId::GridRowStart | PropertyId::GridRowEnd => {
                CssValue::Keyword("auto".to_string())
            }
            PropertyId::JustifyItems => CssValue::Keyword("normal".to_string()),
            PropertyId::JustifySelf => CssValue::Keyword("auto".to_string()),
            // M4 paint initials (all non-inherited).
            PropertyId::BackgroundImage => CssValue::Keyword("none".to_string()),
            PropertyId::BorderRadius
            | PropertyId::BorderTopLeftRadius
            | PropertyId::BorderTopRightRadius
            | PropertyId::BorderBottomRightRadius
            | PropertyId::BorderBottomLeftRadius => CssValue::Length(0.0, LengthUnit::Px),
            PropertyId::BoxShadow | PropertyId::TextShadow | PropertyId::Transform => {
                CssValue::Keyword("none".to_string())
            }
            PropertyId::TransformOrigin => CssValue::List(vec![
                CssValue::Percentage(50.0),
                CssValue::Percentage(50.0),
            ]),
            PropertyId::ContainerType => CssValue::Keyword("normal".to_string()),
            PropertyId::ContainerName => CssValue::Keyword("none".to_string()),
            // M265 initials (CSS Animations 1 / Transitions 1).
            PropertyId::AnimationName => CssValue::Keyword("none".to_string()),
            PropertyId::AnimationDuration => CssValue::Keyword("0s".to_string()),
            PropertyId::AnimationTimingFunction => CssValue::Keyword("ease".to_string()),
            PropertyId::AnimationDelay => CssValue::Keyword("0s".to_string()),
            PropertyId::AnimationIterationCount => CssValue::Keyword("1".to_string()),
            PropertyId::AnimationDirection => CssValue::Keyword("normal".to_string()),
            PropertyId::AnimationFillMode => CssValue::Keyword("none".to_string()),
            PropertyId::AnimationPlayState => CssValue::Keyword("running".to_string()),
            PropertyId::TransitionProperty => CssValue::Keyword("all".to_string()),
            PropertyId::TransitionDuration => CssValue::Keyword("0s".to_string()),
            PropertyId::TransitionTimingFunction => CssValue::Keyword("ease".to_string()),
            PropertyId::TransitionDelay => CssValue::Keyword("0s".to_string()),
            // M266 initials (CSS Anchor Positioning 1).
            PropertyId::AnchorName => CssValue::Keyword("none".to_string()),
            PropertyId::PositionAnchor => CssValue::Keyword("auto".to_string()),
            PropertyId::PositionArea => CssValue::Keyword("none".to_string()),
            PropertyId::Custom(_) => CssValue::Keyword(String::new()),
            PropertyId::Unknown(_) => CssValue::Keyword(String::new()),
        }
    }
}

fn is_shorthand(name: &str) -> bool {
    matches!(name, "margin" | "padding" | "border" | "background" | "font" | "flex" | "flex-flow" | "gap" | "overflow" | "border-radius" | "grid-column" | "grid-row" | "container" | "animation" | "transition")
}

/// M265: animation/transition longhands carry comma lists
/// the typed `CssValue` cannot represent (commas are dropped
/// by the value parser), so their cascaded value is the raw
/// list text as a `Keyword`; the JS animation layer parses
/// the list. `var()` values keep their typed form for
/// computed-time substitution.
pub fn is_animation_longhand(name: &str) -> bool {
    matches!(
        name,
        "animation-name" | "animation-duration" | "animation-timing-function"
            | "animation-delay" | "animation-iteration-count" | "animation-direction"
            | "animation-fill-mode" | "animation-play-state" | "transition-property"
            | "transition-duration" | "transition-timing-function" | "transition-delay"
    )
}

fn components(value: &CssValue) -> Vec<CssValue> {
    match value {
        CssValue::List(items) => items.clone(),
        other => vec![other.clone()],
    }
}

fn make_decl(prop: PropertyId, value: CssValue, src: &Declaration) -> Declaration {
    Declaration {
        property: prop.name().to_string(),
        // M265: keyword raw text verbatim — identifier
        // escaping corrupts time/list values (`2s`).
        raw_value: match &value {
            CssValue::Keyword(k) => k.clone(),
            other => other.to_css(),
        },
        value,
        important: src.important,
    }
}

/// M205 (A200-H25): longhands a shorthand resets. A shorthand
/// declaration sets ALL of these — components it does not mention
/// reset to their initial values, they do not keep an earlier
/// declaration's value.
fn shorthand_longhands(name: &str) -> &'static [PropertyId] {
    use PropertyId::*;
    match name {
        "margin" => &[MarginTop, MarginRight, MarginBottom, MarginLeft],
        "padding" => &[PaddingTop, PaddingRight, PaddingBottom, PaddingLeft],
        "border" => &[BorderWidth, BorderStyle, BorderColor],
        "background" => &[BackgroundColor, BackgroundImage, Background],
        "font" => &[FontStyle, FontWeight, FontSize, LineHeight, FontFamily],
        "flex" => &[FlexGrow, FlexShrink, FlexBasis],
        "flex-flow" => &[FlexDirection, FlexWrap],
        "gap" => &[RowGap, ColumnGap],
        "overflow" => &[OverflowX, OverflowY],
        "border-radius" => &[
            BorderTopLeftRadius, BorderTopRightRadius,
            BorderBottomRightRadius, BorderBottomLeftRadius,
        ],
        "grid-column" => &[GridColumnStart, GridColumnEnd],
        "grid-row" => &[GridRowStart, GridRowEnd],
        "container" => &[ContainerName, ContainerType],
        "animation" => &[
            AnimationName, AnimationDuration, AnimationTimingFunction,
            AnimationDelay, AnimationIterationCount, AnimationDirection,
            AnimationFillMode, AnimationPlayState,
        ],
        "transition" => &[
            TransitionProperty, TransitionDuration,
            TransitionTimingFunction, TransitionDelay,
        ],
        _ => &[],
    }
}

fn contains_var(value: &CssValue) -> bool {
    match value {
        CssValue::Var(_) => true,
        CssValue::Function(name, args) => {
            name.eq_ignore_ascii_case("var") || args.iter().any(contains_var)
        }
        CssValue::List(items) | CssValue::Group(items) => items.iter().any(contains_var),
        _ => false,
    }
}

/// M205 (A200-H25): a shorthand whose value contains `var()` is a
/// pending-substitution value (CSS Variables §3.2): it cannot be
/// expanded until the custom properties are known, because the
/// substituted tokens decide how many components there are
/// (`margin: var(--x)` with `--x: 1px 2px` is a 2-value margin,
/// not four copies of a list). Expansion therefore emits, for
/// every longhand, this marker carrying the unexpanded shorthand;
/// computed-style resolution substitutes `var()` first, re-expands,
/// and picks the longhand out. The marker still occupies each
/// longhand's cascade slot, so the shorthand wins/loses as a unit
/// and an invalid substitution unsets every longhand.
pub const PENDING_SHORTHAND_FN: &str = "__veyra-pending-shorthand";

/// Split a pending-shorthand marker into (shorthand name,
/// unexpanded value); `None` for any other value.
pub fn pending_shorthand_parts(value: &CssValue) -> Option<(&str, &CssValue)> {
    if let CssValue::Function(name, args) = value {
        if name == PENDING_SHORTHAND_FN {
            if let [CssValue::Keyword(shorthand), original] = args.as_slice() {
                return Some((shorthand.as_str(), original));
            }
        }
    }
    None
}

/// Expand a shorthand declaration into longhands (or return the
/// declaration unchanged when it is not a shorthand).
pub fn expand_shorthand(decl: &Declaration) -> Vec<Declaration> {
    let name = decl.property.to_ascii_lowercase();
    if !is_shorthand(&name) {
        // M265: animation/transition longhands keep their raw
        // comma-list text (see `is_animation_longhand`).
        if is_animation_longhand(&name) && !contains_var(&decl.value) {
            let mut out = decl.clone();
            out.value = CssValue::Keyword(decl.raw_value.trim().to_string());
            return vec![out];
        }
        return vec![decl.clone()];
    }
    // CSS-wide keywords apply to every longhand (`border: inherit`
    // inherits width, style AND colour).
    if matches!(decl.value, CssValue::Initial | CssValue::Inherit | CssValue::Unset) {
        return shorthand_longhands(&name)
            .iter()
            .map(|p| make_decl(p.clone(), decl.value.clone(), decl))
            .collect();
    }
    // Pending substitution: defer expansion to computed-value time.
    if contains_var(&decl.value) {
        let marker = CssValue::Function(
            PENDING_SHORTHAND_FN.to_string(),
            vec![CssValue::Keyword(name.clone()), decl.value.clone()],
        );
        return shorthand_longhands(&name)
            .iter()
            .map(|p| make_decl(p.clone(), marker.clone(), decl))
            .collect();
    }
    match name.as_str() {
        "margin" | "padding" => {
            let comps = components(&decl.value);
            // M205 (A200-H25): one bad component invalidates the
            // whole shorthand (`margin: 1px red` sets nothing, it
            // does not set top/bottom and drop the sides).
            let valid = comps.iter().all(|c| {
                is_length_or_pct(c)
                    || (name == "margin" && matches!(c, CssValue::Keyword(k) if k == "auto"))
            });
            if comps.is_empty() || comps.len() > 4 || !valid {
                return Vec::new();
            }
            let (top, right, bottom, left) = match comps.len() {
                1 => (comps[0].clone(), comps[0].clone(), comps[0].clone(), comps[0].clone()),
                2 => (comps[0].clone(), comps[1].clone(), comps[0].clone(), comps[1].clone()),
                3 => (comps[0].clone(), comps[1].clone(), comps[2].clone(), comps[1].clone()),
                _ => (comps[0].clone(), comps[1].clone(), comps[2].clone(), comps[3].clone()),
            };
            let (t, r, b, l) = if name == "margin" {
                (PropertyId::MarginTop, PropertyId::MarginRight, PropertyId::MarginBottom, PropertyId::MarginLeft)
            } else {
                (PropertyId::PaddingTop, PropertyId::PaddingRight, PropertyId::PaddingBottom, PropertyId::PaddingLeft)
            };
            vec![
                make_decl(t, top, decl),
                make_decl(r, right, decl),
                make_decl(b, bottom, decl),
                make_decl(l, left, decl),
            ]
        }
        "border" => {
            // M205 (A200-H25): the shorthand resets every longhand
            // it does not mention (`border: 1px` after
            // `border-style: solid` is style:none, not solid), and
            // an unrecognised or duplicated component invalidates
            // the whole declaration instead of half-applying it.
            let comps = components(&decl.value);
            let mut width: Option<CssValue> = None;
            let mut style: Option<CssValue> = None;
            let mut color: Option<CssValue> = None;
            for c in &comps {
                let slot = if let Some(w) = border_width_value(c) {
                    width.replace(w)
                } else if let Some(s) = border_style_keyword(c) {
                    style.replace(CssValue::Keyword(s.to_string()))
                } else if is_color_value(c) {
                    color.replace(c.clone())
                } else {
                    return Vec::new();
                };
                if slot.is_some() {
                    return Vec::new(); // duplicated component kind
                }
            }
            vec![
                make_decl(PropertyId::BorderWidth, width.unwrap_or_else(|| PropertyId::BorderWidth.initial_value()), decl),
                make_decl(PropertyId::BorderStyle, style.unwrap_or_else(|| PropertyId::BorderStyle.initial_value()), decl),
                make_decl(PropertyId::BorderColor, color.unwrap_or_else(|| PropertyId::BorderColor.initial_value()), decl),
            ]
        }
        "background" => {
            // M205 (A200-H25): reset colour and image when the
            // shorthand does not mention them (`background: url(x)`
            // clears an earlier background-color, and vice versa).
            // Other layers (repeat/position/size) have no longhand
            // model yet; the original declaration is kept for them.
            let comps = components(&decl.value);
            let mut color: Option<CssValue> = None;
            let mut image: Option<CssValue> = None;
            for c in &comps {
                if color.is_none() && is_color_value(c) {
                    color = Some(c.clone());
                } else if image.is_none() && matches!(c, CssValue::Url(_)) {
                    image = Some(c.clone());
                } else if matches!(c, CssValue::Keyword(k) if k == "none") && image.is_none() {
                    image = Some(c.clone());
                }
            }
            vec![
                make_decl(PropertyId::BackgroundColor, color.unwrap_or_else(|| PropertyId::BackgroundColor.initial_value()), decl),
                make_decl(PropertyId::BackgroundImage, image.unwrap_or_else(|| PropertyId::BackgroundImage.initial_value()), decl),
                decl.clone(),
            ]
        }
        "font" => {
            let comps = components(&decl.value);
            let mut style: Option<CssValue> = None;
            let mut weight: Option<CssValue> = None;
            let mut size: Option<CssValue> = None;
            let mut line_height: Option<CssValue> = None;
            let mut family_start = comps.len();
            let mut i = 0;
            while i < comps.len() {
                let c = &comps[i];
                if let CssValue::Keyword(k) = c {
                    if k == "/" {
                        if i + 1 < comps.len() {
                            line_height = Some(comps[i + 1].clone());
                            i += 2;
                            family_start = i;
                            continue;
                        }
                    }
                    if style.is_none() && matches!(k.as_str(), "italic" | "oblique" | "normal") && size.is_none() {
                        // "normal" before size is ambiguous; treat as style only
                        // when it is the first component and not the size.
                        if k != "normal" || i == 0 {
                            style = Some(c.clone());
                            i += 1;
                            continue;
                        }
                    }
                    if weight.is_none() && is_font_weight_keyword(k) {
                        weight = Some(font_weight_value(c));
                        i += 1;
                        continue;
                    }
                    if is_font_size_keyword(k) {
                        size = Some(c.clone());
                        i += 1;
                        continue;
                    }
                }
                if let CssValue::Number(n) = c {
                    if weight.is_none() && (1.0..=1000.0).contains(n) && size.is_none() {
                        weight = Some(c.clone());
                        i += 1;
                        continue;
                    }
                }
                if size.is_none() && matches!(c, CssValue::Length(..) | CssValue::Percentage(_)) {
                    size = Some(c.clone());
                    i += 1;
                    // Do not break: a `/line-height` may follow, then family.
                    continue;
                }
                if size.is_some() {
                    // After the size, only `/line-height` is expected here;
                    // anything else starts the family list.
                    family_start = i;
                    break;
                }
                // Anything else starts the family list.
                family_start = i;
                break;
            }
            let Some(size) = size else {
                return vec![decl.clone()];
            };
            if family_start >= comps.len() {
                return vec![decl.clone()];
            }
            let family_vals = comps[family_start..].to_vec();
            let family = if family_vals.len() == 1 {
                family_vals.into_iter().next().unwrap()
            } else {
                CssValue::List(family_vals)
            };
            vec![
                make_decl(PropertyId::FontStyle, style.unwrap_or_else(|| PropertyId::FontStyle.initial_value()), decl),
                make_decl(PropertyId::FontWeight, weight.unwrap_or_else(|| PropertyId::FontWeight.initial_value()), decl),
                make_decl(PropertyId::FontSize, size, decl),
                make_decl(PropertyId::LineHeight, line_height.unwrap_or_else(|| PropertyId::LineHeight.initial_value()), decl),
                make_decl(PropertyId::FontFamily, family, decl),
            ]
        }
        "flex" => {
            // flex: none | auto | <grow> [<shrink>] [<basis>] — per spec,
            // a bare number means basis 0% (not auto).
            let comps = components(&decl.value);
            if comps.len() > 3 {
                return Vec::new(); // unparseable → drop
            }
            if comps.len() == 1 {
                if let CssValue::Keyword(k) = &comps[0] {
                    if k == "none" {
                        return vec![
                            make_decl(PropertyId::FlexGrow, CssValue::Number(0.0), decl),
                            make_decl(PropertyId::FlexShrink, CssValue::Number(0.0), decl),
                            make_decl(PropertyId::FlexBasis, CssValue::Keyword("auto".to_string()), decl),
                        ];
                    }
                    if k == "auto" {
                        return vec![
                            make_decl(PropertyId::FlexGrow, CssValue::Number(1.0), decl),
                            make_decl(PropertyId::FlexShrink, CssValue::Number(1.0), decl),
                            make_decl(PropertyId::FlexBasis, CssValue::Keyword("auto".to_string()), decl),
                        ];
                    }
                }
            }
            let mut grow: Option<CssValue> = None;
            let mut shrink: Option<CssValue> = None;
            let mut basis: Option<CssValue> = None;
            for c in &comps {
                match c {
                    CssValue::Number(_) if grow.is_none() => grow = Some(c.clone()),
                    CssValue::Number(_) if shrink.is_none() => shrink = Some(c.clone()),
                    CssValue::Length(..) | CssValue::Percentage(_) => {
                        if basis.is_none() {
                            basis = Some(c.clone());
                        } else {
                            return Vec::new();
                        }
                    }
                    CssValue::Keyword(k)
                        if matches!(k.as_str(), "auto" | "content" | "min-content" | "max-content" | "fit-content") =>
                    {
                        if basis.is_none() {
                            basis = Some(c.clone());
                        } else {
                            return Vec::new();
                        }
                    }
                    _ => return Vec::new(),
                }
            }
            let grow = grow.unwrap_or_else(|| CssValue::Number(0.0));
            let shrink = shrink.unwrap_or_else(|| CssValue::Number(1.0));
            // Bare grow (and grow+shrink) without a basis → basis 0%.
            let basis = basis.unwrap_or_else(|| CssValue::Length(0.0, LengthUnit::Px));
            vec![
                make_decl(PropertyId::FlexGrow, grow, decl),
                make_decl(PropertyId::FlexShrink, shrink, decl),
                make_decl(PropertyId::FlexBasis, basis, decl),
            ]
        }
        "flex-flow" => {
            // flex-flow: <flex-direction> || <flex-wrap> — at most
            // one of each; an unknown component drops the whole
            // declaration (CSS error handling: not half-applied).
            let comps = components(&decl.value);
            if comps.is_empty() || comps.len() > 2 {
                return Vec::new();
            }
            let mut direction: Option<CssValue> = None;
            let mut wrap: Option<CssValue> = None;
            for c in &comps {
                if let CssValue::Keyword(k) = c {
                    if matches!(k.as_str(), "row" | "row-reverse" | "column" | "column-reverse") {
                        if direction.is_some() {
                            return Vec::new();
                        }
                        direction = Some(c.clone());
                        continue;
                    }
                    if matches!(k.as_str(), "nowrap" | "wrap" | "wrap-reverse") {
                        if wrap.is_some() {
                            return Vec::new();
                        }
                        wrap = Some(c.clone());
                        continue;
                    }
                }
                return Vec::new();
            }
            // M205 (A200-H25): reset the unmentioned half
            // (`flex-flow: wrap` is direction:row, not whatever
            // flex-direction said earlier).
            vec![
                make_decl(PropertyId::FlexDirection, direction.unwrap_or_else(|| PropertyId::FlexDirection.initial_value()), decl),
                make_decl(PropertyId::FlexWrap, wrap.unwrap_or_else(|| PropertyId::FlexWrap.initial_value()), decl),
            ]
        }
        "grid-column" | "grid-row" => {
            // grid-column: <start> [ / <end> ]; a line is `auto`, a
            // line number, or `span N`. One component → end is auto.
            let comps = components(&decl.value);
            let (start_prop, end_prop) = if name == "grid-column" {
                (PropertyId::GridColumnStart, PropertyId::GridColumnEnd)
            } else {
                (PropertyId::GridRowStart, PropertyId::GridRowEnd)
            };
            let parse_line = |parts: &[CssValue]| -> Option<CssValue> {
                match parts {
                    [CssValue::Keyword(k)] if k == "auto" => {
                        Some(CssValue::Keyword("auto".to_string()))
                    }
                    [CssValue::Number(n)] if n.fract() == 0.0 && *n != 0.0 => {
                        Some(CssValue::Number(*n))
                    }
                    [CssValue::Keyword(k), CssValue::Number(n)]
                        if k == "span" && n.fract() == 0.0 && *n > 0.0 =>
                    {
                        Some(CssValue::List(vec![
                            CssValue::Keyword("span".to_string()),
                            CssValue::Number(*n),
                        ]))
                    }
                    _ => None,
                }
            };
            // Split on the "/" keyword (the value parser keeps it as
            // Keyword("/"); see the `font` shorthand for the same).
            let slash = comps
                .iter()
                .position(|c| matches!(c, CssValue::Keyword(k) if k == "/"));
            let (start_parts, end_parts): (&[CssValue], Option<&[CssValue]>) = match slash {
                Some(i) => (&comps[..i], Some(&comps[i + 1..])),
                None => (&comps[..], None),
            };
            let Some(start) = parse_line(start_parts) else {
                return Vec::new();
            };
            let end = match end_parts {
                Some(parts) => match parse_line(parts) {
                    Some(e) => e,
                    None => return Vec::new(),
                },
                None => CssValue::Keyword("auto".to_string()),
            };
            vec![
                make_decl(start_prop, start, decl),
                make_decl(end_prop, end, decl),
            ]
        }
        "gap" => {
            let comps = components(&decl.value);
            if comps.is_empty() || comps.len() > 2 {
                return Vec::new();
            }
            if !comps.iter().all(|c| is_length_or_pct(c)) {
                return Vec::new();
            }
            let row = comps[0].clone();
            let col = if comps.len() == 2 { comps[1].clone() } else { row.clone() };
            vec![
                make_decl(PropertyId::RowGap, row, decl),
                make_decl(PropertyId::ColumnGap, col, decl),
            ]
        }
        "overflow" => {
            let comps = components(&decl.value);
            if comps.is_empty() || comps.len() > 2 {
                return Vec::new();
            }
            if !comps.iter().all(|c| {
                is_keyword_in(c, &["visible", "hidden", "scroll", "auto", "clip"])
            }) {
                return Vec::new();
            }
            let x = comps[0].clone();
            let y = if comps.len() == 2 { comps[1].clone() } else { x.clone() };
            vec![
                make_decl(PropertyId::OverflowX, x, decl),
                make_decl(PropertyId::OverflowY, y, decl),
            ]
        }
        "border-radius" => {
            // Elliptical radii (`10px / 20px`) are NOT parsed in M4:
            // the declaration is dropped (documented in
            // docs/PAINT_EVALUATION.md). Single-value radii expand
            // 1–4 values in the usual TL TR BR BL order.
            let comps = components(&decl.value);
            if comps.is_empty()
                || comps.len() > 4
                || comps.iter().any(|c| matches!(c, CssValue::Keyword(k) if k == "/"))
                || !comps.iter().all(|c| is_length_or_pct(c))
            {
                return Vec::new();
            }
            let (tl, tr, br, bl) = match comps.len() {
                1 => (comps[0].clone(), comps[0].clone(), comps[0].clone(), comps[0].clone()),
                2 => (comps[0].clone(), comps[1].clone(), comps[0].clone(), comps[1].clone()),
                3 => (comps[0].clone(), comps[1].clone(), comps[2].clone(), comps[1].clone()),
                _ => (comps[0].clone(), comps[1].clone(), comps[2].clone(), comps[3].clone()),
            };
            vec![
                make_decl(PropertyId::BorderTopLeftRadius, tl, decl),
                make_decl(PropertyId::BorderTopRightRadius, tr, decl),
                make_decl(PropertyId::BorderBottomRightRadius, br, decl),
                make_decl(PropertyId::BorderBottomLeftRadius, bl, decl),
            ]
        }
        "container" => {
            // M223: `container: <name> / <type>`, `container:
            // <type>`, or `container: <name>` (type resets to
            // normal). The slash arrives inside the raw value;
            // components() splits on whitespace only, so parse
            // the raw text.
            let raw = decl.raw_value.trim().to_ascii_lowercase();
            let (name_part, type_part) = match raw.split_once('/') {
                Some((n, t)) => (n.trim().to_string(), t.trim().to_string()),
                None => {
                    if matches!(raw.as_str(), "normal" | "inline-size" | "size") {
                        ("none".to_string(), raw.clone())
                    } else {
                        (raw.clone(), "normal".to_string())
                    }
                }
            };
            if !matches!(type_part.as_str(), "normal" | "inline-size" | "size")
                || name_part.is_empty()
            {
                return Vec::new();
            }
            vec![
                make_decl(
                    PropertyId::ContainerName,
                    CssValue::Keyword(name_part),
                    decl,
                ),
                make_decl(
                    PropertyId::ContainerType,
                    CssValue::Keyword(type_part),
                    decl,
                ),
            ]
        }
        "animation" => expand_animation_shorthand(decl),
        "transition" => expand_transition_shorthand(decl),
        _ => vec![decl.clone()],
    }
}

/// M265: split a comma list at paren depth 0
/// (`cubic-bezier(0, 0, 1, 1)` stays one item).
fn split_top_commas(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for c in raw.chars() {
        match c {
            '(' => {
                depth += 1;
                cur.push(c);
            }
            ')' => {
                depth -= 1;
                cur.push(c);
            }
            ',' if depth == 0 => {
                out.push(cur.trim().to_string());
                cur = String::new();
            }
            _ => cur.push(c),
        }
    }
    out.push(cur.trim().to_string());
    out
}

/// M265: whitespace tokens, keeping `fn(...)` groups whole.
fn shorthand_tokens(item: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for c in item.chars() {
        match c {
            '(' => {
                depth += 1;
                cur.push(c);
            }
            ')' => {
                depth -= 1;
                cur.push(c);
            }
            c if c.is_whitespace() && depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// M265: a `<time>` token (`1s`, `200ms`, `-0.5s`, bare `0`
/// is NOT a time in the shorthand grammar).
fn parse_time_token(tok: &str) -> Option<f64> {
    let lower = tok.to_ascii_lowercase();
    if let Some(ms) = lower.strip_suffix("ms") {
        ms.parse::<f64>().ok()
    } else if let Some(s) = lower.strip_suffix('s') {
        s.parse::<f64>().ok().map(|v| v * 1000.0)
    } else {
        None
    }
}

fn is_timing_token(lower: &str) -> bool {
    matches!(
        lower,
        "linear" | "ease" | "ease-in" | "ease-out" | "ease-in-out" | "step-start"
            | "step-end"
    ) || lower.starts_with("cubic-bezier(")
        || lower.starts_with("steps(")
}

/// M265: `animation` shorthand → the eight longhands, each
/// a comma list in item order. First `<time>` is duration,
/// second is delay; unmentioned components reset to initial
/// (shorthand reset semantics). An unparseable item drops
/// the whole declaration.
fn expand_animation_shorthand(decl: &Declaration) -> Vec<Declaration> {
    let items = split_top_commas(&decl.raw_value);
    let mut names = Vec::new();
    let mut durations = Vec::new();
    let mut timings = Vec::new();
    let mut delays = Vec::new();
    let mut iterations = Vec::new();
    let mut directions = Vec::new();
    let mut fills = Vec::new();
    let mut states = Vec::new();
    for item in &items {
        if item.is_empty() {
            return Vec::new();
        }
        let mut name: Option<String> = None;
        let mut duration: Option<String> = None;
        let mut timing: Option<String> = None;
        let mut delay: Option<String> = None;
        let mut iteration: Option<String> = None;
        let mut direction: Option<String> = None;
        let mut fill: Option<String> = None;
        let mut state: Option<String> = None;
        for tok in shorthand_tokens(item) {
            let lower = tok.to_ascii_lowercase();
            let slot = if parse_time_token(&tok).is_some() {
                if duration.is_none() {
                    if parse_time_token(&tok).unwrap() < 0.0 {
                        return Vec::new(); // negative duration
                    }
                    duration.replace(tok.clone())
                } else if delay.is_none() {
                    delay.replace(tok.clone())
                } else {
                    return Vec::new();
                }
            } else if is_timing_token(&lower) {
                timing.replace(lower)
            } else if lower == "infinite" || lower.parse::<f64>().is_ok() {
                if lower.parse::<f64>().is_ok_and(|n| n < 0.0) {
                    return Vec::new();
                }
                iteration.replace(lower)
            } else if matches!(lower.as_str(), "normal" | "reverse" | "alternate" | "alternate-reverse") {
                direction.replace(lower)
            } else if matches!(lower.as_str(), "forwards" | "backwards" | "both") {
                fill.replace(lower)
            } else if matches!(lower.as_str(), "running" | "paused") {
                state.replace(lower)
            } else if lower == "none" {
                // `none` is the name unless a name is already
                // present, when it is the fill mode.
                if name.is_none() {
                    name.replace(lower)
                } else {
                    fill.replace(lower)
                }
            } else if tok.starts_with('"') || tok.starts_with('\'') {
                name.replace(tok.trim_matches(|c| c == '"' || c == '\'').to_string())
            } else {
                // A custom ident: the animation name.
                name.replace(tok.clone())
            };
            if slot.is_some() {
                return Vec::new(); // duplicated component kind
            }
        }
        names.push(name.unwrap_or_else(|| "none".to_string()));
        durations.push(duration.unwrap_or_else(|| "0s".to_string()));
        timings.push(timing.unwrap_or_else(|| "ease".to_string()));
        delays.push(delay.unwrap_or_else(|| "0s".to_string()));
        iterations.push(iteration.unwrap_or_else(|| "1".to_string()));
        directions.push(direction.unwrap_or_else(|| "normal".to_string()));
        fills.push(fill.unwrap_or_else(|| "none".to_string()));
        states.push(state.unwrap_or_else(|| "running".to_string()));
    }
    let join = |v: Vec<String>| CssValue::Keyword(v.join(", "));
    vec![
        make_decl(PropertyId::AnimationName, join(names), decl),
        make_decl(PropertyId::AnimationDuration, join(durations), decl),
        make_decl(PropertyId::AnimationTimingFunction, join(timings), decl),
        make_decl(PropertyId::AnimationDelay, join(delays), decl),
        make_decl(PropertyId::AnimationIterationCount, join(iterations), decl),
        make_decl(PropertyId::AnimationDirection, join(directions), decl),
        make_decl(PropertyId::AnimationFillMode, join(fills), decl),
        make_decl(PropertyId::AnimationPlayState, join(states), decl),
    ]
}

/// M265: `transition` shorthand → the four longhands.
/// First `<time>` duration, second delay; a bare ident is
/// the property (`all`/`none`/property name).
fn expand_transition_shorthand(decl: &Declaration) -> Vec<Declaration> {
    let items = split_top_commas(&decl.raw_value);
    let mut props = Vec::new();
    let mut durations = Vec::new();
    let mut timings = Vec::new();
    let mut delays = Vec::new();
    for item in &items {
        if item.is_empty() {
            return Vec::new();
        }
        let mut prop: Option<String> = None;
        let mut duration: Option<String> = None;
        let mut timing: Option<String> = None;
        let mut delay: Option<String> = None;
        for tok in shorthand_tokens(item) {
            let lower = tok.to_ascii_lowercase();
            let slot = if parse_time_token(&tok).is_some() {
                if duration.is_none() {
                    if parse_time_token(&tok).unwrap() < 0.0 {
                        return Vec::new();
                    }
                    duration.replace(tok.clone())
                } else if delay.is_none() {
                    delay.replace(tok.clone())
                } else {
                    return Vec::new();
                }
            } else if is_timing_token(&lower) {
                timing.replace(lower)
            } else {
                prop.replace(lower)
            };
            if slot.is_some() {
                return Vec::new();
            }
        }
        props.push(prop.unwrap_or_else(|| "all".to_string()));
        durations.push(duration.unwrap_or_else(|| "0s".to_string()));
        timings.push(timing.unwrap_or_else(|| "ease".to_string()));
        delays.push(delay.unwrap_or_else(|| "0s".to_string()));
    }
    let join = |v: Vec<String>| CssValue::Keyword(v.join(", "));
    vec![
        make_decl(PropertyId::TransitionProperty, join(props), decl),
        make_decl(PropertyId::TransitionDuration, join(durations), decl),
        make_decl(PropertyId::TransitionTimingFunction, join(timings), decl),
        make_decl(PropertyId::TransitionDelay, join(delays), decl),
    ]
}

fn border_width_value(c: &CssValue) -> Option<CssValue> {
    match c {
        CssValue::Length(..) => Some(c.clone()),
        CssValue::Keyword(k) if matches!(k.as_str(), "thin" | "medium" | "thick") => Some(c.clone()),
        // M87: a well-formed calc is a border width — but ONLY
        // a pure <length> one. Border widths never accept
        // percentages, and `border_width()` resolves with
        // `pct_base: None`, so a `%` calc would silently
        // resolve to 0; reject it at validation instead.
        CssValue::Function(name, args) if name == "calc" => {
            if matches!(calc_type(args), Some(CalcType::Length)) {
                Some(c.clone())
            } else {
                None
            }
        }
        _ => None,
    }
}

fn border_style_keyword(c: &CssValue) -> Option<&str> {
    match c {
        CssValue::Keyword(k) if matches!(
            k.as_str(),
            "none" | "hidden" | "dotted" | "dashed" | "solid" | "double" | "groove" | "ridge" | "inset" | "outset"
        ) => Some(k.as_str()),
        _ => None,
    }
}

fn is_color_value(c: &CssValue) -> bool {
    matches!(c, CssValue::Color(_))
        || matches!(c, CssValue::Keyword(k) if k == "transparent" || k == "currentcolor")
}

fn is_font_weight_keyword(k: &str) -> bool {
    matches!(k, "normal" | "bold" | "bolder" | "lighter")
        || k.parse::<u32>().map(|n| (1..=1000).contains(&n)).unwrap_or(false)
}

fn font_weight_value(c: &CssValue) -> CssValue {
    match c {
        CssValue::Keyword(k) if k == "normal" => CssValue::Number(400.0),
        CssValue::Keyword(k) if k == "bold" => CssValue::Number(700.0),
        other => other.clone(),
    }
}

fn is_font_size_keyword(k: &str) -> bool {
    matches!(
        k,
        "xx-small" | "x-small" | "small" | "medium" | "large" | "x-large" | "xx-large" | "xxx-large" | "smaller" | "larger"
    )
}

fn is_length_or_pct(v: &CssValue) -> bool {
    // A unitless zero is a valid <length> (CSS Values 4 §5.1.1).
    // `fr` is NOT a length: it is only valid inside grid track
    // lists, so a bare `width: 1fr` must fail validation here.
    if is_fr(v) {
        return false;
    }
    // M87: a well-formed calc() is a <length-percentage> —
    // this one arm admits calc for every property whose
    // validator accepts lengths (Width/Height, margins,
    // paddings, offsets, LineHeight, TransformOrigin,
    // FontSize, gaps, radii, grid minmax args).
    if let CssValue::Function(name, args) = v {
        if name == "calc" {
            // M266: anchor()/anchor-size() inside calc() are
            // only valid where the property arm opts in (see
            // `is_anchor_length`); the generic length check
            // must not admit them everywhere.
            if contains_anchor_fn(v, "anchor") || contains_anchor_fn(v, "anchor-size") {
                return false;
            }
            return calc_is_length_percentage(args);
        }
    }
    // M200 A200-H26: only real length units, finite values.
    match v {
        CssValue::Length(n, u) => n.is_finite() && !matches!(u, LengthUnit::Other(_)),
        CssValue::Percentage(n) => n.is_finite(),
        CssValue::Number(n) => *n == 0.0,
        _ => false,
    }
}

/// `1fr` / `2.5fr`: a flexible track length (CSS Grid §7.2).
fn is_fr(v: &CssValue) -> bool {
    matches!(v, CssValue::Length(n, LengthUnit::Other(u)) if u == "fr" && *n >= 0.0)
}

fn fr_value(v: &CssValue) -> Option<f64> {
    match v {
        CssValue::Length(n, LengthUnit::Other(u)) if u == "fr" && *n >= 0.0 => Some(*n),
        _ => None,
    }
}

/// One track size (CSS Grid §7.2): length, %, `auto`, `fr`, or
/// `minmax()`. `minmax` minima are length/%/auto/min-content/
/// max-content; maxima add `fr`.
fn is_track_size(v: &CssValue) -> bool {
    match v {
        CssValue::Keyword(k) => k == "auto",
        // Any non-negative length (incl. `fr`) or percentage.
        CssValue::Length(n, _) => *n >= 0.0,
        CssValue::Percentage(p) => *p >= 0.0,
        CssValue::Function(name, args) if name == "minmax" => {
            args.len() == 2
                && (is_length_or_pct(&args[0])
                    || is_keyword_in(&args[0], &["auto", "min-content", "max-content"]))
                && (is_length_or_pct(&args[1])
                    || fr_value(&args[1]).is_some()
                    || is_keyword_in(&args[1], &["auto", "min-content", "max-content"]))
        }
        _ => false,
    }
}

/// A track list (CSS Grid §7.2): `none`, one track size, or a list
/// of track sizes / `repeat()` functions.
fn is_track_list(v: &CssValue) -> bool {
    match v {
        CssValue::Keyword(k) => k == "none",
        CssValue::List(items) => {
            !items.is_empty() && items.iter().all(|c| is_track_size(c) || is_repeat(c))
        }
        single => is_track_size(single) || is_repeat(single),
    }
}

/// `repeat(<count>, <track>...)` with a fixed count or
/// auto-fill/auto-fit (CSS Grid §7.2.3).
fn is_repeat(v: &CssValue) -> bool {
    match v {
        CssValue::Function(name, args) if name == "repeat" => {
            if args.len() < 2 {
                return false;
            }
            let count_ok = match &args[0] {
                CssValue::Number(n) => n.fract() == 0.0 && *n >= 1.0 && *n <= 1000.0,
                CssValue::Keyword(k) => k == "auto-fill" || k == "auto-fit",
                _ => false,
            };
            count_ok && args[1..].iter().all(is_track_size)
        }
        _ => false,
    }
}

/// One grid line (CSS Grid §8.3): `auto`, an integer line number
/// (non-zero), or `span N`.
fn is_grid_line(v: &CssValue) -> bool {
    match v {
        CssValue::Keyword(k) => k == "auto",
        CssValue::Number(n) => n.fract() == 0.0 && *n != 0.0,
        CssValue::List(items) => {
            items.len() == 2
                && is_keyword_in(&items[0], &["span"])
                && matches!(items[1], CssValue::Number(n) if n.fract() == 0.0 && n > 0.0)
        }
        _ => false,
    }
}

/// Is `v` a valid CSS angle (`45deg`, `0.5turn`, `1rad`, unitless 0)?
fn is_angle(v: &CssValue) -> bool {
    match v {
        CssValue::Length(_, LengthUnit::Other(u)) => {
            matches!(u.to_ascii_lowercase().as_str(), "deg" | "grad" | "rad" | "turn")
        }
        CssValue::Number(n) => *n == 0.0,
        _ => false,
    }
}

/// Argument-count/type check for one transform function.
fn transform_args_valid(name: &str, args: &[CssValue]) -> bool {
    let is_len = |v: &CssValue| is_length_or_pct(v);
    let is_num = |v: &CssValue| matches!(v, CssValue::Number(_));
    match name {
        "translate" => (1..=2).contains(&args.len()) && args.iter().all(is_len),
        "translatex" | "translatey" => args.len() == 1 && is_len(&args[0]),
        "scale" => (1..=2).contains(&args.len()) && args.iter().all(is_num),
        "scalex" | "scaley" => args.len() == 1 && is_num(&args[0]),
        "rotate" | "skewx" | "skewy" => args.len() == 1 && is_angle(&args[0]),
        "matrix" => args.len() == 6 && args.iter().all(is_num),
        _ => false,
    }
}

fn is_keyword_in(v: &CssValue, allowed: &[&str]) -> bool {
    matches!(v, CssValue::Keyword(k) if allowed.contains(&k.as_str()))
}

/// M266: a `<length-percentage>` that may use the anchor
/// function `which` (`anchor` for inset properties,
/// `anchor-size` for sizing properties), bare or inside
/// `calc()`. The other anchor function is rejected, and a
/// calc() must still type-check with the anchor functions
/// substituted by a dummy length.
fn is_anchor_length(v: &CssValue, which: &str) -> bool {
    let other = if which == "anchor" { "anchor-size" } else { "anchor" };
    if contains_anchor_fn(v, other) {
        return false;
    }
    if !contains_anchor_fn(v, which) {
        return is_length_or_pct(v);
    }
    // Every anchor function present must parse.
    fn all_parse(v: &CssValue, which: &str) -> bool {
        match v {
            CssValue::Function(name, args) => {
                if name == which {
                    if which == "anchor" {
                        parse_anchor_fn(v).is_some()
                    } else {
                        parse_anchor_size_fn(v).is_some()
                    }
                } else {
                    args.iter().all(|a| all_parse(a, which))
                }
            }
            CssValue::List(items) | CssValue::Group(items) => {
                items.iter().all(|a| all_parse(a, which))
            }
            _ => true,
        }
    }
    if !all_parse(v, which) {
        return false;
    }
    match v {
        CssValue::Function(name, _) if name == which => true,
        CssValue::Function(name, _) if name == "calc" => {
            let substituted = substitute_anchor_fns(v, &mut |_| {
                Some(CssValue::Length(0.0, LengthUnit::Px))
            });
            match &substituted {
                CssValue::Function(_, sub_args) => calc_is_length_percentage(sub_args),
                _ => false,
            }
        }
        _ => false,
    }
}

/// Typed validation: a value that fails validation is dropped by the
/// cascade (except custom properties, which are always kept).
/// `var()`, `initial`, `inherit`, `unset` are always valid here —
/// they are resolved later in computed style.
pub fn validate_value(prop: &PropertyId, value: &CssValue) -> bool {
    if matches!(value, CssValue::Var(_) | CssValue::Initial | CssValue::Inherit | CssValue::Unset) {
        return true;
    }
    if let CssValue::Function(name, _) = value {
        if name == "var" {
            return true;
        }
    }
    // M205 (A200-H25): pending-substitution shorthand markers are
    // valid until computed-value time, like var() itself.
    if pending_shorthand_parts(value).is_some() {
        return true;
    }
    if matches!(prop, PropertyId::Custom(_)) {
        return true;
    }
    match prop {
        PropertyId::Display => is_keyword_in(value, &[
            "block", "inline", "inline-block", "none", "flex", "grid", "table",
            "list-item", "contents", "inline-flex", "inline-grid", "table-row",
            "table-cell", "inline-table", "flow-root",
        ]),
        PropertyId::Color | PropertyId::BackgroundColor | PropertyId::BorderColor => {
            is_color_value(value)
        }
        PropertyId::Background => true,
        PropertyId::FontFamily => !matches!(value, CssValue::Keyword(k) if k.is_empty()),
        PropertyId::FontSize => {
            is_length_or_pct(value) || is_keyword_in(value, &[
                "xx-small", "x-small", "small", "medium", "large", "x-large",
                "xx-large", "xxx-large", "smaller", "larger",
            ])
        }
        PropertyId::FontWeight => match value {
            CssValue::Number(n) => (1.0..=1000.0).contains(n),
            _ => is_keyword_in(value, &["normal", "bold", "bolder", "lighter"]),
        },
        PropertyId::FontStyle => is_keyword_in(value, &["normal", "italic", "oblique"]),
        PropertyId::LineHeight => {
            matches!(value, CssValue::Number(_)) || is_length_or_pct(value) || is_keyword_in(value, &["normal"])
        }
        PropertyId::TextAlign => is_keyword_in(value, &["left", "right", "center", "justify", "start", "end"]),
        PropertyId::Width | PropertyId::Height => {
            is_anchor_length(value, "anchor-size")
                || is_keyword_in(value, &["auto", "min-content", "max-content", "fit-content"])
        }
        PropertyId::MarginTop | PropertyId::MarginRight | PropertyId::MarginBottom | PropertyId::MarginLeft => {
            is_length_or_pct(value) || is_keyword_in(value, &["auto"])
        }
        PropertyId::PaddingTop | PropertyId::PaddingRight | PropertyId::PaddingBottom | PropertyId::PaddingLeft => {
            is_length_or_pct(value)
        }
        PropertyId::BorderWidth => border_width_value(value).is_some(),
        PropertyId::BorderStyle => border_style_keyword(value).is_some(),
        PropertyId::Opacity => matches!(value, CssValue::Number(n) if (0.0..=1.0).contains(n)),
        PropertyId::Visibility => is_keyword_in(value, &["visible", "hidden", "collapse"]),
        PropertyId::WhiteSpace => is_keyword_in(value, &["normal", "nowrap", "pre", "pre-wrap", "pre-line", "break-spaces"]),
        // M3 layout properties.
        PropertyId::Position => is_keyword_in(value, &["static", "relative", "absolute", "fixed", "sticky"]),
        PropertyId::Top | PropertyId::Right | PropertyId::Bottom | PropertyId::Left => {
            is_anchor_length(value, "anchor") || is_keyword_in(value, &["auto"])
        }
        PropertyId::Overflow | PropertyId::OverflowX | PropertyId::OverflowY => {
            is_keyword_in(value, &["visible", "hidden", "scroll", "auto", "clip"])
        }
        PropertyId::BoxSizing => is_keyword_in(value, &["content-box", "border-box"]),
        PropertyId::MinWidth | PropertyId::MinHeight => {
            is_anchor_length(value, "anchor-size")
                || is_keyword_in(value, &["auto", "min-content", "max-content", "fit-content"])
        }
        PropertyId::MaxWidth | PropertyId::MaxHeight => {
            is_anchor_length(value, "anchor-size")
                || is_keyword_in(value, &["none", "min-content", "max-content", "fit-content"])
        }
        PropertyId::FlexDirection => {
            is_keyword_in(value, &["row", "row-reverse", "column", "column-reverse"])
        }
        PropertyId::FlexWrap => is_keyword_in(value, &["nowrap", "wrap", "wrap-reverse"]),
        PropertyId::JustifyContent => is_keyword_in(value, &[
            "normal", "flex-start", "flex-end", "center", "space-between", "space-around",
            "space-evenly", "start", "end", "left", "right",
        ]),
        PropertyId::AlignItems => is_keyword_in(value, &[
            "normal", "stretch", "flex-start", "flex-end", "center", "baseline", "start", "end",
        ]),
        PropertyId::AlignContent => is_keyword_in(value, &[
            "normal", "stretch", "flex-start", "flex-end", "center", "space-between",
            "space-around", "space-evenly", "start", "end",
        ]),
        PropertyId::AlignSelf => is_keyword_in(value, &[
            "auto", "normal", "stretch", "flex-start", "flex-end", "center", "baseline", "start", "end",
        ]),
        PropertyId::FlexGrow | PropertyId::FlexShrink => {
            matches!(value, CssValue::Number(n) if *n >= 0.0)
        }
        PropertyId::FlexBasis => {
            is_length_or_pct(value)
                || is_keyword_in(value, &["auto", "content", "min-content", "max-content", "fit-content"])
        }
        PropertyId::Order => matches!(value, CssValue::Number(_)),
        PropertyId::Flex | PropertyId::Gap => true, // expanded before validation in practice; marker fallback
        PropertyId::FlexFlow | PropertyId::GridColumn | PropertyId::GridRow => true, // shorthand markers; expanded before validation
        PropertyId::GridTemplateColumns | PropertyId::GridTemplateRows => is_track_list(value),
        PropertyId::GridAutoColumns | PropertyId::GridAutoRows => {
            // One track size, or a list of them.
            is_track_size(value)
                || matches!(value, CssValue::List(items) if !items.is_empty() && items.iter().all(is_track_size))
        }
        PropertyId::GridAutoFlow => match value {
            CssValue::Keyword(k) => matches!(k.as_str(), "row" | "column" | "dense"),
            CssValue::List(items) => {
                items.len() == 2
                    && is_keyword_in(&items[0], &["row", "column"])
                    && is_keyword_in(&items[1], &["dense"])
            }
            _ => false,
        },
        PropertyId::GridColumnStart | PropertyId::GridColumnEnd
        | PropertyId::GridRowStart | PropertyId::GridRowEnd => is_grid_line(value),
        PropertyId::JustifyItems => is_keyword_in(value, &[
            "normal", "stretch", "start", "end", "center", "flex-start",
            "flex-end", "self-start", "self-end", "left", "right", "baseline",
        ]),
        PropertyId::JustifySelf => {
            is_keyword_in(value, &["auto"])
                || is_keyword_in(value, &[
                    "normal", "stretch", "start", "end", "center", "flex-start",
                    "flex-end", "self-start", "self-end", "left", "right", "baseline",
                ])
        }
        PropertyId::RowGap | PropertyId::ColumnGap => is_length_or_pct(value),
        PropertyId::ZIndex => {
            matches!(value, CssValue::Number(_)) || is_keyword_in(value, &["auto"])
        }
        PropertyId::VerticalAlign => {
            is_length_or_pct(value)
                || is_keyword_in(value, &[
                    "baseline", "sub", "super", "top", "middle", "bottom", "text-top", "text-bottom",
                ])
        }
        // M4 paint properties.
        PropertyId::BackgroundImage => {
            is_keyword_in(value, &["none"]) || matches!(value, CssValue::Url(_))
        }
        PropertyId::BorderRadius
        | PropertyId::BorderTopLeftRadius
        | PropertyId::BorderTopRightRadius
        | PropertyId::BorderBottomRightRadius
        | PropertyId::BorderBottomLeftRadius => is_length_or_pct(value),
        PropertyId::BoxShadow => {
            // `none`, or a list whose components are lengths, a color,
            // or `inset`. (Multiple shadows flatten into one list
            // because the value parser drops commas; paint uses the
            // first shadow only — documented.)
            is_keyword_in(value, &["none"])
                || match value {
                    CssValue::List(items) => items.iter().all(|c| {
                        is_length_or_pct(c)
                            || is_color_value(c)
                            || is_keyword_in(c, &["inset"])
                    }),
                    CssValue::Length(..) | CssValue::Percentage(_) | CssValue::Color(_) => true,
                    _ => false,
                }
        }
        PropertyId::TextShadow => {
            is_keyword_in(value, &["none"])
                || match value {
                    CssValue::List(items) => items
                        .iter()
                        .all(|c| is_length_or_pct(c) || is_color_value(c)),
                    CssValue::Length(..) | CssValue::Percentage(_) | CssValue::Color(_) => true,
                    _ => false,
                }
        }
        PropertyId::Transform => {
            if is_keyword_in(value, &["none"]) {
                return true;
            }
            let fns: &[CssValue] = match value {
                CssValue::Function(_, _) => std::slice::from_ref(value),
                CssValue::List(items) => items,
                _ => return false,
            };
            !fns.is_empty()
                && fns.iter().all(|f| match f {
                    CssValue::Function(name, args) => {
                        matches!(
                            name.as_str(),
                            "translate" | "translatex" | "translatey" | "scale" | "scalex"
                                | "scaley" | "rotate" | "skewx" | "skewy" | "matrix"
                        ) && transform_args_valid(name, args)
                    }
                    _ => false,
                })
        }
        PropertyId::TransformOrigin => match value {
            CssValue::List(items) => {
                !items.is_empty()
                    && items.len() <= 3
                    && items.iter().all(|c| {
                        is_length_or_pct(c)
                            || is_keyword_in(
                                c,
                                &["left", "center", "right", "top", "bottom"],
                            )
                    })
            }
            _ => is_length_or_pct(value)
                || is_keyword_in(value, &["left", "center", "right", "top", "bottom"]),
        },
        PropertyId::ContainerType => {
            is_keyword_in(value, &["normal", "inline-size", "size"])
        }
        PropertyId::ContainerName => match value {
            CssValue::Keyword(k) => {
                !k.is_empty()
                    && k.split_whitespace().all(|n| {
                        !matches!(n, "none" | "and" | "or" | "not" | "style")
                            || n == "none"
                    })
            }
            CssValue::List(items) => {
                !items.is_empty()
                    && items.iter().all(|c| matches!(c, CssValue::Keyword(k) if !k.is_empty()))
            }
            _ => false,
        },
        // M265: animation/transition longhands arrive as raw
        // comma-list text (see `is_animation_longhand`); the
        // JS animation layer validates per item. A non-empty
        // list is accepted here, garbage items are dropped
        // there (never faked into an animation).
        PropertyId::AnimationName
        | PropertyId::AnimationDuration
        | PropertyId::AnimationTimingFunction
        | PropertyId::AnimationDelay
        | PropertyId::AnimationIterationCount
        | PropertyId::AnimationDirection
        | PropertyId::AnimationFillMode
        | PropertyId::AnimationPlayState
        | PropertyId::TransitionProperty
        | PropertyId::TransitionDuration
        | PropertyId::TransitionTimingFunction
        | PropertyId::TransitionDelay => match value {
            CssValue::Keyword(k) => !k.trim().is_empty(),
            CssValue::List(items) => !items.is_empty(),
            CssValue::Length(..) | CssValue::Number(_) | CssValue::Function(..) => true,
            _ => false,
        },
        // M266 anchor positioning properties.
        PropertyId::AnchorName => parse_anchor_name(value).is_some(),
        PropertyId::PositionAnchor => parse_position_anchor(value).is_some(),
        PropertyId::PositionArea => parse_position_area(value).is_some(),
        PropertyId::Custom(_) => true,
        PropertyId::Unknown(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use veyra_css::Stylesheet;

    fn decl(css: &str) -> Declaration {
        let sheet = Stylesheet::parse(&format!("p {{ {css} }}"));
        sheet.style_rules()[0].declarations.declarations[0].clone()
    }

    #[test]
    fn shorthand_margin() {
        let d = decl("margin: 1px 2px 3px 4px;");
        let ex = expand_shorthand(&d);
        assert_eq!(ex.len(), 4);
        assert_eq!(ex[0].property, "margin-top");
        assert_eq!(ex[1].raw_value, "2px");
        assert_eq!(ex[3].raw_value, "4px");
        let d2 = decl("margin: 5px;");
        assert!(expand_shorthand(&d2).iter().all(|x| x.raw_value == "5px"));
        let d3 = decl("margin: 1px 2px;");
        let ex3 = expand_shorthand(&d3);
        assert_eq!(ex3[0].raw_value, "1px");
        assert_eq!(ex3[1].raw_value, "2px");
        assert_eq!(ex3[2].raw_value, "1px");
    }

    #[test]
    fn m265_animation_transition_shorthands() {
        let a = expand_shorthand(&decl("animation: fade 2s linear -0.5s infinite alternate both paused;"));
        assert_eq!(a.len(), 8);
        let get = |ds: &[Declaration], name: &str| {
            ds.iter().find(|d| d.property == name).map(|d| d.raw_value.clone())
        };
        assert_eq!(get(&a, "animation-name").as_deref(), Some("fade"));
        assert_eq!(get(&a, "animation-duration").as_deref(), Some("2s"));
        assert_eq!(get(&a, "animation-delay").as_deref(), Some("-0.5s"));
        assert_eq!(get(&a, "animation-iteration-count").as_deref(), Some("infinite"));
        assert_eq!(get(&a, "animation-fill-mode").as_deref(), Some("both"));
        assert_eq!(get(&a, "animation-play-state").as_deref(), Some("paused"));
        // Unmentioned longhands reset to initial.
        let a2 = expand_shorthand(&decl("animation: fade 1s;"));
        assert_eq!(get(&a2, "animation-delay").as_deref(), Some("0s"));
        assert_eq!(get(&a2, "animation-timing-function").as_deref(), Some("ease"));
        // Negative duration invalidates the whole shorthand.
        assert!(expand_shorthand(&decl("animation: fade -1s;")).is_empty());
        // Comma lists coordinate per item.
        let t = expand_shorthand(&decl("transition: opacity 2s linear, width 1s ease-in 0.5s;"));
        assert_eq!(t.len(), 4);
        assert_eq!(get(&t, "transition-property").as_deref(), Some("opacity, width"));
        assert_eq!(get(&t, "transition-duration").as_deref(), Some("2s, 1s"));
        assert_eq!(get(&t, "transition-delay").as_deref(), Some("0s, 0.5s"));
        assert!(expand_shorthand(&decl("transition: opacity -2s;")).is_empty());
    }

    #[test]
    fn shorthand_border_background_font() {
        let b = expand_shorthand(&decl("border: 1px solid red;"));
        assert_eq!(b.len(), 3);
        let bg = expand_shorthand(&decl("background: red url(a.png);"));
        assert!(bg.iter().any(|d| d.property == "background-color" && d.raw_value == "#ff0000"));
        let f = expand_shorthand(&decl("font: italic bold 12px/1.5 Arial, sans-serif;"));
        assert_eq!(f.len(), 5);
        assert_eq!(f[2].raw_value, "12px");
        assert_eq!(f[3].raw_value, "1.5");
    }

    #[test]
    fn m205_shorthand_reset_and_pending_var() {
        // Reset: unmentioned longhands go to initial.
        let b = expand_shorthand(&decl("border: 1px;"));
        assert_eq!(b.len(), 3);
        assert!(b.iter().any(|d| d.property == "border-style" && d.raw_value == "none"));
        assert!(b.iter().any(|d| d.property == "border-color" && d.raw_value == "currentcolor"));
        let ff = expand_shorthand(&decl("flex-flow: wrap;"));
        assert!(ff.iter().any(|d| d.property == "flex-direction" && d.raw_value == "row"));
        // Invalid component kills the whole shorthand.
        assert!(expand_shorthand(&decl("margin: 1px red;")).is_empty());
        assert!(expand_shorthand(&decl("border: 1px 2px;")).is_empty());
        assert!(expand_shorthand(&decl("border: 1px banana;")).is_empty());
        // CSS-wide keyword reaches every longhand.
        let inh = expand_shorthand(&decl("border: inherit;"));
        assert_eq!(inh.len(), 3);
        assert!(inh.iter().all(|d| d.value == CssValue::Inherit));
        // var() defers: every longhand carries the pending marker.
        let m = expand_shorthand(&decl("margin: var(--m);"));
        assert_eq!(m.len(), 4);
        assert!(m.iter().all(|d| pending_shorthand_parts(&d.value).is_some()));
        assert!(m.iter().all(|d| validate_value(&PropertyId::from_name(&d.property), &d.value)));
    }

    #[test]
    fn validation() {
        assert!(validate_value(&PropertyId::Display, &CssValue::Keyword("block".into())));
        assert!(!validate_value(&PropertyId::Display, &CssValue::Keyword("bogus".into())));
        assert!(!validate_value(&PropertyId::Opacity, &CssValue::Number(2.0)));
        assert!(validate_value(&PropertyId::Opacity, &CssValue::Number(0.5)));
        assert!(!validate_value(&PropertyId::Unknown("x".into()), &CssValue::Keyword("y".into())));
    }

    #[test]
    fn m266_anchor_validation() {
        let v = |css: &str| CssValue::parse(css);
        assert!(validate_value(&PropertyId::AnchorName, &v("--btn")));
        assert!(validate_value(&PropertyId::AnchorName, &v("none")));
        assert!(!validate_value(&PropertyId::AnchorName, &v("btn")));
        assert!(validate_value(&PropertyId::PositionAnchor, &v("--btn")));
        assert!(validate_value(&PropertyId::PositionAnchor, &v("auto")));
        assert!(validate_value(&PropertyId::PositionArea, &v("bottom span-right")));
        assert!(!validate_value(&PropertyId::PositionArea, &v("top bottom")));
        assert!(validate_value(&PropertyId::Top, &v("anchor(--btn bottom)")));
        assert!(validate_value(&PropertyId::Top, &v("calc(anchor(bottom) + 8px)")));
        assert!(!validate_value(&PropertyId::Top, &v("anchor-size(width)")));
        assert!(validate_value(&PropertyId::Width, &v("anchor-size(--btn width)")));
        assert!(!validate_value(&PropertyId::Width, &v("anchor(bottom)")));
        assert!(!validate_value(&PropertyId::MarginTop, &v("anchor(bottom)")));
    }

    #[test]
    fn all_known_slots() {
        // M95: `all_known()` is the slot order, names distinct,
        // and every variant round-trips through `slot()`.
        let all = PropertyId::all_known();
        assert_eq!(all.len(), PropertyId::KNOWN_SLOT_COUNT);
        let mut names = std::collections::HashSet::new();
        for (i, prop) in all.iter().enumerate() {
            assert_eq!(prop.slot(), Some(i), "{prop:?} is not at slot {i}");
            assert!(names.insert(prop.name().to_string()), "duplicate name {}", prop.name());
            // `from_name` round-trips every known name (the
            // shorthand markers map to their longhand variant,
            // e.g. "margin" -> MarginTop — that is the one
            // exception, and it still has a slot).
            let back = PropertyId::from_name(prop.name());
            assert_eq!(back.slot(), Some(i), "from_name({}) lost its slot", prop.name());
        }
        // The shorthand names resolve to a slotted variant too.
        for name in ["margin", "padding", "border", "overflow", "flex", "flex-flow", "gap", "grid-column", "grid-row", "border-radius"] {
            assert!(PropertyId::from_name(name).slot().is_some(), "{name} has no slot");
        }
    }

    #[test]
    fn validation_calc() {
        // M87: a well-formed calc validates wherever a plain
        // length/percentage does; an ill-formed one drops.
        let calc = |s: &str| CssValue::parse(s);
        assert!(validate_value(&PropertyId::Width, &calc("calc(100% - 20px)")));
        assert!(validate_value(&PropertyId::Width, &calc("calc(1px + 1px)")));
        assert!(validate_value(&PropertyId::MarginLeft, &calc("calc(10px * 2)")));
        assert!(validate_value(&PropertyId::FontSize, &calc("calc(16px / 2)")));
        assert!(validate_value(&PropertyId::LineHeight, &calc("calc(1em + 2px)")));
        assert!(validate_value(&PropertyId::BorderWidth, &calc("calc(1px + 1px)")));
        assert!(!validate_value(&PropertyId::Width, &calc("calc(1px +)")));
        assert!(!validate_value(&PropertyId::Width, &calc("calc(10px * 1px)")));
        assert!(!validate_value(&PropertyId::Width, &calc("calc(1px / 0)")));
        assert!(!validate_value(&PropertyId::Width, &calc("calc(100%-20px)")));
        // Border widths never accept percentages — even via calc.
        assert!(!validate_value(&PropertyId::BorderWidth, &calc("calc(100% - 20px)")));
        // `fr` is still not a length, even inside calc.
        assert!(!validate_value(&PropertyId::Width, &calc("calc(1fr + 10px)")));
    }

    #[test]
    fn paint_properties() {
        // border-radius shorthand expansion (TL TR BR BL order).
        let r1 = expand_shorthand(&decl("border-radius: 5px;"));
        assert_eq!(r1.len(), 4);
        assert!(r1.iter().all(|d| d.raw_value == "5px"));
        assert_eq!(r1[0].property, "border-top-left-radius");
        let r2 = expand_shorthand(&decl("border-radius: 1px 2px;"));
        assert_eq!(r2[0].raw_value, "1px");
        assert_eq!(r2[1].raw_value, "2px");
        assert_eq!(r2[2].raw_value, "1px");
        assert_eq!(r2[3].raw_value, "2px");
        let r3 = expand_shorthand(&decl("border-radius: 1px 2px 3px;"));
        assert_eq!(r3[2].raw_value, "3px");
        // Elliptical radii are dropped in M4 (documented).
        assert!(expand_shorthand(&decl("border-radius: 10px / 20px;")).is_empty());
        assert!(expand_shorthand(&decl("border-radius: 1px 2px 3px 4px 5px;")).is_empty());
        // Validation.
        assert!(validate_value(&PropertyId::BorderTopLeftRadius, &CssValue::Length(4.0, LengthUnit::Px)));
        assert!(validate_value(&PropertyId::BorderTopLeftRadius, &CssValue::Percentage(50.0)));
        assert!(!validate_value(&PropertyId::BorderTopLeftRadius, &CssValue::Keyword("auto".into())));
        let shadow = CssValue::parse("2px 2px 4px rgba(0, 0, 0, 0.5)");
        assert!(validate_value(&PropertyId::BoxShadow, &shadow));
        assert!(validate_value(&PropertyId::BoxShadow, &CssValue::Keyword("none".into())));
        assert!(!validate_value(&PropertyId::BoxShadow, &CssValue::Keyword("bogus".into())));
        let tshadow = CssValue::parse("1px 1px 2px black");
        assert!(validate_value(&PropertyId::TextShadow, &tshadow));
        let tf = CssValue::parse("translate(10px, 20px) rotate(45deg)");
        assert!(validate_value(&PropertyId::Transform, &tf));
        let tf2 = CssValue::parse("scale(2) matrix(1, 0, 0, 1, 5, 5)");
        assert!(validate_value(&PropertyId::Transform, &tf2));
        assert!(!validate_value(&PropertyId::Transform, &CssValue::parse("perspective(100px)")));
        assert!(!validate_value(&PropertyId::Transform, &CssValue::parse("rotate(45)")));
        assert!(validate_value(&PropertyId::Transform, &CssValue::Keyword("none".into())));
        let origin = CssValue::parse("left top");
        assert!(validate_value(&PropertyId::TransformOrigin, &origin));
        assert!(!validate_value(&PropertyId::TransformOrigin, &CssValue::Keyword("bogus".into())));
        // Initials + inheritance.
        assert_eq!(PropertyId::BackgroundImage.initial_value().to_css(), "none");
        assert!(!PropertyId::BackgroundImage.is_inherited());
        assert!(validate_value(&PropertyId::BackgroundImage, &CssValue::parse("url(bg.png)")));
        assert!(!validate_value(&PropertyId::BackgroundImage, &CssValue::Keyword("bogus".into())));
        assert_eq!(PropertyId::BorderRadius.initial_value().to_css(), "0px");
        assert_eq!(PropertyId::BoxShadow.initial_value().to_css(), "none");
        assert_eq!(PropertyId::Transform.initial_value().to_css(), "none");
        assert_eq!(PropertyId::TransformOrigin.initial_value().to_css(), "50% 50%");
        assert!(!PropertyId::BorderRadius.is_inherited());
        assert!(!PropertyId::Transform.is_inherited());
        // A full stylesheet with the new properties parses (the CSSOM
        // keeps the shorthand as authored; expansion happens in the
        // cascade, as with margin/flex).
        let sheet = Stylesheet::parse("div { border-radius: 8px; box-shadow: 2px 2px 4px black; transform: rotate(30deg); }");
        assert_eq!(sheet.errors().len(), 0);
        let decls = &sheet.style_rules()[0].declarations.declarations;
        assert!(decls.iter().any(|d| d.property == "border-radius"));
        let radius = decls.iter().find(|d| d.property == "border-radius").unwrap();
        assert!(expand_shorthand(radius).iter().any(|d| d.property == "border-top-left-radius"));
    }

    #[test]
    fn layout_shorthands_and_validation() {
        // flex shorthand
        let f = expand_shorthand(&decl("flex: 2 1 100px;"));
        assert_eq!(f.len(), 3);
        assert_eq!(f[0].property, "flex-grow");
        assert_eq!(f[0].raw_value, "2");
        assert_eq!(f[2].raw_value, "100px");
        let f1 = expand_shorthand(&decl("flex: 1;"));
        assert_eq!(f1[2].raw_value, "0px"); // bare number → basis 0%
        let fnone = expand_shorthand(&decl("flex: none;"));
        assert_eq!(fnone[0].raw_value, "0");
        assert_eq!(fnone[2].raw_value, "auto");
        assert!(expand_shorthand(&decl("flex: 1 2 3 4;")).is_empty());
        // gap / overflow shorthands
        let g = expand_shorthand(&decl("gap: 4px 8px;"));
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].property, "row-gap");
        assert_eq!(g[1].raw_value, "8px");
        let o = expand_shorthand(&decl("overflow: hidden;"));
        assert_eq!(o[0].property, "overflow-x");
        assert_eq!(o[1].property, "overflow-y");
        // validation of the new properties
        assert!(validate_value(&PropertyId::Position, &CssValue::Keyword("absolute".into())));
        assert!(!validate_value(&PropertyId::Position, &CssValue::Keyword("bogus".into())));
        assert!(validate_value(&PropertyId::BoxSizing, &CssValue::Keyword("border-box".into())));
        assert!(validate_value(&PropertyId::FlexDirection, &CssValue::Keyword("column-reverse".into())));
        assert!(!validate_value(&PropertyId::FlexGrow, &CssValue::Number(-1.0)));
        assert!(validate_value(&PropertyId::ZIndex, &CssValue::Keyword("auto".into())));
        assert!(validate_value(&PropertyId::ZIndex, &CssValue::Number(-2.0)));
        assert_eq!(PropertyId::Position.initial_value().to_css(), "static");
        assert_eq!(PropertyId::FlexShrink.initial_value().to_css(), "1");
        assert_eq!(PropertyId::MaxWidth.initial_value().to_css(), "none");
        assert!(!PropertyId::Position.is_inherited());
        assert!(!PropertyId::FlexGrow.is_inherited());
    }

    #[test]
    fn grid_properties_m9() {
        // flex-flow shorthand (A2): direction + wrap, either alone,
        // invalid drops the whole declaration.
        let ff = expand_shorthand(&decl("flex-flow: column wrap;"));
        assert_eq!(ff.len(), 2);
        assert_eq!(ff[0].property, "flex-direction");
        assert_eq!(ff[0].raw_value, "column");
        assert_eq!(ff[1].property, "flex-wrap");
        assert_eq!(ff[1].raw_value, "wrap");
        // M205 (A200-H25): `flex-flow: wrap` also resets direction
        // to its initial `row` — 2 declarations, not 1.
        let fw = expand_shorthand(&decl("flex-flow: wrap;"));
        assert_eq!(fw.len(), 2);
        assert_eq!(fw[0].raw_value, "row");
        let rr = expand_shorthand(&decl("flex-flow: row-reverse nowrap;"));
        assert_eq!(rr[0].raw_value, "row-reverse");
        assert!(expand_shorthand(&decl("flex-flow: banana;")).is_empty());
        assert!(expand_shorthand(&decl("flex-flow: row row;")).is_empty());
        // grid-column / grid-row shorthand (B1).
        let gc = expand_shorthand(&decl("grid-column: 1 / 3;"));
        assert_eq!(gc.len(), 2);
        assert_eq!(gc[0].property, "grid-column-start");
        assert_eq!(gc[0].raw_value, "1");
        assert_eq!(gc[1].property, "grid-column-end");
        assert_eq!(gc[1].raw_value, "3");
        let gs = expand_shorthand(&decl("grid-column: span 2;"));
        assert_eq!(gs[0].raw_value, "span 2");
        assert_eq!(gs[1].raw_value, "auto");
        let gr = expand_shorthand(&decl("grid-row: 2 / span 3;"));
        assert_eq!(gr[0].property, "grid-row-start");
        assert_eq!(gr[1].raw_value, "span 3");
        assert!(expand_shorthand(&decl("grid-column: 0 / 2;")).is_empty());
        assert!(expand_shorthand(&decl("grid-column: 1 / banana;")).is_empty());
        // Track-list validation (B1): fr, minmax, repeat, auto-fill.
        let t1 = CssValue::parse("100px 1fr");
        assert!(validate_value(&PropertyId::GridTemplateColumns, &t1));
        let t2 = CssValue::parse("repeat(3, 1fr)");
        assert!(validate_value(&PropertyId::GridTemplateColumns, &t2));
        let t3 = CssValue::parse("minmax(100px, 1fr) auto");
        assert!(validate_value(&PropertyId::GridTemplateColumns, &t3));
        let t4 = CssValue::parse("repeat(auto-fill, minmax(100px, 1fr))");
        assert!(validate_value(&PropertyId::GridTemplateColumns, &t4));
        assert!(validate_value(&PropertyId::GridTemplateColumns, &CssValue::Keyword("none".into())));
        assert!(!validate_value(&PropertyId::GridTemplateColumns, &CssValue::parse("banana")));
        assert!(!validate_value(&PropertyId::GridTemplateColumns, &CssValue::parse("minmax(1fr, 100px)")));
        assert!(!validate_value(&PropertyId::GridTemplateColumns, &CssValue::parse("repeat(0, 1fr)")));
        // `fr` is only valid inside track lists: a bare width is dropped.
        assert!(!validate_value(&PropertyId::Width, &CssValue::parse("1fr")));
        assert!(validate_value(&PropertyId::Width, &CssValue::parse("100px")));
        // grid-auto-flow: `dense` parses (accepted, recorded) —
        // execution stays sparse (B1, documented).
        assert!(validate_value(&PropertyId::GridAutoFlow, &CssValue::parse("row dense")));
        assert!(validate_value(&PropertyId::GridAutoFlow, &CssValue::Keyword("column".into())));
        assert!(!validate_value(&PropertyId::GridAutoFlow, &CssValue::Keyword("banana".into())));
        // Grid line validation.
        assert!(validate_value(&PropertyId::GridColumnStart, &CssValue::Number(-1.0)));
        assert!(!validate_value(&PropertyId::GridColumnStart, &CssValue::Number(0.0)));
        assert!(validate_value(&PropertyId::GridColumnEnd, &CssValue::parse("span 2")));
        assert!(!validate_value(&PropertyId::GridColumnEnd, &CssValue::parse("span 0")));
        // Justify items/self.
        assert!(validate_value(&PropertyId::JustifyItems, &CssValue::Keyword("stretch".into())));
        assert!(validate_value(&PropertyId::JustifySelf, &CssValue::Keyword("auto".into())));
        assert!(!validate_value(&PropertyId::JustifyItems, &CssValue::Keyword("banana".into())));
        // Initials (all non-inherited).
        assert_eq!(PropertyId::GridTemplateColumns.initial_value().to_css(), "none");
        assert_eq!(PropertyId::GridAutoFlow.initial_value().to_css(), "row");
        assert_eq!(PropertyId::JustifyItems.initial_value().to_css(), "normal");
        assert!(!PropertyId::GridTemplateColumns.is_inherited());
        assert!(!PropertyId::JustifyItems.is_inherited());
    }
}
