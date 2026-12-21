# Veyra Milestone 2 — Implementation Plan (CSS Parser, CSSOM & Style Computation)

Status: in progress (2026-11-06). M1 verified baseline: `cargo test` 63/63 green,
WPT tree-construction 77.8%, 25,000 HTML fuzz iterations, 0 panics.
**Do not rewrite M1. Do not reduce HTML coverage. Do not implement layout/paint/rendering.
No networking for external stylesheets. No dependencies for the new crates
(zero-dependency, like M1) unless a real need is documented — none is expected.**

## Architecture (no circular dependencies)

```
veyra-css   (no DOM dep)  : tokenizer, parser, CSSOM, values, selector AST + parsing, specificity
veyra-style (css + dom)   : selector matching, cascade, inheritance, computed styles,
                            shorthand expansion, custom properties, stylesheet collection,
                            invalidation / StyleEngine
veyra-core  (unchanged API, may add style cache on Tab later only if needed — prefer not)
veyra-engine-api (css + style + core + dom): re-export Css/CssStyle types + Engine style methods
veyra-cli   : `veyra css <file.css>`, `veyra style <file.html>`, `veyra css-fuzz`, CSS benches
```

Workspace members to add in root `Cargo.toml`: `crates/veyra-css`, `crates/veyra-style`.

## veyra-css — public API contract (exact names; keep them)

`lib.rs` re-exports everything below.

### tokenizer.rs
```rust
pub enum Token {
    Ident(String), Function(String), AtKeyword(String),
    Hash { value: String, is_id: bool },
    Str(String), BadString, Url(String), BadUrl,
    Number { value: f64, repr: String },
    Percentage { value: f64 },
    Dimension { value: f64, unit: String },
    Whitespace, Comment(String),
    Delim(char), Colon, Semicolon, Comma,
    LBracket, RBracket, LParen, RParen, LBrace, RBrace, Cdo, Cdc, Eof,
}
pub struct Tokenizer<'a> { /* char cursor over &str, byte/char indices */ }
impl<'a> Tokenizer<'a> {
    pub fn new(input: &'a str) -> Self;
    pub fn next_token(&mut self) -> Token;   // never panics on malformed input
}
pub fn tokenize(input: &str) -> Vec<Token>;  // consumes until Eof (inclusive), skips nothing except nothing — Comment tokens included; parser skips them
```
Rules (CSS Syntax Level 3): ident start = letter/`_`/`-`/non-ASCII/escape;
escapes `\` + 1–6 hex digits + optional whitespace, `\` + any char = that char,
`\` + newline = invalid (ident becomes... treat as Delim/backslash handling per spec:
a lone backslash before newline in ident → the ident ends, backslash is dropped);
invalid code points (0, surrogates, >0x10FFFF) → U+FFFD. Numbers: optional sign,
digits, optional `.`digits, optional exponent `e[+-]?digits` (only if followed by digit).
Strings: `"..."`/`'...'`; unescaped newline → `BadString` (consume to newline, do not
consume the newline); `\` + newline = line continuation (nothing); EOF in string →
`Str` with what was collected. `url(`: after optional whitespace, quoted → `Str` then
expect `)` (bad → `BadUrl`); unquoted → consume until `)`/whitespace, escapes allowed,
`"`/`'`/`(`/non-printable → `BadUrl` (consume to `)` or EOF). Comments `/*...*/`
unterminated → `Comment` to EOF. `<!--` → `Cdo`, `-->` → `Cdc`. `#{`? Hash: `#` +
name-start/escape → `Hash{is_id: name starts with ident-start}` else `Delim('#')`.
`@` + ident → `AtKeyword`, else `Delim('@')`. `+`/`.` followed by digit → number.
`-` followed by ident-start/digit/`--` → ident/number as spec. `<` + `!--` → Cdo.

### value.rs
```rust
#[derive(Debug, Clone, PartialEq)]
pub enum LengthUnit { Px, Em, Rem, Percent, Vw, Vh, Vmin, Vmax, Pt, Pc, In, Cm, Mm, Q, Ch, Ex, Other(String) }
#[derive(Debug, Clone, PartialEq)]
pub struct Color { pub r: u8, pub g: u8, pub b: u8, pub a: f32 } // a in 0.0..=1.0
#[derive(Debug, Clone, PartialEq)]
pub enum CssValue {
    Keyword(String),              // lower-cased ident
    Number(f64), Length(f64, LengthUnit), Percentage(f64),
    Color(Color), Url(String), Str(String),
    Function(String, Vec<CssValue>), // lower-cased name
    List(Vec<CssValue>),          // space-separated component values
    Var(String),                  // --custom-name (from var(--x) / var(--x, fallback) handled in style crate; here Var stores name only when no fallback, else Function("var",..))
    Initial, Inherit, Unset,
}
impl CssValue {
    pub fn parse(input: &str) -> CssValue;              // single component value from a token stream; never panics
    pub fn parse_list(input: &str) -> Vec<CssValue>;    // whitespace/comma separated, commas dropped
    pub fn to_css(&self) -> String;
}
pub fn parse_color(input: &str) -> Option<Color>; // #rgb #rgba #rrggbb #rrggbbaa, named colors (≥30 common: black/white/red/green/blue/yellow/.../transparent), rgb()/rgba()/hsl()/hsla() incl. % and / alpha
pub const NAMED_COLORS: &[(&str, (u8,u8,u8))];
```
`CssValue::parse` must handle: numbers/dimensions/percentages, `#hex` → Color,
strings, `url(...)`, functions (generic → `Function`, `rgb/rgba/hsl/hsla` → `Color`
when parseable, `var(--x)` → `Var(name)`, `var(--x, fallback)` → `Function("var", [Var, fallback])`),
idents → `Keyword` (`initial`/`inherit`/`unset` → the dedicated variants).

### selector.rs (AST + parsing, NO matching here, NO regex)
```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttrOp { Equals, Includes /*~=*/, DashMatch /*|=*/, Prefix /*^=* /, Suffix /*$=*/, Substring /*$=*/ }
#[derive(Debug, Clone, PartialEq)]
pub struct AttrSelector { pub name: String, pub op: Option<AttrOp>, pub value: Option<String>, pub case_insensitive: bool } // `i`/`s` flag after value
#[derive(Debug, Clone, PartialEq)]
pub enum PseudoClass { FirstChild, LastChild, OnlyChild, FirstOfType, LastOfType, NthChild(i32,i32), NthLastChild(i32,i32), NthOfType(i32,i32), Not(Box<CompoundSelector>), Root, Empty }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PseudoElement { Before, After }
#[derive(Debug, Clone, PartialEq)]
pub enum TypeSelector { Universal, Tag(String) } // Tag lower-cased; `*|div` / namespaces: treat `|` in type as unknown → parse error (documented)
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CompoundSelector {
    pub type_selector: Option<TypeSelector>,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub attrs: Vec<AttrSelector>,
    pub pseudo_classes: Vec<PseudoClass>,
    pub pseudo_element: Option<PseudoElement>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combinator { Descendant, Child, AdjacentSibling, GeneralSibling }
#[derive(Debug, Clone, PartialEq)]
pub struct ComplexSelector { pub parts: Vec<(Option<Combinator>, CompoundSelector)> } // first part combinator None
#[derive(Debug, Clone, PartialEq)]
pub struct SelectorList(pub Vec<ComplexSelector>);
impl SelectorList {
    pub fn parse(input: &str) -> Result<SelectorList, CssError>;
    pub fn specificity(&self) -> (u32,u32,u32); // max over complex selectors? No — per ComplexSelector::specificity(); list method returns max
    pub fn to_css(&self) -> String;
}
impl ComplexSelector { pub fn specificity(&self) -> (u32,u32,u32); } // (ids, classes+attrs+pseudo-classes, types+pseudo-elements); :not() adds its argument's specificity; :nth-child adds class-level
pub fn parse_nth(input: &str) -> Option<(i32,i32)>; // "odd"→(2,1) "even"→(2,0) "n"→(1,0) "2n+1"→(2,1) "-n+3"→(-1,3) "5"→(0,5)
```
Selector grammar: comma-separated lists; whitespace = descendant; `>` `+` `~`;
compound = optional type/universal then any number of `#id` `.class` `[attr]`
`:pseudo` (pseudo-element `::before`/`::after` only, must be last; a single-colon
`:before`/`:after` is accepted as legacy alias). Unknown pseudo-class/element →
`Err(CssError)`. Attribute: `[name]`, `[name=val]`, `[name~=val]`, `[name|=val]`,
`[name^=val]`, `[name$=val]`, `[name*=val]`, value ident or string, optional `i`/`s`.
`:not()` takes a single compound selector (no combinators inside — per Selectors 3;
document that Selectors 4 complex `:not()` is not supported).

### parser.rs + stylesheet.rs (CSSOM)
```rust
#[derive(Debug, Clone, PartialEq)]
pub struct Declaration { pub property: String, pub value: CssValue, pub important: bool, pub raw_value: String }
impl Declaration { pub fn to_css(&self) -> String; }
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CssStyleDeclaration { pub declarations: Vec<Declaration> }
impl CssStyleDeclaration {
    pub fn get(&self, property: &str) -> Option<&Declaration>; // last wins
    pub fn set(&mut self, property: &str, value: CssValue, important: bool);
    pub fn remove(&mut self, property: &str) -> bool;
    pub fn to_css(&self) -> String;
}
#[derive(Debug, Clone, PartialEq)]
pub struct StyleRule { pub selectors: SelectorList, pub declarations: CssStyleDeclaration }
#[derive(Debug, Clone, PartialEq)]
pub enum CssRule {
    Style(StyleRule),
    Media { condition: String, rules: Vec<CssRule> },
    Import { url: String, media: String },
    FontFace { declarations: CssStyleDeclaration },
    Supports { condition: String, rules: Vec<CssRule> },
    Unknown { name: String, prelude: String, block: Option<String> }, // skipped safely, kept for serialization
}
impl CssRule { pub fn to_css(&self) -> String; }
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Stylesheet { pub rules: Vec<CssRule> }
impl Stylesheet {
    pub fn parse(input: &str) -> Stylesheet;              // never panics; collects errors
    pub fn errors(&self) -> &[CssError];                  // parse errors encountered (recovery)
    pub fn to_css(&self) -> String;
    pub fn style_rules(&self) -> Vec<&StyleRule>;         // top-level + inside @media/@supports, in source order
}
pub fn parse_inline_style(input: &str) -> CssStyleDeclaration; // declaration-list parse; `!important` allowed
#[derive(Debug, Clone, PartialEq)]
pub struct CssError { pub message: String, pub offset: usize } // offset = byte index approx, best effort
impl std::fmt::Display for CssError { ... }
```
Parser rules: token-stream based, brace-depth aware. A qualified rule = prelude
tokens until `{` (must parse as selector list; if selector parse fails → drop the
whole rule, record error, skip its block) + declaration block until matching `}`.
Declaration = `property : value [!important] ;` — property = ident (custom `--*`
kept verbatim, case preserved for custom props, lower-cased otherwise); value =
component values until `;` or `}`; `!important` = `!` + ident `important`
(case-insensitive, whitespace allowed between `!` and `important`); a declaration
with empty value or missing `:` is dropped with an error. At-rules: `@media`/`@supports`
→ prelude raw text (tokens joined, whitespace-normalized) + nested rule list;
`@import` → `url(...)` or string + optional media list, ends at `;` (no block);
`@font-face` → declaration block; anything else → `Unknown` (consume `;` or a
balanced block, keep prelude/block raw text). `@media` is **parsed, not evaluated**
in M2 — `Media.condition` is stored raw; evaluation is a documented Phase-2 gap.
Unclosed `{` at EOF → rule dropped, error recorded, no panic. `}` stray at top
level → skipped. Nested blocks inside a declaration value (e.g. `background: {`)
→ declaration dropped. Keep source order everywhere.

## veyra-style — public API contract

```rust
// properties.rs
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PropertyId { Display, Color, BackgroundColor, Background, FontFamily, FontSize, FontWeight, FontStyle, LineHeight, TextAlign, Width, Height, MarginTop, MarginRight, MarginBottom, MarginLeft, PaddingTop, PaddingRight, PaddingBottom, PaddingLeft, BorderWidth, BorderStyle, BorderColor, Opacity, Visibility, WhiteSpace, Custom(String), Unknown(String) }
impl PropertyId {
    pub fn from_name(name: &str) -> PropertyId; // lower-cased match; `--*` → Custom; else Unknown
    pub fn name(&self) -> &str;                 // canonical longhand name (Custom → its name)
    pub fn is_inherited(&self) -> bool;         // color, font-*, line-height, text-align, visibility, white-space (+ Custom always inherited)
    pub fn initial_value(&self) -> CssValue;   // per CSS spec defaults, see below
}
pub fn expand_shorthand(decl: &Declaration) -> Vec<Declaration>; // margin/padding (1–4 values), border (width/style/color in any order), background (extract color + url if present; rest kept as `background` Unknown? No — background shorthand expands to background-color (+ background-image as Url value under PropertyId::Unknown("background-image")? Simpler: expand to BackgroundColor when a color is found, and keep a `background` declaration with the raw value for the rest), font (style/weight/size[/line-height]/family in order; missing parts → initial)
pub fn validate_value(prop: &PropertyId, value: &CssValue) -> bool; // typed validation per property (see below)

// matching.rs
pub fn matches_selector(node: &NodeRef, selector: &ComplexSelector) -> bool;
pub fn matches_selector_list(node: &NodeRef, list: &SelectorList) -> bool;
pub fn matches_pseudo_element(node: &NodeRef, selector: &ComplexSelector, pseudo: PseudoElement) -> bool; // only when selector's pseudo_element == Some(pseudo)
```
Matching semantics: type selector matches element tag (lower-cased, HTML namespace
only for now — SVG/MathML elements match by lower-cased tag too, documented);
`*` matches any element; `#id` = id attribute; `.class` = whitespace-split class
list; attributes: `=` exact, `~=` whitespace list contains, `|=` exact or prefix
+ `-`, `^=` prefix, `$=` suffix, `*=` substring, no-value = presence; case-insensitive
flag `i` folds both sides ASCII-lower. Combinators right-to-left: Descendant = any
ancestor element; Child = parent element; AdjacentSibling = immediately preceding
*element* sibling; GeneralSibling = any preceding element sibling. Pseudo-classes:
`:root` = element is the document element (`<html>`, i.e. parent is Document node);
`:first-child` = first *element* sibling (spec: first child that is an element —
actually first-child means first child node that is an element; text nodes count
for :first-child in the spec? No — :first-child is first child element among all
siblings? Correct: an element is :first-child if it is the first child of its parent
counting ALL siblings? Per Selectors: :first-child represents an element that is
the first child of some other element — text nodes DO count as children for this.
Hmm: implement per spec: first *node* sibling (any node type) — but whitespace text
in parsed HTML would break every :first-child. Real browsers: text nodes count.
Our parser keeps whitespace text nodes, so follow the spec literally (first child
node) and document it + test it. Same for :last-child, :nth-child (index among ALL
element siblings? No — nth-child counts all siblings that are elements? Spec:
:nth-child counts siblings regardless of type? An+B counts element siblings only?
Correct per Selectors 4: :nth-child counts among siblings that are elements.
And :first-child: first child *element*? The spec defines :first-child as
:first-child = :nth-child(1), and nth-child counts siblings that are elements.
So: count ELEMENT siblings only. Implement that (element siblings only) for
first/last/nth/only. `:empty` = no child nodes except comments (and no text at all,
even whitespace — spec-literal). `:not(compound)` = compound does not match.
`:nth-child(a,b)`: index (1-based among element siblings) matches a*n+b for some
integer n ≥ 0.

// cascade.rs
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Origin { UserAgent, Author, Inline } // Inline is author-origin inline style; importance handled separately
#[derive(Debug, Clone)]
pub struct MatchedDeclaration { pub property: PropertyId, pub value: CssValue, pub important: bool, pub origin: Origin, pub specificity: (u32,u32,u32), pub order: usize }
pub fn collect_matched_declarations(node, sheets: &[(Stylesheet, Origin)], inline: Option<&CssStyleDeclaration>, order_base: usize) -> Vec<MatchedDeclaration>;
pub fn cascade_sort(decls: &mut Vec<MatchedDeclaration>); // sort ascending by (important? origin rank, specificity, order) so the LAST wins; rank: normal: UA(0) < Author(1) < Inline(2); important: reverse — !important UA(3) > !important Author(4)?? Correct CSS order (lowest→highest): normal UA, normal user, normal author, normal inline, !important author, !important user, !important UA. M2 has no User origin: normal UA < normal Author < normal Inline < !important Author < !important Inline < !important UA. Implement exactly that rank table.
pub fn winning_declarations(decls: Vec<MatchedDeclaration>) -> Vec<MatchedDeclaration>; // one per property: highest-ranked

// computed.rs
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ComputedStyle {
    pub values: std::collections::HashMap<PropertyId, CssValue>,
    pub custom_properties: std::collections::HashMap<String, CssValue>, // --name → value (raw CssValue, inherited)
}
impl ComputedStyle {
    pub fn get(&self, prop: PropertyId) -> Option<&CssValue>;
    pub fn get_str(&self, name: &str) -> Option<&CssValue>;
    pub fn custom(&self, name: &str) -> Option<&CssValue>;
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaFeatures { /* M2: only */ } // NOT in M2 — do not add; @media never matches in M2? Decision: @media rules ARE applied only when condition is empty or "all"/"screen" (case-insensitive, after trimming); any other condition → rule skipped, documented. That is the honest M2 subset.
pub struct StyleEngine {
    pub stylesheets: Vec<(Stylesheet, Origin)>, // UA sheet first (built by user_agent_stylesheet()), then author sheets in document order
    pub version: u64, pub dirty: bool,
}
impl StyleEngine {
    pub fn new() -> Self; // includes UA stylesheet
    pub fn add_author_stylesheet(&mut self, sheet: Stylesheet);
    pub fn mark_dirty(&mut self); pub fn is_dirty(&self) -> bool;
    pub fn compute(&mut self, doc: &Document) -> StyleMap; // clears dirty, bumps version; walks tree pre-order
    pub fn compute_node(&self, doc: &Document, node: &NodeRef) -> ComputedStyle; // single node, needs ancestors for inheritance — walk from root to node
}
#[derive(Debug, Default)]
pub struct StyleMap { pub entries: Vec<(NodeRef, ComputedStyle)> }
impl StyleMap {
    pub fn get(&self, node: &NodeRef) -> Option<&ComputedStyle>; // ptr_eq lookup
    pub fn len(&self) -> usize;
}
pub fn collect_author_stylesheets(doc: &Document) -> (Vec<Stylesheet>, Vec<ExternalStylesheet>); // <style> in document order (text_content parsed; a <style> with type other than ""/"text/css" is skipped); <link rel="stylesheet" href="..."> → ExternalStylesheet{href, media} recorded, NEVER fetched (no networking in M2)
#[derive(Debug, Clone, PartialEq)]
pub struct ExternalStylesheet { pub href: String, pub media: String }
pub fn user_agent_stylesheet() -> Stylesheet; // parsed from a small literal: html{display:block} body{display:block;margin:8px} head{display:none} title{display:none} style{display:none} p,div,article,section,header,footer,main,nav,ul,ol,li,h1..h6,blockquote,pre,form,table{display:block} span,a,b,i,em,strong,small,code{display:inline} img{display:inline-block} ul,ol{...} — keep it small and honest: display defaults + h1-h6 font-size/weight + body margin 8px + a color? No — UA color for links is a real UA default: a{color:#0000EE} is fine, document it. Keep the literal in code, parse it with Stylesheet::parse at construction.
pub fn parse_inline_style_for(node: &NodeRef) -> Option<CssStyleDeclaration>; // from style attribute
```
Computed-style algorithm (per element, parent style known):
1. Gather matched declarations (UA + author sheets in order + inline), expand
   shorthands, drop invalid values (`validate_value` false → drop, except custom
   properties which are always kept as-is).
2. Sort + pick winners per property.
3. Resolve `var()`: substitute custom property values from the *inherited*
   custom-property map + declarations on this element (custom props themselves
   are resolved first, cycle → invalid at computed-value time → property becomes
   unset/inherit per spec: var() cycle makes the declaration invalid at computed
   value time → treat as `unset`). Fallback in `var(--x, fallback)` used when
   `--x` is absent or invalid. Depth guard: 10 nested var() substitutions.
4. `inherit` → parent's computed value (or initial if no parent / parent lacks it);
   `initial` → initial value; `unset` → inherit if inherited property else initial.
5. Non-specified inherited properties → parent's computed value; others → initial.
6. Custom properties: inherit from parent, overridden by this element's `--*`
   declarations (after var resolution among themselves, best effort).
Initial values: display:inline, color:#000000 (black), background-color:transparent,
font-family:sans-serif (Keyword "sans-serif"? use List of Keyword("sans-serif")),
font-size:16px (Length 16 Px), font-weight:400 (Number 400), font-style:normal,
line-height:normal, text-align:start (Keyword "start"), width:auto, height:auto,
margin/padding/border-width:0, border-style:none, border-color:currentcolor
(Keyword "currentcolor"), opacity:1, visibility:visible, white-space:normal.
`validate_value`: display ∈ {block,inline,inline-block,none,flex,grid,table,list-item,contents,...}
(any known display keyword; unknown keyword → invalid); color/background-color ∈
Color | Keyword(transparent/currentcolor) | Var/Initial/Inherit/Unset; font-size ∈
Length/Percentage/Keyword(xx-small..xxx-large, smaller, larger); font-weight ∈
Number 1..=1000 | Keyword(normal,bold,bolder,lighter,100..900 as Number);
font-style ∈ {normal,italic,oblique}; line-height ∈ Number/Length/Percentage/Keyword(normal);
text-align ∈ {left,right,center,justify,start,end}; width/height ∈ Length/Percentage/Keyword(auto);
margin/padding ∈ Length/Percentage/Keyword(auto for margin only); border-width ∈
Length/Keyword(thin,medium,thick); border-style ∈ {none,hidden,dotted,dashed,solid,double,groove,ridge,inset,outset};
border-color ∈ Color/Keyword; opacity ∈ Number 0..=1 (clamp? No — out of range → invalid);
visibility ∈ {visible,hidden,collapse}; white-space ∈ {normal,nowrap,pre,pre-wrap,pre-line,break-spaces};
font-family ∈ List/Keyword/Str (any non-empty); background ∈ any (color extracted in expansion).
Unknown properties (PropertyId::Unknown) are stored in the cascade? No — dropped
after recording nothing; but `background` shorthand is PropertyId::Background and
is expanded, not stored as such. Custom props are kept.

## veyra-engine-api additions
Re-export: `veyra_css::{Stylesheet, CssRule, StyleRule, Declaration, CssStyleDeclaration, SelectorList, ComplexSelector, CssValue, Color, Token, tokenize, CssError}` and
`veyra_style::{StyleEngine, StyleMap, ComputedStyle, PropertyId, ExternalStylesheet, collect_author_stylesheets, user_agent_stylesheet}`.
`Engine` additions:
```rust
pub fn style_engine(&self) -> &StyleEngine; // (engine owns one; rebuilt lazily)
pub fn computed_styles(&mut self) -> &StyleMap; // recompute if dirty or no cached map; collects <style> sheets from active doc + inline styles
pub fn computed_style_for(&mut self, node: &NodeRef) -> Option<ComputedStyle>;
pub fn external_stylesheets(&self) -> Vec<ExternalStylesheet>; // from active doc, unfetched
pub fn parse_stylesheet(&self, css: &str) -> Stylesheet; // convenience, no state
```
Invalidation contract: `Engine::load_html` / `navigate` marks the style engine
dirty; `computed_styles()` recomputes only when dirty (cache the StyleMap +
a document-generation counter: store `style_doc_ptr: usize` (root Rc ptr) +
`style_version`; recompute when root ptr or version changes). DOM mutations
made directly on `Document` nodes (via veyra_dom tree ops) cannot notify the
engine — document this honestly: invalidation is at document-load granularity
in M2; per-node mutation invalidation is a Phase-2 follow-up (a `StyleEngine::mark_dirty()`
public method exists for shells to call after mutation).

## Tests (must all pass; do not weaken existing tests)
- veyra-css unit tests (in-crate): tokenizer (ident/function/at-keyword/hash/string/
  bad-string/url/number/percentage/dimension/whitespace/comment/delim/escapes incl.
  `\41` → `A`, `\0` → U+FFFD, surrogate → U+FFFD, CRLF in string → BadString),
  value parsing (colors incl. `#f00`, `#ff000080`, `rgb(1,2,3)`, `hsl(0,100%,50%)`,
  named colors, `var(--x)`), selector parsing (all combinators, attr ops, :nth-child
  forms, :not, specificity cases incl. `#a .b div` = (1,1,1), `*` = (0,0,0)),
  parser (qualified rules, declarations, `!important`, @media/@import/@font-face/
  @supports/unknown at-rules, error recovery: unclosed block, bad declaration,
  bad selector drops only that rule, stray `}`), serialization round-trip for a
  sample stylesheet, inline style parsing.
- veyra-style unit + integration tests: matching (each combinator, attr ops,
  pseudo-classes incl. :nth-child(2n+1), :not, :root, :empty), cascade
  (specificity beats order; order beats equal specificity; !important author beats
  normal inline; inline beats author normal; UA loses to author), inheritance
  (color/font-* inherit, display/margin do not), custom properties (var() +
  fallback + inheritance + cycle → unset), shorthands (margin 1–4 values,
  border, background color extraction, font), UA defaults (div block, span inline,
  head/style display none), computed values (initials when nothing matches).
- engine-api integration test `crates/veyra-engine-api/tests/css.rs`: load HTML
  with `<style>` + inline style, assert computed color/display/font-size on nodes;
  `<link rel=stylesheet>` is recorded unfetched; mutation (set_attribute style /
  append <style>) + `mark_dirty` → recompute reflects the change; `Engine::parse_stylesheet`
  works. Also a test that a `<style>` with invalid CSS does not break the document.
- CLI: `veyra css <file.css>` prints rules + errors; `veyra style <file.html>`
  prints each element with its computed display/color/font-size; `veyra css-fuzz
  [--iterations N] [--seed S]` mutation-fuzz the CSS parser + selector parser +
  style computation (catch_unwind, 0 panics target; run ≥5,000 iterations in
  verification); extend `veyra bench` with CSS sections (tokenize / parse /
  selector-match / style-compute on generated inputs, median of 7, same format
  as the HTML bench) and record numbers in `docs/BENCHMARKS.md`.
- WPT CSS: the WPT CSS suites are testharness (JS-driven) and cannot run without
  a JS engine — document this honestly in `docs/CSS_EVALUATION.md`; instead use
  curated cases from CSS Syntax Level 3 / Selectors 4 examples + the
  `css-parsing` style cases hand-written in tests. Do NOT claim WPT CSS coverage.

## Docs to update (in the same work)
- `docs/ARCHITECTURE.md` § on veyra-css/veyra-style, dependency diagram, invalidation model.
- `docs/ROADMAP.md`: Phase 2 CSS items checked (with M2 date + numbers); layout/paint remain open.
- `docs/COMPATIBILITY.md`: CSS section — what is supported / partial / not (media eval, layers, user origin, namespaces, complex :not, @import fetching).
- `docs/ENGINE_DECISIONS.md`: append M2 decisions (hand-written vs cssparser/selectors — why hand-written: same ownership argument as M1 + zero deps; Stylo still forbidden; @media subset decision; :first-child element-sibling decision).
- New `docs/CSS_EVALUATION.md`: coverage table per subsystem, test counts, fuzz + bench numbers, known gaps.
- `docs/BENCHMARKS.md`: append CSS bench numbers (real measurements only).
- `README.md`: M2 status line.

## Verification before reporting
`cargo build` (zero warnings), `cargo test` (all green, old 63 + new),
`cargo run --release -p veyra-cli -- bench`, `cargo run --release -p veyra-cli -- css-fuzz --iterations 5000`,
`cargo run -p veyra-cli -- css <sample>` and `style <sample>` smoke-tested.
Report ONLY measured numbers. If something is not implemented, say so in the
docs and the final message — never claim it.
