//! Computed styles: per-element resolution (cascade → var()
//! substitution → inherit/initial/unset → inheritance), stylesheet
//! collection from a `Document`, the UA stylesheet, and `StyleEngine`.
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use veyra_css::cssom::{media_list_text, parse_media_list, SheetRef, SheetState};
use veyra_css::{
    container_condition_applies, media_query_applies, parse_inline_style, ColorScheme, Combinator, CssRule,
    CssStyleDeclaration, CssValue, LengthUnit, PseudoClass, ReducedMotion, Stylesheet, Viewport,
};
use veyra_dom::{descendants_inclusive, Document, NodeRef};

use crate::cascade::{collect_matched_filtered, winning_declarations, Origin};
use crate::compiled::{compile_sheets, CompiledRule, RuleIndex};
use crate::fxhash::{fx_map_with_capacity, FxHashMap, FxHasher};
use crate::matching::MatchContext;
use crate::properties::{expand_shorthand, pending_shorthand_parts, validate_value, PropertyId};

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ComputedStyle {
    /// FxHash map (M12 Fase C): the 72-property loop hashes
    /// every `PropertyId` on insert + parent lookup; std SipHash
    /// was ~30% of that loop. Keys are engine-internal enums,
    /// never attacker-controlled.
    ///
    /// M92 (c): values are `Rc<CssValue>` — the fill's resolve
    /// bucket was ~57 `Keyword(String)` allocations per build
    /// (one fresh `initial_value()` per prop per element, plus
    /// two clones per winner, plus a clone per inherited parent
    /// value). Sharing the value allocations makes every clone
    /// a pointer clone: initial values come from the per-pass
    /// `InitialCache` (one `initial_value()` per prop per pass),
    /// inherited values are `Rc::clone`s of the parent's, and a
    /// winner is resolved once and wrapped once. The map shape
    /// is unchanged (same 72 entries, same capacity), so
    /// `style_identity`, `content_share`, the audit's
    /// `len == 72` / `capacity == 112` assertions, and every
    /// `get()` caller are unaffected — `get()` derefs to
    /// `&CssValue` exactly as before.
    pub values: FxHashMap<PropertyId, Rc<CssValue>>,
    /// M47 Phase 1: SHARED map (copy-on-write). Custom
    /// properties are inherited: an element that defines none
    /// reuses its parent's `Rc` (zero clone, zero new entries);
    /// an element that defines customs clones the parent map
    /// ONCE and resolves its own into the copy. `Rc` equality
    /// is by value (PartialEq on the map), so computed values
    /// are byte-identical to the old per-element clone.
    pub custom_properties: Rc<HashMap<String, CssValue>>,
}

impl ComputedStyle {
    pub fn get(&self, prop: PropertyId) -> Option<&CssValue> {
        self.values.get(&prop).map(|rc| rc.as_ref())
    }
    pub fn get_str(&self, name: &str) -> Option<&CssValue> {
        self.values
            .get(&PropertyId::from_name(name))
            .map(|rc| rc.as_ref())
    }
    pub fn custom(&self, name: &str) -> Option<&CssValue> {
        self.custom_properties.get(name)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExternalStylesheet {
    pub href: String,
    pub media: String,
    /// M239: owner `<link>` node pointer, so the engine can
    /// populate the node's live CSSOM sheet state on fetch.
    pub node: usize,
}

#[derive(Debug, Default, Clone)]
pub struct StyleMap {
    /// Entries share each style with the layout tree via `Rc`
    /// (M11): `compute_map` wraps each style once; the layout
    /// build moves/clones the `Rc` instead of deep-cloning the
    /// whole `ComputedStyle` HashMap per element.
    pub entries: Vec<(NodeRef, Rc<ComputedStyle>)>,
}

impl StyleMap {
    pub fn get(&self, node: &NodeRef) -> Option<&ComputedStyle> {
        self.entries
            .iter()
            .find(|(n, _)| Rc::ptr_eq(n, node))
            .map(|(_, s)| &**s)
    }

    /// The shared style itself (cheap `Rc` clone), for callers
    /// that keep the style past the map.
    pub fn get_rc(&self, node: &NodeRef) -> Option<Rc<ComputedStyle>> {
        self.entries
            .iter()
            .find(|(n, _)| Rc::ptr_eq(n, node))
            .map(|(_, s)| s.clone())
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// The UA stylesheet: display defaults, heading sizes, body margin,
/// link colour. Parsed from a literal with the real CSS parser.
pub fn user_agent_stylesheet() -> Stylesheet {
    // M269: parsed once per process; flush paths call this
    // per mutation and re-parsing the UA sheet dominated.
    static UA: std::sync::OnceLock<Stylesheet> = std::sync::OnceLock::new();
    return UA.get_or_init(|| Stylesheet::parse(
        "html,body,div,p,article,section,header,footer,main,nav,aside,figure,figcaption,hgroup,search,details,summary,fieldset,legend,dl,dt,dd,menu,hr,ul,ol,li,h1,h2,h3,h4,h5,h6,blockquote,pre,form,table,address,frameset,frame { display: block; } \
         head,title,style,script,meta,link,noframes,template,base,area,param,source,track { display: none; } \
         [hidden] { display: none; } \
         span,a,b,i,em,strong,small,code,abbr,slot { display: inline; } \
         b,strong { font-weight: 700; } \
         i,em { font-style: italic; } \
         code,kbd,samp,pre { font-family: monospace; } \
         small { font-size: 13px; } \
         img, canvas, iframe, video { display: inline-block; } \
         button { display: inline-block; } \
         input, textarea, select { display: inline-block; } \
         input[type=hidden] { display: none; } \
         body { margin: 8px; } \
         h1 { font-size: 32px; font-weight: 700; } \
         h2 { font-size: 24px; font-weight: 700; } \
         h3 { font-size: 18.72px; font-weight: 700; } \
         h4 { font-size: 16px; font-weight: 700; } \
         h5 { font-size: 13.28px; font-weight: 700; } \
         h6 { font-size: 10.72px; font-weight: 700; } \
         a { color: #0000ee; } \
         ul,ol { padding-left: 40px; } \
         p { margin-top: 16px; margin-bottom: 16px; } \
         dialog { display: none; } \
         dialog[open] { display: block; position: absolute; left: 0px; right: 0px; margin-left: auto; margin-right: auto; background-color: #ffffff; color: #000000; border-width: 2px; border-style: solid; border-color: #000000; padding: 16px; } \
         [popover]:not(:popover-open) { display: none; } \
         [popover]:popover-open { position: fixed; left: 0px; right: 0px; top: 0px; bottom: 0px; width: fit-content; height: fit-content; margin-left: auto; margin-right: auto; margin-top: auto; margin-bottom: auto; background-color: #ffffff; color: #000000; border-width: 1px; border-style: solid; border-color: #000000; padding: 4px; } \
         :fullscreen { position: fixed !important; left: 0px !important; right: 0px !important; top: 0px !important; bottom: 0px !important; width: 100% !important; height: 100% !important; margin-left: 0px !important; margin-right: 0px !important; margin-top: 0px !important; margin-bottom: 0px !important; background-color: #000000; }",
    )).clone()
}

/// Collect author stylesheets from `<style>` elements (document order)
/// and record `<link rel="stylesheet">` elements without fetching them
/// (no networking in M2).
pub fn collect_author_stylesheets(doc: &Document) -> (Vec<Stylesheet>, Vec<ExternalStylesheet>) {
    let mut sheets = Vec::new();
    let mut external = Vec::new();
    for sheet in collect_author_stylesheets_ordered(doc) {
        match sheet {
            AuthorSheet::Inline { sheet: s, .. } => sheets.push(s),
            AuthorSheet::External(e) => external.push(e),
            AuthorSheet::Adopted(s) => sheets.push(s),
        }
    }
    (sheets, external)
}

/// One author stylesheet in document order: an inline `<style>`
/// element (parsed) or an external `<link rel="stylesheet">`
/// (recorded — the caller fetches and parses it, M8).
#[derive(Debug, Clone, PartialEq)]
pub enum AuthorSheet {
    /// M202: `nonce` is the `<style nonce>` attribute, for
    /// CSP style-src-elem enforcement by the caller.
    Inline {
        sheet: Stylesheet,
        nonce: Option<String>,
        /// M213: DOM node pointer of the `<style>` element —
        /// the engine keys its @import-expanded inline sheets
        /// by it.
        node: usize,
    },
    External(ExternalStylesheet),
    /// M239: an adopted constructed sheet (document root),
    /// materialized from live CSSOM state, media wrapped,
    /// disabled filtered. After the root's own style/link
    /// sheets; duplicates appear per adoption.
    Adopted(Stylesheet),
}

/// M239: the live CSSOM sheet state attached to a node, if any.
pub fn sheet_state_of(node: &NodeRef) -> Option<SheetRef> {
    node.borrow()
        .sheet_state
        .as_ref()
        .and_then(|any| any.downcast_ref::<SheetRef>().cloned())
}

/// M239: attach a sheet state to its owner node.
pub fn attach_sheet_state(node: &NodeRef, state: &SheetRef) {
    node.borrow_mut().sheet_state =
        Some(Rc::new(state.clone()) as Rc<dyn std::any::Any>);
}

/// M239: the adopted-sheets backing list of a Document or
/// ShadowRoot node, created on first use. The JS
/// `adoptedStyleSheets` ObservableArray and the cascade read
/// this one list — that sharing is the point.
pub fn adopted_list_ref(root: &NodeRef) -> Rc<std::cell::RefCell<Vec<SheetRef>>> {
    if let Some(existing) = root.borrow().adopted_sheets.as_ref().and_then(|any| {
        any.downcast_ref::<Rc<std::cell::RefCell<Vec<SheetRef>>>>()
            .cloned()
    }) {
        return existing;
    }
    let list = Rc::new(std::cell::RefCell::new(Vec::new()));
    root.borrow_mut().adopted_sheets =
        Some(Rc::new(list.clone()) as Rc<dyn std::any::Any>);
    list
}

/// M239: snapshot of a root's adopted sheets, array order,
/// duplicates kept.
pub fn adopted_sheets_of(root: &NodeRef) -> Vec<SheetRef> {
    adopted_list_ref(root).borrow().clone()
}

/// M239: sync an owner element's `media`/`disabled`/`title`/
/// `rel` attributes into its sheet state when they changed
/// since the last sync (CSSOM-side mutations survive
/// untouched attributes).
pub fn sync_owner_attrs(node: &NodeRef, state: &SheetRef) {
    let (media_attr, disabled_attr, title_attr, alternate) = {
        let n = node.borrow();
        (
            n.get_attribute("media").map(|v| v.to_string()),
            Some(n.get_attribute("disabled").is_some()),
            n.get_attribute("title").map(|v| v.to_string()),
            n.get_attribute("rel")
                .map(|rel| {
                    rel.split_whitespace()
                        .any(|t| t.eq_ignore_ascii_case("alternate"))
                })
                .unwrap_or(false),
        )
    };
    let mut s = state.borrow_mut();
    if s.sync_media_attr != media_attr {
        s.media = parse_media_list(media_attr.as_deref().unwrap_or(""));
        s.sync_media_attr = media_attr;
    }
    if s.sync_disabled_attr != disabled_attr {
        s.disabled = disabled_attr.unwrap_or(false);
        s.sync_disabled_attr = disabled_attr;
    }
    if let Some(title) = title_attr {
        s.title = title;
    }
    s.alternate = alternate;
}

/// M239: get or create the live sheet state for a `<style>`
/// element, re-parsing when the element text diverged from
/// the text last synced (author textContent writes win;
/// CSSOM mutations do not touch the text).
pub fn style_element_sheet(node: &NodeRef) -> SheetRef {
    let text = veyra_dom::text_content(node);
    if let Some(state) = sheet_state_of(node) {
        let diverged = state.borrow().source_text.as_deref() != Some(text.as_str());
        if diverged {
            SheetState::replace_with_stylesheet(
                &state,
                &Stylesheet::parse(&text),
                false,
            );
            state.borrow_mut().source_text = Some(text);
        }
        sync_owner_attrs(node, &state);
        return state;
    }
    let state = SheetState::from_stylesheet(&Stylesheet::parse(&text));
    {
        let mut s = state.borrow_mut();
        s.owner_node = Rc::as_ptr(node) as usize;
        s.source_text = Some(text);
    }
    attach_sheet_state(node, &state);
    sync_owner_attrs(node, &state);
    state
}

/// M239: materialize a sheet state for the cascade, wrapping
/// its media list as a condition. `None` when disabled.
pub fn materialize_for_cascade(state: &SheetRef) -> Option<Stylesheet> {
    let (disabled, media) = {
        let s = state.borrow();
        (s.disabled, s.media.clone())
    };
    if disabled {
        return None;
    }
    let mut sheet = SheetState::materialize(state);
    if !media.is_empty() {
        sheet.rules = vec![CssRule::Media {
            condition: media_list_text(&media),
            rules: sheet.rules,
        }];
    }
    Some(sheet)
}

/// Author stylesheets in document order, so an external sheet takes
/// its document position relative to `<style>` elements instead of
/// "all external last" (M8: the engine replaces each `External`
/// entry with the fetched + parsed sheet, in place).
pub fn collect_author_stylesheets_ordered(doc: &Document) -> Vec<AuthorSheet> {
    let mut sheets = Vec::new();
    for node in descendants_inclusive(&doc.root) {
        let (tag, ty, disabled_attr, rel, href, media_attr, nonce) = {
            let borrowed = node.borrow();
            if !borrowed.is_element() {
                continue;
            }
            let Some(tag) = borrowed.tag_name().map(|t| t.to_ascii_lowercase()) else {
                continue;
            };
            (
                tag,
                borrowed.get_attribute("type").unwrap_or("").to_string(),
                borrowed.get_attribute("disabled").is_some(),
                borrowed.get_attribute("rel").unwrap_or("").to_string(),
                borrowed.get_attribute("href").unwrap_or("").to_string(),
                borrowed.get_attribute("media").unwrap_or("all").to_string(),
                borrowed.get_attribute("nonce").map(|n| n.to_string()),
            )
        };
        if tag == "style" {
            if !ty.is_empty() && !ty.eq_ignore_ascii_case("text/css") {
                continue;
            }
            // M207 A200-M27 + M239: a disabled style element
            // does not apply (attribute or CSSOM sheet flag);
            // live CSSOM state is the source of truth, so
            // insertRule mutations apply and text edits re-sync.
            if disabled_attr {
                continue;
            }
            let state = style_element_sheet(&node);
            let Some(sheet) = materialize_for_cascade(&state) else {
                continue;
            };
            sheets.push(AuthorSheet::Inline {
                sheet,
                nonce,
                node: Rc::as_ptr(&node) as *const () as usize,
            });
        } else if tag == "link" {
            let is_sheet = rel
                .split_ascii_whitespace()
                .any(|r| r.eq_ignore_ascii_case("stylesheet"));
            if is_sheet && !disabled_attr {
                let mut media = media_attr;
                if let Some(state) = sheet_state_of(&node) {
                    sync_owner_attrs(&node, &state);
                    if state.borrow().disabled {
                        continue;
                    }
                    let state_media = state.borrow().media.clone();
                    media = if state_media.is_empty() {
                        "all".to_string()
                    } else {
                        media_list_text(&state_media)
                    };
                }
                sheets.push(AuthorSheet::External(ExternalStylesheet {
                    href,
                    media,
                    node: Rc::as_ptr(&node) as *const () as usize,
                }));
            }
        }
    }
    // M239: adopted constructed sheets cascade after the
    // document's own style/link sheets, in array order,
    // duplicates included.
    for state in adopted_sheets_of(&doc.root) {
        if let Some(sheet) = materialize_for_cascade(&state) {
            sheets.push(AuthorSheet::Adopted(sheet));
        }
    }
    sheets
}

pub fn parse_inline_style_for(node: &NodeRef) -> Option<CssStyleDeclaration> {
    let style = node.borrow().get_attribute("style")?.to_string();
    if style.trim().is_empty() {
        return None;
    }
    Some(parse_inline_style(&style))
}

// ---------- var() resolution ----------

/// Resolve `var()` in `value` using `customs`. `depth` guards cycles.
/// Returns `None` when the value is invalid at computed-value time
/// (unknown var with no fallback, or a cycle).
fn resolve_var(value: &CssValue, customs: &HashMap<String, CssValue>, depth: usize) -> Option<CssValue> {
    if depth > 10 {
        return None;
    }
    match value {
        CssValue::Var(name) => {
            let v = customs.get(name)?;
            resolve_var(v, customs, depth + 1)
        }
        CssValue::Function(name, args) if name == "var" => {
            let first = args.first()?;
            let CssValue::Var(varname) = first else {
                return None;
            };
            if let Some(v) = customs.get(varname) {
                return resolve_var(v, customs, depth + 1);
            }
            // Fallback: args[1] (or a List of the rest).
            if args.len() >= 2 {
                let fallback = if args.len() == 2 {
                    args[1].clone()
                } else {
                    CssValue::List(args[1..].to_vec())
                };
                return resolve_var(&fallback, customs, depth + 1);
            }
            None
        }
        CssValue::Function(name, args) => {
            let mut out = Vec::new();
            for a in args {
                out.push(resolve_var(a, customs, depth)?);
            }
            Some(CssValue::Function(name.clone(), out))
        }
        CssValue::List(items) => {
            let mut out = Vec::new();
            for it in items {
                out.push(resolve_var(it, customs, depth)?);
            }
            Some(CssValue::List(out))
        }
        // M87: a `var()` inside a parenthesised calc group
        // must resolve like one inside the function args —
        // without this arm the Group fell through to `other`
        // and was cloned with the var still inside, which
        // `eval_calc` then rejects.
        CssValue::Group(items) => {
            let mut out = Vec::new();
            for it in items {
                out.push(resolve_var(it, customs, depth)?);
            }
            Some(CssValue::Group(out))
        }
        other => Some(other.clone()),
    }
}

/// M207 A200-M26: names that participate in a var() dependency
/// cycle. Every member is guaranteed-invalid at computed-value
/// time — a fallback INSIDE a cycle member does not rescue it
/// (`--a: var(--b, red); --b: var(--a)` leaves both invalid;
/// only a non-member's fallback applies).
fn cyclic_customs(raw: &HashMap<String, CssValue>) -> std::collections::HashSet<String> {
    fn refs(value: &CssValue, out: &mut Vec<String>) {
        match value {
            CssValue::Var(name) => out.push(name.clone()),
            CssValue::Function(_, args) | CssValue::List(args) | CssValue::Group(args) => {
                for a in args {
                    refs(a, out);
                }
            }
            _ => {}
        }
    }
    let mut cyclic = std::collections::HashSet::new();
    for name in raw.keys() {
        // DFS from name; reaching name again = cycle member.
        let mut stack = vec![name.clone()];
        let mut seen = std::collections::HashSet::new();
        while let Some(cur) = stack.pop() {
            if let Some(v) = raw.get(&cur) {
                let mut deps = Vec::new();
                refs(v, &mut deps);
                for dep in deps {
                    if &dep == name {
                        cyclic.insert(name.clone());
                    } else if seen.insert(dep.clone()) {
                        stack.push(dep);
                    }
                }
            }
        }
    }
    cyclic
}

/// Resolve one custom property against the raw map + parent customs,
/// with cycle detection. Returns None on cycle / invalid.
fn resolve_custom(
    name: &str,
    raw: &HashMap<String, CssValue>,
    parent: &HashMap<String, CssValue>,
    visiting: &mut Vec<String>,
    cyclic: &std::collections::HashSet<String>,
) -> Option<CssValue> {
    if cyclic.contains(name) || visiting.contains(&name.to_string()) {
        return None; // cycle member: guaranteed-invalid
    }
    let v = raw.get(name)?;
    visiting.push(name.to_string());
    // Build the lookup map: parent customs, overridden by raw customs
    // (unresolved — nested var() resolves recursively via resolve_custom
    // through `resolve_var` only for direct hits, so build a combined
    // map where raw values win).
    let mut combined: HashMap<String, CssValue> = parent.clone();
    for (k, val) in raw {
        combined.insert(k.clone(), val.clone());
    }
    // Resolve var() inside v, but a var() referencing another raw custom
    // prop must itself be resolved recursively: resolve_var handles it
    // only if the referenced value is already resolved. To handle chains,
    // resolve referenced customs first.
    let resolved = resolve_var_with_custom(v, raw, parent, visiting, &combined, cyclic);
    visiting.pop();
    resolved
}

fn resolve_var_with_custom(
    value: &CssValue,
    raw: &HashMap<String, CssValue>,
    parent: &HashMap<String, CssValue>,
    visiting: &mut Vec<String>,
    combined: &HashMap<String, CssValue>,
    cyclic: &std::collections::HashSet<String>,
) -> Option<CssValue> {
    match value {
        CssValue::Var(name) => {
            if raw.contains_key(name) {
                // Resolve the referenced custom property recursively.
                let r = resolve_custom(name, raw, parent, visiting, cyclic)?;
                Some(r)
            } else {
                parent.get(name).cloned()
            }
        }
        CssValue::Function(fname, args) if fname == "var" => {
            let first = args.first()?;
            let CssValue::Var(varname) = first else {
                return None;
            };
            if raw.contains_key(varname) {
                if let Some(r) = resolve_custom(varname, raw, parent, visiting, cyclic) {
                    return Some(r);
                }
                // Cycle / invalid: fall through to fallback.
            } else if let Some(v) = parent.get(varname) {
                return Some(v.clone());
            }
            if args.len() >= 2 {
                let fallback = if args.len() == 2 {
                    args[1].clone()
                } else {
                    CssValue::List(args[1..].to_vec())
                };
                return resolve_var_with_custom(&fallback, raw, parent, visiting, combined, cyclic);
            }
            None
        }
        CssValue::Function(fname, args) => {
            let mut out = Vec::new();
            for a in args {
                out.push(resolve_var_with_custom(a, raw, parent, visiting, combined, cyclic)?);
            }
            Some(CssValue::Function(fname.clone(), out))
        }
        CssValue::List(items) => {
            let mut out = Vec::new();
            for it in items {
                out.push(resolve_var_with_custom(it, raw, parent, visiting, combined, cyclic)?);
            }
            Some(CssValue::List(out))
        }
        // M87: same Group recursion as `resolve_var` above.
        CssValue::Group(items) => {
            let mut out = Vec::new();
            for it in items {
                out.push(resolve_var_with_custom(it, raw, parent, visiting, combined, cyclic)?);
            }
            Some(CssValue::Group(out))
        }
        other => Some(other.clone()),
    }
}

// ---------- per-element computation ----------

/// Phase A (M74): match + cascade + partition into regular
/// winners and own raw custom properties. Returns the canonical
/// winner lists; building the full style is Phase B
/// (`build_style`). The computed style is a pure function of
/// these lists + the parent style (M74 plan §2), so Phase A's
/// output is exactly what the winner identity hashes.
/// M223: one ancestor that is a query container for its
/// descendants. `size` is the laid-out content-box size fed
/// back by the engine after layout; before the first layout
/// pass it falls back to a definite px width/height from the
/// computed style, else `None` (size queries do not match).
#[derive(Debug, Clone)]
pub struct AncestorContainer {
    pub name: Option<String>,
    /// `inline-size` containers answer inline-axis queries
    /// only; `size` containers answer both axes.
    pub inline_only: bool,
    pub size: Option<(f32, f32)>,
    /// M228: every ancestor is a style container; only
    /// `inline-size`/`size` ones answer size queries and
    /// provide the cq-unit base.
    pub is_size_container: bool,
    /// M228: the ancestor's computed style, for `style()`
    /// queries (custom + regular properties).
    pub style: Rc<ComputedStyle>,
}

/// M223: does every enclosing `@container` query on `rule`
/// match for an element with these ancestor containers
/// (nearest first)? A named query selects the nearest
/// ancestor container with that name; an unnamed query the
/// nearest container of any name. No eligible container =
/// no match (spec: the query is false).
fn container_queries_match(
    rule: &CompiledRule,
    ancestors: &[AncestorContainer],
) -> bool {
    rule.containers.iter().all(|q| {
        // M228: a condition with a size feature (anything
        // parenthesised outside style(...)) needs a size
        // container; a style-only condition selects the
        // nearest ancestor (every element is a style
        // container), named if a name is given.
        let stripped = strip_style_terms(&q.condition);
        let needs_size = stripped.contains('(');
        let Some(c) = ancestors.iter().find(|c| {
            (!needs_size || c.is_size_container)
                && match &q.name {
                    Some(name) => c.name.as_deref() == Some(name.as_str()),
                    None => true,
                }
        }) else {
            return false;
        };
        if needs_size {
            let Some((w, h)) = c.size else {
                return false;
            };
            // An inline-size container cannot answer block-axis
            // queries: any height/block-size feature fails.
            if c.inline_only {
                let cond = stripped.to_ascii_lowercase();
                if cond.contains("height") || cond.contains("block-size") {
                    return false;
                }
            }
            let style = Rc::clone(&c.style);
            container_condition_applies(&q.condition, &Viewport::new(w, h), &|inner| {
                style_term_matches(inner, &style)
            })
        } else {
            let style = Rc::clone(&c.style);
            container_condition_applies(&q.condition, &Viewport::new(0.0, 0.0), &|inner| {
                style_term_matches(inner, &style)
            })
        }
    })
}

/// M228: remove `style(...)` spans (balanced) from a
/// container condition, leaving the size-feature part.
fn strip_style_terms(condition: &str) -> String {
    let lower = condition.to_ascii_lowercase();
    let mut out = String::new();
    let mut i = 0;
    while i < condition.len() {
        if lower[i..].starts_with("style(") {
            let mut depth = 0i32;
            while i < condition.len() {
                match condition.as_bytes()[i] {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        i += 1;
                        if depth == 0 {
                            break;
                        }
                        continue;
                    }
                    _ => {}
                }
                i += 1;
            }
            out.push(' ');
        } else {
            let ch_len = condition[i..].chars().next().map_or(1, |c| c.len_utf8());
            out.push_str(&condition[i..i + ch_len]);
            i += ch_len;
        }
    }
    out
}

/// M228: one `style(...)` term against the container's
/// computed style: `style(--x: v)`, `style(--x)` (existence),
/// or a regular property `style(color: red)`. Values compare
/// whitespace-normalised; regular properties also
/// case-insensitively (keywords), custom values verbatim.
fn style_term_matches(inner: &str, style: &ComputedStyle) -> bool {
    let norm = |v: &str| v.split_whitespace().collect::<Vec<_>>().join(" ");
    let (name, value) = match inner.split_once(':') {
        Some((n, v)) => (n.trim(), Some(v.trim())),
        None => (inner.trim(), None),
    };
    if let Some(custom) = name.strip_prefix("--").map(|_| name) {
        let Some(actual) = style.custom(custom) else {
            return false;
        };
        return match value {
            None => true,
            Some(v) => {
                norm(&actual.to_css()) == norm(v)
                    || norm(&actual.to_css()) == norm(&CssValue::parse(v).to_css())
            }
        };
    }
    let prop = PropertyId::from_name(&name.to_ascii_lowercase());
    if matches!(prop, PropertyId::Unknown(_)) {
        return false;
    }
    match (style.get(prop), value) {
        (Some(actual), Some(v)) => {
            norm(&actual.to_css()).to_ascii_lowercase() == norm(v).to_ascii_lowercase()
        }
        (Some(_), None) => true,
        _ => false,
    }
}

/// M228: does this value contain a cq length anywhere?
fn contains_cq(value: &CssValue) -> bool {
    match value {
        CssValue::Length(_, u) => matches!(
            u,
            LengthUnit::Cqw
                | LengthUnit::Cqh
                | LengthUnit::Cqi
                | LengthUnit::Cqb
                | LengthUnit::Cqmin
                | LengthUnit::Cqmax
        ),
        CssValue::Function(_, args) | CssValue::List(args) | CssValue::Group(args) => {
            args.iter().any(contains_cq)
        }
        _ => false,
    }
}

/// M228: rewrite cq lengths to px against the nearest size
/// container (`cq`), or the small-viewport fallback when
/// there is none (spec). Done at computed-value time so
/// layout/calc/paint only ever see px; the winner identity
/// then also reflects the resolved size.
fn rewrite_cq(value: &CssValue, cq: Option<(f32, f32)>, viewport: &Viewport) -> CssValue {
    let (w, h) = cq.unwrap_or((viewport.width, viewport.height));
    match value {
        CssValue::Length(v, u) => {
            let base = match u {
                LengthUnit::Cqw | LengthUnit::Cqi => Some(w),
                LengthUnit::Cqh | LengthUnit::Cqb => Some(h),
                LengthUnit::Cqmin => Some(w.min(h)),
                LengthUnit::Cqmax => Some(w.max(h)),
                _ => None,
            };
            match base {
                Some(b) => CssValue::Length(*v * b as f64 / 100.0, LengthUnit::Px),
                None => value.clone(),
            }
        }
        CssValue::Function(name, args) => CssValue::Function(
            name.clone(),
            args.iter().map(|a| rewrite_cq(a, cq, viewport)).collect(),
        ),
        CssValue::List(args) => {
            CssValue::List(args.iter().map(|a| rewrite_cq(a, cq, viewport)).collect())
        }
        CssValue::Group(args) => {
            CssValue::Group(args.iter().map(|a| rewrite_cq(a, cq, viewport)).collect())
        }
        other => other.clone(),
    }
}

fn compute_winners(
    node: &NodeRef,
    compiled: &[CompiledRule],
    index: &RuleIndex,
    ctx: &mut MatchContext,
    inline_attr_allowed: bool,
    ancestors: &[AncestorContainer],
    #[cfg(feature = "style-profiling")] local: &mut crate::profile::LocalProfile,
    // M93 (B): chained timestamp — `t` is the previous bucket
    // boundary; each stamp below closes one bucket and opens the
    // next with a single `Instant::now()` read, so the clock-call
    // overhead lands INSIDE the buckets instead of in the
    // remainder (one chain per element; the inter-element gap
    // stays untimed, in the remainder, where it belongs).
    #[cfg(feature = "style-profiling")] t: &mut std::time::Instant,
) -> (Vec<(PropertyId, CssValue)>, HashMap<String, CssValue>) {
    // M73 buckets (vii), (i+ii), (iii): each timer is cfg-gated
    // (feature `style-profiling`); with the feature off this is
    // exactly the old code — no extra calls, no extra moves.
    // M202 CSP style-src-attr: a parser/setAttribute style
    // attribute is ignored when the document policy forbids
    // inline style attributes; CSSOM-written styles
    // (`style_from_cssom`) still apply (Chrome parity).
    let inline = if inline_attr_allowed || node.borrow().style_from_cssom {
        parse_inline_style_for(node)
    } else {
        None
    };
    #[cfg(feature = "style-profiling")]
    {
        let n = std::time::Instant::now();
        local.inline += n - *t;
        *t = n;
        if inline.is_some() {
            local.inline_present += 1;
        }
    }
    let decls = collect_matched_filtered(
        node,
        compiled,
        index,
        inline.as_ref(),
        0,
        ctx,
        &|rule| container_queries_match(rule, ancestors),
    );
    #[cfg(feature = "style-profiling")]
    {
        let n = std::time::Instant::now();
        local.collect += n - *t;
        *t = n;
        local.decls_cloned += decls.len() as u64;
    }
    let winners = winning_declarations(decls);

    // Split custom properties from regular ones.
    let mut raw_custom: HashMap<String, CssValue> = HashMap::new();
    let mut regular: Vec<(PropertyId, CssValue)> = Vec::new();
    #[cfg(feature = "style-profiling")]
    let n_winners = winners.len();
    for w in winners {
        if let PropertyId::Custom(name) = &w.property {
            raw_custom.insert(name.clone(), w.value.clone());
        } else {
            regular.push((w.property.clone(), w.value.clone()));
        }
    }
    #[cfg(feature = "style-profiling")]
    {
        let n = std::time::Instant::now();
        local.winners += n - *t;
        *t = n;
        local.winners_count += n_winners as u64;
    }

    // Canonical order: the winners arrive in cascade-sort order,
    // which depends on the declaration stream; the identity must
    // be a function of the winner SET, so sort by property.
    regular.sort_by(|a, b| a.0.cmp(&b.0));
    (regular, raw_custom)
}

/// M92 (c): per-pass cache of the initial values as shared
/// `Rc`s, indexed by `PropertyId::slot()` (79 slots: the 72
/// fill props + 7 shorthand markers, which never reach the
/// fill). `initial_value()` allocates a fresh `Keyword(String)`
/// (and a `List` for FontFamily/TransformOrigin) on every call
/// — ~57 allocs per build, most of the resolve bucket. The
/// cache pays one `initial_value()` per prop per PASS and hands
/// out `Rc` clones afterwards. Per-pass (owned by `compute_map`
/// / `compute_map_legacy`), never process-wide: no statics, no
/// cross-tab sharing questions — the values are immutable and
/// the table dies with the pass.
struct InitialCache {
    slots: [Option<Rc<CssValue>>; PropertyId::KNOWN_SLOT_COUNT],
}

impl InitialCache {
    fn new() -> Self {
        Self {
            slots: std::array::from_fn(|_| None),
        }
    }

    fn initial(&mut self, prop: PropertyId) -> Rc<CssValue> {
        let slot = prop
            .slot()
            .expect("InitialCache: only known properties reach the fill");
        if let Some(rc) = &self.slots[slot] {
            return Rc::clone(rc);
        }
        let rc = Rc::new(prop.initial_value());
        self.slots[slot] = Some(Rc::clone(&rc));
        rc
    }
}

/// M92 (c): one property's resolution, extracted from the fill
/// loop so the resolve arms live in exactly one place. Same
/// semantics as the old inline loop, arm for arm:
/// `Inherit`/`Initial`/`Unset`/`var()`-invalid fall back to the
/// parent's value or the initial value; a plain winner resolves
/// `var()` once. The difference is allocation shape only: the
/// parent value is an `Rc::clone` (not a `String` clone), the
/// initial value comes from the per-pass `InitialCache`, and a
/// resolved winner is wrapped in one `Rc` (the old loop cloned
/// the winner twice — find-clone + `resolve_var`-clone — and
/// the find-clone is gone entirely: the winner is borrowed
/// from `regular`).
/// M205 (A200-H25): resolve a pending-substitution shorthand
/// marker for one longhand: substitute `var()` in the unexpanded
/// shorthand value FIRST, then expand and pick this longhand.
/// `None` = invalid at computed-value time (unknown var, or the
/// substituted tokens do not form a valid shorthand) → unset.
fn resolve_pending_shorthand(
    prop: &PropertyId,
    shorthand: &str,
    original: &CssValue,
    customs: &HashMap<String, CssValue>,
) -> Option<CssValue> {
    let substituted = resolve_var(original, customs, 0)?;
    // A substituted CSS-wide keyword is not a valid shorthand
    // value (CSS Variables §3.2) — invalid, not inherit/initial.
    if matches!(substituted, CssValue::Initial | CssValue::Inherit | CssValue::Unset) {
        return None;
    }
    let decl = veyra_css::Declaration {
        property: shorthand.to_string(),
        value: substituted,
        important: false,
        raw_value: String::new(),
    };
    let expanded = expand_shorthand(&decl);
    let longhand = expanded
        .iter()
        .find(|d| PropertyId::from_name(&d.property) == *prop)?;
    // The re-expansion of a `background` keeps the whole value in
    // the Background slot; every other longhand must validate.
    if !validate_value(prop, &longhand.value) {
        return None;
    }
    Some(longhand.value.clone())
}

fn resolve_prop(
    prop: PropertyId,
    winner: Option<&CssValue>,
    parent_style: Option<&ComputedStyle>,
    customs: &HashMap<String, CssValue>,
    initials: &mut InitialCache,
) -> Rc<CssValue> {
    // M205 (A200-H25): pending-substitution shorthand winner.
    if let Some((shorthand, original)) = winner.and_then(pending_shorthand_parts) {
        return match resolve_pending_shorthand(&prop, shorthand, original, customs) {
            Some(CssValue::Inherit) => parent_style
                .and_then(|p| p.values.get(&prop).cloned())
                .unwrap_or_else(|| initials.initial(prop)),
            Some(CssValue::Initial) => initials.initial(prop),
            Some(CssValue::Unset) | None => {
                if prop.is_inherited() {
                    parent_style
                        .and_then(|p| p.values.get(&prop).cloned())
                        .unwrap_or_else(|| initials.initial(prop))
                } else {
                    initials.initial(prop)
                }
            }
            Some(rv) => Rc::new(rv),
        };
    }
    match winner {
        Some(v) => match v {
            CssValue::Inherit => parent_style
                .and_then(|p| p.values.get(&prop).cloned())
                .unwrap_or_else(|| initials.initial(prop)),
            CssValue::Initial => initials.initial(prop),
            CssValue::Unset => {
                if prop.is_inherited() {
                    parent_style
                        .and_then(|p| p.values.get(&prop).cloned())
                        .unwrap_or_else(|| initials.initial(prop))
                } else {
                    initials.initial(prop)
                }
            }
            _ => match resolve_var(v, customs, 0) {
                Some(rv) => Rc::new(rv),
                None => {
                    // var() invalid at computed-value time → unset.
                    if prop.is_inherited() {
                        parent_style
                            .and_then(|p| p.values.get(&prop).cloned())
                            .unwrap_or_else(|| initials.initial(prop))
                    } else {
                        initials.initial(prop)
                    }
                }
            },
        },
        None => {
            if prop.is_inherited() {
                parent_style
                    .and_then(|p| p.values.get(&prop).cloned())
                    .unwrap_or_else(|| initials.initial(prop))
            } else {
                initials.initial(prop)
            }
        }
    }
}

/// Phase B (M74): build the full 72-entry style from the winner
/// lists + the parent style. Only runs on a winner-identity miss
/// (or a hash collision); the hit path never calls this.
fn build_style(
    regular: &[(PropertyId, CssValue)],
    raw_custom: &HashMap<String, CssValue>,
    parent_style: Option<&ComputedStyle>,
    initials: &mut InitialCache,
    #[cfg(feature = "style-profiling")] local: &mut crate::profile::LocalProfile,
    // M93 (B): chained timestamp, see `compute_winners`.
    #[cfg(feature = "style-profiling")] t: &mut std::time::Instant,
) -> ComputedStyle {

    // M73 bucket (vi): the whole customs block, including the
    // no-customs fast path (one `Rc` clone) — timed so the
    // fast-path cost is visible, not assumed to be zero.
    // M47 Phase 1: share the parent's customs map by `Rc`;
    // only an element that defines customs gets its own map.
    let parent_customs: Rc<HashMap<String, CssValue>> = parent_style
        .map(|p| Rc::clone(&p.custom_properties))
        .unwrap_or_default();

    // Resolve custom properties (own, over parent). Copy-on-write:
    // no raw customs → reuse the parent's `Rc` as-is; otherwise
    // clone the parent map ONCE and resolve the own customs into
    // the copy. The parent's map is never mutated in place, so a
    // sibling sharing it cannot observe the child's customs.
    let customs: Rc<HashMap<String, CssValue>> = if raw_custom.is_empty() {
        parent_customs
    } else {
        let mut map = (*parent_customs).clone();
        let names: Vec<String> = raw_custom.keys().cloned().collect();
        let cyclic = cyclic_customs(&raw_custom);
        for name in &names {
            let mut visiting = Vec::new();
            if let Some(v) = resolve_custom(name, &raw_custom, &parent_customs, &mut visiting, &cyclic) {
                map.insert(name.clone(), v);
            }
            // Cycle/invalid: the custom property becomes unset →
            // parent's value (already in `map`) stands.
        }
        Rc::new(map)
    };
    #[cfg(feature = "style-profiling")]
    {
        let n = std::time::Instant::now();
        local.customs += n - *t;
        *t = n;
        if !raw_custom.is_empty() {
            local.customs_defined += 1;
        }
    }

    // Pre-sized Fx map: the `all_props` loop below inserts ~72
    // entries; growing from empty rehashes 5–6 times per element
    // (M12 Fase C — the style-recompute hotspot is this map, not
    // rule matching: UA-only compute is 3.67 ms of the 4.04 ms
    // full recompute on the resize fixture, before either fix).
    // M73 bucket (iv): starts before the map allocation so the
    // alloc is charged to the fill phase that requires it.
    let mut out = ComputedStyle {
        values: fx_map_with_capacity(80),
        // Cheap Rc clone (one pointer); the loop below still
        // resolves var() against `customs`.
        custom_properties: Rc::clone(&customs),
    };

    // All known properties: start from winners, then fill inherited/initial.
    let all_props = [
        PropertyId::Display, PropertyId::Color, PropertyId::BackgroundColor,
        PropertyId::Background, PropertyId::FontFamily, PropertyId::FontSize,
        PropertyId::FontWeight, PropertyId::FontStyle, PropertyId::LineHeight,
        PropertyId::TextAlign, PropertyId::Width, PropertyId::Height,
        PropertyId::MarginTop, PropertyId::MarginRight, PropertyId::MarginBottom,
        PropertyId::MarginLeft, PropertyId::PaddingTop, PropertyId::PaddingRight,
        PropertyId::PaddingBottom, PropertyId::PaddingLeft, PropertyId::BorderWidth,
        PropertyId::BorderStyle, PropertyId::BorderColor, PropertyId::Opacity,
        PropertyId::Visibility, PropertyId::WhiteSpace,
        // M3 layout properties (all non-inherited).
        PropertyId::Position, PropertyId::Top, PropertyId::Right, PropertyId::Bottom,
        PropertyId::Left, PropertyId::OverflowX, PropertyId::OverflowY,
        PropertyId::BoxSizing, PropertyId::MinWidth, PropertyId::MaxWidth,
        PropertyId::MinHeight, PropertyId::MaxHeight, PropertyId::FlexDirection,
        PropertyId::FlexWrap, PropertyId::JustifyContent, PropertyId::AlignItems,
        PropertyId::AlignContent, PropertyId::AlignSelf, PropertyId::FlexGrow,
        PropertyId::FlexShrink, PropertyId::FlexBasis, PropertyId::Order,
        PropertyId::RowGap, PropertyId::ColumnGap, PropertyId::ZIndex,
        PropertyId::VerticalAlign,
        // M9 grid properties (all non-inherited).
        PropertyId::GridTemplateColumns, PropertyId::GridTemplateRows,
        PropertyId::GridAutoColumns, PropertyId::GridAutoRows, PropertyId::GridAutoFlow,
        PropertyId::GridColumnStart, PropertyId::GridColumnEnd,
        PropertyId::GridRowStart, PropertyId::GridRowEnd,
        PropertyId::JustifyItems, PropertyId::JustifySelf,
        // M4 paint properties (all non-inherited). BorderRadius is
        // a shorthand marker only — the longhands carry the values.
        PropertyId::BackgroundImage, PropertyId::BorderTopLeftRadius,
        PropertyId::BorderTopRightRadius, PropertyId::BorderBottomRightRadius,
        PropertyId::BorderBottomLeftRadius, PropertyId::BoxShadow,
        PropertyId::TextShadow, PropertyId::Transform, PropertyId::TransformOrigin,
    ];
    for prop in all_props {
        // M92 (c): the winner is borrowed from `regular`, not
        // cloned — `resolve_prop` wraps the resolved value in
        // one `Rc` (or clones the parent's / the cached initial).
        let winner = regular.iter().find(|(p, _)| *p == prop).map(|(_, v)| v);
        // `prop` is a known (payload-free) variant here, so the
        // clone is a discriminant copy; it is still needed for
        // the insert below.
        let resolved = resolve_prop(prop.clone(), winner, parent_style, &customs, initials);
        out.values.insert(prop, resolved);
    }
    // M223: container-type/name are stored only when a
    // declaration wins — filling their initials for every
    // element would move the M11 style hash, and readers
    // fall back to the initial value when absent.
    // M265: animation/transition longhands, same
    // store-only-when-won rule (readers fall back to the
    // initial value when absent; M11 hash unmoved).
    for prop in [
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
        // M266: anchor positioning properties, same rule.
        PropertyId::AnchorName,
        PropertyId::PositionAnchor,
        PropertyId::PositionArea,
    ] {
        if let Some(winner) = regular.iter().find(|(p, _)| *p == prop).map(|(_, v)| v) {
            let resolved =
                resolve_prop(prop.clone(), Some(winner), parent_style, &customs, initials);
            out.values.insert(prop, resolved);
        }
    }
    #[cfg(feature = "style-profiling")]
    {
        let n = std::time::Instant::now();
        local.all_props += n - *t;
        *t = n;
    }
    out
}

/// Feed one `CssValue` into a hasher, structurally: the variant
/// tag first (so `Keyword("1")` and `Number(1.0)` can never
/// collide even though their `to_css()` is the same string),
/// then the payload, recursing into `Function`/`List`.
fn feed_value(h: &mut FxHasher, v: &CssValue) {
    match v {
        CssValue::Keyword(s) => {
            h.write_u8(1);
            h.write_usize(s.len());
            h.write(s.as_bytes());
        }
        CssValue::Url(s) => {
            h.write_u8(2);
            h.write_usize(s.len());
            h.write(s.as_bytes());
        }
        CssValue::Str(s) => {
            h.write_u8(3);
            h.write_usize(s.len());
            h.write(s.as_bytes());
        }
        CssValue::Var(s) => {
            h.write_u8(4);
            h.write_usize(s.len());
            h.write(s.as_bytes());
        }
        CssValue::Number(n) => {
            h.write_u8(5);
            h.write_u64(n.to_bits());
        }
        CssValue::Length(n, unit) => {
            h.write_u8(6);
            h.write_u64(n.to_bits());
            feed_unit(h, unit);
        }
        CssValue::Percentage(n) => {
            h.write_u8(7);
            h.write_u64(n.to_bits());
        }
        CssValue::Color(c) => {
            h.write_u8(8);
            h.write_u8(c.r);
            h.write_u8(c.g);
            h.write_u8(c.b);
            h.write_u32(c.a.to_bits());
        }
        CssValue::Function(name, args) => {
            h.write_u8(9);
            h.write_usize(name.len());
            h.write(name.as_bytes());
            h.write_usize(args.len());
            for a in args {
                feed_value(h, a);
            }
        }
        CssValue::List(items) => {
            h.write_u8(10);
            h.write_usize(items.len());
            for it in items {
                feed_value(h, it);
            }
        }
        // M87: parenthesised groups hash distinctly from the
        // flat contents — `calc((10px + 5px) * 2)` and
        // `calc(10px + 5px * 2)` must not share a cache key.
        CssValue::Group(items) => {
            h.write_u8(14);
            h.write_usize(items.len());
            for it in items {
                feed_value(h, it);
            }
        }
        CssValue::Initial => h.write_u8(11),
        CssValue::Inherit => h.write_u8(12),
        CssValue::Unset => h.write_u8(13),
    }
}

fn feed_unit(h: &mut FxHasher, unit: &LengthUnit) {
    match unit {
        LengthUnit::Px => h.write_u8(0),
        LengthUnit::Em => h.write_u8(1),
        LengthUnit::Rem => h.write_u8(2),
        LengthUnit::Percent => h.write_u8(3),
        LengthUnit::Vw => h.write_u8(4),
        LengthUnit::Vh => h.write_u8(5),
        LengthUnit::Vmin => h.write_u8(6),
        LengthUnit::Vmax => h.write_u8(7),
        LengthUnit::Pt => h.write_u8(8),
        LengthUnit::Pc => h.write_u8(9),
        LengthUnit::In => h.write_u8(10),
        LengthUnit::Cm => h.write_u8(11),
        LengthUnit::Mm => h.write_u8(12),
        LengthUnit::Q => h.write_u8(13),
        LengthUnit::Ch => h.write_u8(14),
        LengthUnit::Ex => h.write_u8(15),
        LengthUnit::Cqw => h.write_u8(17),
        LengthUnit::Cqh => h.write_u8(18),
        LengthUnit::Cqi => h.write_u8(19),
        LengthUnit::Cqb => h.write_u8(20),
        LengthUnit::Cqmin => h.write_u8(21),
        LengthUnit::Cqmax => h.write_u8(22),
        LengthUnit::Other(s) => {
            h.write_u8(16);
            h.write_usize(s.len());
            h.write(s.as_bytes());
        }
    }
}

/// Canonical identity hash of one style's FULL contents (M70: moved
/// here from `audit.rs`):
/// all `values` entries (sorted by `PropertyId` DECLARATION
/// order — changed from the M69 debug-name sort by the M70 eval
/// §5 deviation (g): `sort_by_key` does not cache keys, so the
/// debug-name sort called `format!` O(n log n) times per element
/// and made `compute_map` ~3.6x slower; the declaration order is
/// a total order like the debug-name order, so the GROUPING is
/// identical — same distinct counts, only the hash values change)
/// + the `custom_properties` contents (sorted by name).
/// Two styles share an identity iff their computed styles are
/// byte-identical (modulo a 64-bit FxHash collision; `compute_map`
/// resolves hits by full content equality, so collisions are
/// harmless).
pub(crate) fn style_identity(style: &ComputedStyle) -> u64 {
    let mut h = FxHasher::default();
    let mut values: Vec<(&PropertyId, &Rc<CssValue>)> = style.values.iter().collect();
    values.sort_by(|a, b| a.0.cmp(b.0));
    for (prop, value) in values {
        prop.hash(&mut h);
        feed_value(&mut h, value.as_ref());
    }
    let mut customs: Vec<(&String, &CssValue)> = style.custom_properties.iter().collect();
    customs.sort_by_key(|(name, _)| name.as_str());
    for (name, value) in customs {
        h.write_usize(name.len());
        h.write(name.as_bytes());
        feed_value(&mut h, value);
    }
    h.finish()
}

/// M74: the winner snapshot — the complete input to the style
/// build for one element: the cascade winners (regular
/// properties) + the element's own raw custom properties + the
/// parent's winner snapshot. The computed style is a pure
/// function of this snapshot (M74 plan §2: the fill loop reads
/// only the winners, the resolved customs — themselves a
/// function of the parent's customs + this element's raw
/// customs — and the parent's computed values), so two elements
/// with equal snapshots have byte-identical computed styles.
/// The snapshot is stored per DISTINCT winner identity (cheap:
/// ~12 on the wiki fixture) and is what a table hit compares —
/// the hash is never trusted alone.
#[derive(Debug, Clone)]
struct WinnerSnapshot {
    /// Regular winners, sorted by `PropertyId` (canonical order,
    /// so the snapshot is a function of the winner SET).
    regular: Vec<(PropertyId, CssValue)>,
    /// Own raw custom properties, sorted by name.
    raw_custom: Vec<(String, CssValue)>,
    /// Parent's winner snapshot (None at the root).
    parent: Option<Rc<WinnerSnapshot>>,
    /// Identity hash of this snapshot (see `winner_identity`).
    identity: u64,
}

impl PartialEq for WinnerSnapshot {
    fn eq(&self, other: &Self) -> bool {
        // The identity is a deterministic function of the
        // snapshot contents, so different hashes prove the
        // snapshots differ (the converse is checked below).
        if self.identity != other.identity {
            return false;
        }
        if self.regular != other.regular || self.raw_custom != other.raw_custom {
            return false;
        }
        match (&self.parent, &other.parent) {
            (None, None) => true,
            // Parent snapshots are interned per distinct winner
            // identity in the table, so pointer equality is exact
            // in the normal case; the recursive fallback covers
            // parents whose snapshots never entered the table
            // (hash-collision parents).
            (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a == b,
            _ => false,
        }
    }
}

struct WinnerEntry {
    snapshot: Rc<WinnerSnapshot>,
    style: Rc<ComputedStyle>,
}

/// M78: cross-document style sharing cache (Stylo pattern, LRU
/// 32 — `SHARING_CACHE_SIZE`). Maps a sharing key (see
/// `sharing_key`) to the computed style + winner snapshot. Lives
/// on `StyleEngine` and survives across documents: the per-pass
/// winner table (M74) already shares 99.88% within one pass, so
/// this cache only wins across DIFFERENT documents (navigation
/// A -> B, same stylesheets, different DOM).
///
/// Soundness: the key is a pure function of everything matching
/// can observe (tag, all attributes, inline style, parent key
/// chain, and — only when the sheet observes them — tree
/// position), and the value's snapshot identity is a pure
/// function of the winners, so a cached (style, snapshot) is
/// interchangeable with a freshly computed one. A key that maps
/// to two different winner identities would be unsound; the
/// probe (M78, v2) measured UNSOUND = 0 on all three probes
/// before this cache shipped.
///
/// Invalidation: the cache is cleared whenever the compiled
/// rules are rebuilt (`ensure_compiled`) — a stylesheet change
/// or a media-dependent viewport change can never serve stale
/// styles. The viewport itself is not in the key: the compiled
/// rules already bake it in, and a viewport change that matters
/// rebuilds them.
///
/// Capacity: 32 entries; on insert past capacity the least
/// recently used key is evicted (an eviction is
/// correctness-neutral — the element just recomputes).
pub struct SharingCache {
    entries: FxHashMap<u64, (Rc<ComputedStyle>, Rc<WinnerSnapshot>)>,
    order: VecDeque<u64>,
    #[cfg(test)]
    pub hits: u64,
    #[cfg(test)]
    pub misses: u64,
}

impl SharingCache {
    pub const CAPACITY: usize = 4096;

    fn new() -> Self {
        SharingCache {
            entries: FxHashMap::default(),
            order: VecDeque::new(),
            #[cfg(test)]
            hits: 0,
            #[cfg(test)]
            misses: 0,
        }
    }

    /// Look up a key; on a hit the key becomes most recently
    /// used. Returns the cached style + snapshot.
    fn get(&mut self, key: u64) -> Option<(Rc<ComputedStyle>, Rc<WinnerSnapshot>)> {
        // M269: O(1) lookup; eviction is generational (clear
        // at capacity) instead of LRU order maintenance —
        // the working set of one document fits, and a clear
        // only costs one cold pass.
        match self.entries.get(&key) {
            Some((style, snapshot)) => {
                #[cfg(test)]
                {
                    self.hits += 1;
                }
                Some((Rc::clone(style), Rc::clone(snapshot)))
            }
            None => {
                #[cfg(test)]
                {
                    self.misses += 1;
                }
                None
            }
        }
    }

    /// Insert (style, snapshot) under `key`; evicts the least
    /// recently used entry past capacity. Re-inserting an
    /// existing key refreshes its value + recency.
    fn insert(&mut self, key: u64, style: Rc<ComputedStyle>, snapshot: Rc<WinnerSnapshot>) {
        if !self.entries.contains_key(&key) && self.entries.len() >= Self::CAPACITY {
            self.entries.clear();
            self.order.clear();
        }
        self.entries.insert(key, (style, snapshot));
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.entries.len()
    }
}

/// Outcome of one winner-table lookup (M74).
enum WinnerOutcome {
    Hit(Rc<ComputedStyle>, Rc<WinnerSnapshot>),
    Collision,
    Miss,
}

/// Winner-identity hash (M74): the regular winners as
/// (property, value) pairs in canonical order + the raw customs
/// as (name, value) pairs in canonical order + the parent's
/// winner identity. `!important` / origin / specificity / order
/// do NOT belong here: the fill loop never reads them (the
/// winner is the winner — how it won is irrelevant).

/// Stylesheet sensitivity bits for the sharing key (M78): 1 =
/// sibling index, 2 = type index, 4 = sibling combinators, 8 =
/// `:empty`. Scanned from the COMPILED rules (UA + author, the
/// viewport the engine compiles with): a position input enters
/// the key only when the sheet observes it.
fn sharing_sensitivity(compiled: &[CompiledRule]) -> u16 {
    fn scan_compound(c: &veyra_css::CompoundSelector, bits: &mut u16) {
        for pc in &c.pseudo_classes {
            match pc {
                PseudoClass::FirstChild
                | PseudoClass::LastChild
                | PseudoClass::OnlyChild
                | PseudoClass::NthChild(..)
                | PseudoClass::NthLastChild(..) => *bits |= 1,
                PseudoClass::FirstOfType
                | PseudoClass::LastOfType
                | PseudoClass::NthOfType(..) => *bits |= 2,
                PseudoClass::Empty => *bits |= 8,
                // M264: functional pseudos observe whatever
                // their arguments observe (combinators inside
                // included); :has observes descendants/siblings
                // the sharing key cannot predict — bit 2048
                // disables sharing for the pass.
                PseudoClass::Not(args)
                | PseudoClass::Is(args)
                | PseudoClass::Where(args) => {
                    for complex in args {
                        scan_complex(complex, bits);
                    }
                }
                PseudoClass::Has(args) => {
                    *bits |= 2048;
                    for rel in args {
                        scan_complex(&rel.complex, bits);
                    }
                }
                // M264 interaction flags live on the node, not
                // in attributes: bit 256 hashes them.
                PseudoClass::Hover
                | PseudoClass::Active
                | PseudoClass::Focus
                | PseudoClass::FocusVisible
                | PseudoClass::FocusWithin => *bits |= 256,
                // :checked/:disabled/:enabled ride the M252
                // pseudo signature (extended in M264).
                PseudoClass::Checked | PseudoClass::Disabled | PseudoClass::Enabled => {
                    *bits |= 64
                }
                PseudoClass::Target => *bits |= 1024,
                PseudoClass::OnlyOfType | PseudoClass::NthLastOfType(..) => *bits |= 2,
                // Own/ancestor attributes — already in the key
                // chain (tag+attrs per ancestor).
                PseudoClass::Link
                | PseudoClass::AnyLink
                | PseudoClass::Visited
                | PseudoClass::Lang(_)
                | PseudoClass::Dir(_) => {}
                PseudoClass::Modal => *bits |= 16,
                // M262: :popover-open depends on showing state.
                PseudoClass::PopoverOpen => *bits |= 128,
                PseudoClass::Fullscreen => *bits |= 4,
                PseudoClass::Root => {}
                // :defined depends on upgrade state (M251):
                // bit 32 adds it to the sharing key.
                PseudoClass::Defined => *bits |= 32,
                // M252: validity/sibling pseudos depend on
                // live control state: bit 64 hashes the
                // pseudo signature into the sharing key.
                PseudoClass::Valid
                | PseudoClass::Invalid
                | PseudoClass::UserValid
                | PseudoClass::UserInvalid
                | PseudoClass::Required
                | PseudoClass::Optional
                | PseudoClass::ReadOnly
                | PseudoClass::ReadWrite
                | PseudoClass::PlaceholderShown
                | PseudoClass::Default
                | PseudoClass::Indeterminate => *bits |= 64,
            }
        }
    }
    fn scan_complex(complex: &veyra_css::ComplexSelector, bits: &mut u16) {
        for (comb, compound) in &complex.parts {
            if matches!(
                comb,
                Some(Combinator::AdjacentSibling) | Some(Combinator::GeneralSibling)
            ) {
                *bits |= 4;
            }
            scan_compound(compound, bits);
        }
    }
    let mut bits = 0u16;
    for rule in compiled {
        for complex in rule.selectors.0.iter() {
            scan_complex(complex, &mut bits);
        }
    }
    bits
}

/// Would-be cross-document sharing key for one element: everything
/// matching can observe about the element, hashed so the key is
/// computable BEFORE matching (the cache lookup point).
///
/// Always in the key: the parent's sharing key (a hash chain over
/// the full ancestor path — covers descendant/child combinators,
/// since the parent's key covers the parent's tag/attrs/position
/// and so on to the root); the element's tag; ALL attributes
/// (matching looks up by name, so DOM order must not matter —
/// sorted when > 1, in order when ≤ 1 which is already canonical);
/// the raw inline `style` string (no parse — the parse cost stays
/// in `compute_winners`).
///
/// Position inputs ONLY when the stylesheet observes them (`sens`
/// bits from `sharing_sensitivity`): sibling index/total (bit 1),
/// type index/total (bit 2), a rolling hash over the preceding
/// element siblings (bit 4, `prev_hash` — maintained O(1) by
/// `compute_map`, NOT re-walked per element), whether the element
/// has non-comment children (bit 8, `:empty`).
///
/// Deliberately NOT in the key: text content (never affects
/// style), the winner identity (that is what the key must
/// PREDICT — key-match must imply identity-match; the M78 probe
/// measured UNSOUND = 0 on all three probes), and the
/// compiled-rules version / viewport (the cache is cleared
/// whenever the compiled rules are rebuilt, so they can never
/// go stale under a live key).
/// Feed an attribute list into a hasher in canonical order:
/// in DOM order when ≤ 1 attribute (already canonical, no
/// allocation), sorted by name otherwise (matching looks up by
/// name — DOM order must not matter).
fn feed_attrs(h: &mut FxHasher, attrs: &[veyra_dom::Attr]) {
    h.write_usize(attrs.len());
    if attrs.len() <= 1 {
        for a in attrs.iter() {
            h.write_usize(a.name.len()); h.write(a.name.as_bytes());
            h.write_usize(a.value.len()); h.write(a.value.as_bytes());
        }
    } else {
        let mut sorted: Vec<&veyra_dom::Attr> = attrs.iter().collect();
        sorted.sort_by(|a, b| a.name.cmp(&b.name));
        for a in sorted {
            h.write_usize(a.name.len()); h.write(a.name.as_bytes());
            h.write_usize(a.value.len()); h.write(a.value.as_bytes());
        }
    }
}

fn sharing_key(
    node: &NodeRef,
    ctx: &mut MatchContext,
    parent_key: u64,
    sens: u16,
    prev_hash: u64,
    has_hash: u64,
) -> u64 {
    use crate::matching::{sibling_position, type_position};
    let mut h = FxHasher::default();
    h.write_u64(parent_key);
    let mut borrowed = node.borrow();
    h.write(borrowed.tag_name().unwrap_or("").as_bytes());
    if let veyra_dom::NodeKind::Element(data) = &borrowed.kind {
        feed_attrs(&mut h, &data.attributes);
        if let Some(style) = data
            .attributes
            .iter()
            .find(|a| a.name.as_str() == "style")
            .map(|a| a.value.as_str())
        {
            h.write(style.as_bytes());
        }
    }
    if sens & 16 != 0 {
        h.write_u8(borrowed.dialog_modal as u8);
    }
    if sens & 128 != 0 {
        h.write_u8(borrowed.popover_open as u8);
    }
    if sens & 4 != 0 {
        h.write_u8(borrowed.fullscreen as u8);
    }
    if sens & 32 != 0 {
        drop(borrowed);
        h.write_u8(veyra_dom::reactions::is_defined(node) as u8);
        borrowed = node.borrow();
    }
    if sens & 64 != 0 {
        drop(borrowed);
        h.write_u16(veyra_dom::validity::pseudo_signature(node));
        borrowed = node.borrow();
    }
    if sens & 256 != 0 {
        h.write_u8(
            (borrowed.focused as u8)
                | ((borrowed.focus_visible as u8) << 1)
                | ((borrowed.focus_within as u8) << 2)
                | ((borrowed.hover as u8) << 3)
                | ((borrowed.active as u8) << 4),
        );
    }
    // M269: WAAPI/CSS animation overlay declarations feed
    // the cascade (cascade.rs) but live outside attributes —
    // hash them whenever present, or a persistent sharing
    // cache would serve the un-animated style.
    {
        let overlay = crate::animation::animated_declarations_kind(node);
        if !overlay.is_empty() {
            h.write_usize(overlay.len());
            for (prop, value, kind) in &overlay {
                h.write(prop.as_bytes());
                h.write(value.as_bytes());
                h.write_u8(*kind as u8);
            }
        }
    }
    if sens & 1024 != 0 {
        drop(borrowed);
        h.write_u8(crate::matching::matches_target_pub(node) as u8);
        borrowed = node.borrow();
    }
    if sens & 8 != 0 {
        let has_kids = borrowed
            .children
            .iter()
            .any(|c| !matches!(c.borrow().kind, veyra_dom::NodeKind::Comment(_)));
        h.write_u8(has_kids as u8);
    }
    drop(borrowed);
    if sens & 1 != 0 {
        if let Some((i, t)) = sibling_position(node, ctx) {
            h.write_usize(i);
            h.write_usize(t);
        }
    }
    if sens & 2 != 0 {
        if let Some((i, t)) = type_position(node, ctx) {
            h.write_usize(i);
            h.write_usize(t);
        }
    }
    if sens & 4 != 0 {
        h.write_u64(prev_hash);
    }
    if sens & 2048 != 0 {
        h.write_u64(has_hash);
    }
    h.finish()
}

/// M269: observable-subtree hash for :has() — tag, attrs,
/// live state and child sequence of the whole subtree, so
/// any descendant change a relative selector could observe
/// changes the hash. Text content only as presence (:empty).
fn subtree_hash(node: &NodeRef, memo: &mut HashMap<usize, u64>) -> u64 {
    let ptr = Rc::as_ptr(node) as usize;
    if let Some(h) = memo.get(&ptr) {
        return *h;
    }
    let mut h = FxHasher::default();
    let (children, is_element) = {
        let b = node.borrow();
        if b.is_element() {
            h.write(b.tag_name().unwrap_or("").as_bytes());
            if let veyra_dom::NodeKind::Element(data) = &b.kind {
                feed_attrs(&mut h, &data.attributes);
            }
            h.write_u8(
                (b.focused as u8)
                    | ((b.focus_within as u8) << 1)
                    | ((b.hover as u8) << 2)
                    | ((b.active as u8) << 3)
                    | ((b.dialog_modal as u8) << 4)
                    | ((b.popover_open as u8) << 5)
                    | ((b.fullscreen as u8) << 6),
            );
        } else {
            h.write_u8(match &b.kind {
                veyra_dom::NodeKind::Text(_) => 1,
                veyra_dom::NodeKind::Comment(_) => 2,
                _ => 3,
            });
        }
        (b.children.clone(), b.is_element())
    };
    if is_element {
        h.write_u16(veyra_dom::validity::pseudo_signature(node));
        h.write_u8(veyra_dom::reactions::is_defined(node) as u8);
    }
    h.write_usize(children.len());
    for child in &children {
        h.write_u64(subtree_hash(child, memo));
    }
    let out = h.finish();
    memo.insert(ptr, out);
    out
}

fn winner_identity(
    regular: &[(PropertyId, CssValue)],
    raw_custom: &[(String, CssValue)],
    parent_identity: u64,
) -> u64 {
    let mut h = FxHasher::default();
    h.write_u64(parent_identity);
    h.write_usize(regular.len());
    for (prop, value) in regular {
        prop.hash(&mut h);
        feed_value(&mut h, value);
    }
    h.write_usize(raw_custom.len());
    for (name, value) in raw_custom {
        h.write_usize(name.len());
        h.write(name.as_bytes());
        feed_value(&mut h, value);
    }
    h.finish()
}

/// Compare a stored snapshot against fresh winner lists
/// WITHOUT cloning them into an owned snapshot first (the hit
/// path must not allocate): the hit only clones the stored `Rc`s.
fn snapshot_matches(
    stored: &WinnerSnapshot,
    regular: &[(PropertyId, CssValue)],
    raw_custom: &[(String, CssValue)],
    parent: &Option<Rc<WinnerSnapshot>>,
) -> bool {
    stored.regular.as_slice() == regular
        && stored.raw_custom.as_slice() == raw_custom
        && match (&stored.parent, parent) {
            (None, None) => true,
            (Some(a), Some(b)) => Rc::ptr_eq(a, b) || a.as_ref() == b.as_ref(),
            _ => false,
        }
}

/// M74 second level: after a winner-identity miss, share the
/// built style by CONTENT (the M70 table) so the number of
/// distinct stored `Rc`s stays at the content-distinct count
/// (441 on Wikipedia). Winner identities are coarser than
/// content identities — two elements can compute the same style
/// from different winners (e.g. one inherits `color: red`, the
/// other wins it from a rule) — so without this level the map
/// would hold more distinct `Rc`s than the audit's stored
/// accounting counts. Returns the style `Rc` and whether the
/// content was already stored (a hit drops the fresh style;
/// that drop happens inside this call, which the caller times
/// into the (v-b) intern bucket).
fn content_share(
    fresh: ComputedStyle,
    table: &mut FxHashMap<u64, Rc<ComputedStyle>>,
) -> (Rc<ComputedStyle>, bool) {
    let identity = style_identity(&fresh);
    match table.get(&identity) {
        Some(stored) if **stored == fresh => (Rc::clone(stored), true),
        // Content-hash collision: keep the fresh style unshared
        // and leave the table slot untouched (M70 rule).
        Some(_) => (Rc::new(fresh), false),
        None => {
            let rc = Rc::new(fresh);
            table.insert(identity, rc.clone());
            (rc, false)
        }
    }
}

/// M209 A200-M28: composed-tree walk for style computation.
/// Each node carries its shadow scope (shadow-root pointer) or
/// `None` for the document tree. Host first (inheritance
/// source), then its shadow subtree, then light children
/// (assigned nodes are styled in document scope).
fn composed_nodes(root: &NodeRef) -> Vec<(NodeRef, Option<usize>)> {
    fn walk(node: &NodeRef, scope: Option<usize>, out: &mut Vec<(NodeRef, Option<usize>)>) {
        out.push((node.clone(), scope));
        let (children, shadow) = {
            let b = node.borrow();
            (b.children.clone(), b.shadow_root.clone())
        };
        if let Some(sr) = shadow {
            let ptr = Rc::as_ptr(&sr) as usize;
            // M239: the shadow root itself joins the composed
            // list (scope = its own pointer) so shadow_compiled
            // can read its adoptedStyleSheets; compute skips
            // non-elements.
            out.push((sr.clone(), Some(ptr)));
            for child in sr.borrow().children.clone() {
                walk(&child, Some(ptr), out);
            }
        }
        for child in children {
            walk(&child, scope, out);
        }
    }
    let mut out = Vec::new();
    walk(root, None, &mut out);
    out
}

/// M209: compiled rules for one shadow tree — UA origin rules
/// from the document set plus the shadow tree's own `<style>`
/// elements (author origin). Document author rules do NOT
/// match inside shadow trees (encapsulation); inheritance and
/// custom properties still cross via the host parent style.
fn shadow_compiled(
    root_ptr: usize,
    nodes: &[(NodeRef, Option<usize>)],
    compiled: &[CompiledRule],
    viewport: &Viewport,
) -> (Vec<CompiledRule>, RuleIndex) {
    let mut rules: Vec<CompiledRule> = compiled
        .iter()
        .filter(|r| r.origin == Origin::UserAgent)
        .cloned()
        .collect();
    let mut sheets: Vec<(Stylesheet, Origin)> = Vec::new();
    // M239: adopted sheets cascade after the shadow tree's
    // own <style> sheets.
    let mut adopted: Vec<Stylesheet> = Vec::new();
    for (node, scope) in nodes {
        if *scope != Some(root_ptr) {
            continue;
        }
        if matches!(node.borrow().kind, veyra_dom::NodeKind::ShadowRoot { .. }) {
            for state in adopted_sheets_of(node) {
                if let Some(sheet) = materialize_for_cascade(&state) {
                    adopted.push(sheet);
                }
            }
            continue;
        }
        let is_style = node.borrow().tag_name_lower().as_deref() == Some("style");
        if is_style && node.borrow().get_attribute("disabled").is_none() {
            // M239: live state (insertRule mutations apply).
            let state = style_element_sheet(node);
            if let Some(sheet) = materialize_for_cascade(&state) {
                sheets.push((sheet, Origin::Author));
            }
        }
    }
    for sheet in adopted {
        sheets.push((sheet, Origin::Author));
    }
    let base = rules.len();
    let mut shadow_rules = compile_sheets(&sheets, viewport);
    for (i, r) in shadow_rules.iter_mut().enumerate() {
        r.seq = base + i;
    }
    rules.extend(shadow_rules);
    let index = RuleIndex::new(&rules);
    (rules, index)
}

/// M269: per-pass restyle accounting — elements whose
/// winners were actually computed vs served from the
/// persistent sharing cache.
#[derive(Clone, Copy, Default, Debug)]
pub struct PassStats {
    pub restyled: usize,
    pub sharing_hits: usize,
    pub elements: usize,
}

fn compute_map(
    doc: &Document,
    compiled: &[CompiledRule],
    index: &RuleIndex,
    viewport: &Viewport,
    cache: Option<&mut SharingCache>,
    sens: u16,
    inline_attr_allowed: bool,
    container_sizes: &HashMap<usize, (f32, f32)>,
) -> (StyleMap, PassStats) {
    // M223: only pay the ancestor walk when some rule is
    // actually gated by @container.
    let has_container_rules = compiled.iter().any(|r| !r.containers.is_empty());
    // M269: :has() observes descendants/siblings — instead
    // of disabling sharing for the pass (M264), the key
    // carries a subtree hash + following-sibling suffix hash
    // (computed below), so a mutation only invalidates the
    // ancestors/siblings that can actually observe it.
    let mut cache = cache;
    let mut map = StyleMap::default();
    let mut stats = PassStats::default();
    // M92 (c): one initial-value cache for the whole pass —
    // `build_style` resolves ~57 initial values per miss, and
    // the cache makes all but the first 72 of them `Rc` clones.
    let mut initials = InitialCache::new();
    // M77: per-pass local accumulator — all per-element profile
    // writes go here as plain field adds; flushed into the
    // thread-local once at the end of the pass (below). With
    // the feature OFF this binding does not exist.
    #[cfg(feature = "style-profiling")]
    let mut local = crate::profile::LocalProfile::default();
    // One sibling cache for the whole pass (see MatchContext): the
    // DOM does not change during a compute, so per-parent sibling
    // lists built once stay valid for every element.
    let mut ctx = MatchContext::new();
    // Pre-order walk; parent style is looked up from the map built so far.
    // M73 bucket (viii-a): the walk itself, once per pass.
    #[cfg(feature = "style-profiling")]
    let t_walk = std::time::Instant::now();
    let nodes = composed_nodes(&doc.root);
    // M269: per-node :has observable hash = subtree hash
    // chained with following element siblings' subtree
    // hashes (covers :has(+ …) and :has(~ …)).
    let has_hashes: HashMap<usize, u64> = if sens & 2048 != 0 && cache.is_some() {
        let mut memo: HashMap<usize, u64> = HashMap::new();
        let mut out: HashMap<usize, u64> = HashMap::new();
        // Suffix chains per parent, reverse O(n): suffix[node]
        // = hash of following element siblings' subtree hashes.
        let mut suffix: HashMap<usize, u64> = HashMap::new();
        let mut parents_seen: std::collections::HashSet<usize> = Default::default();
        for (node, scope) in &nodes {
            if scope.is_some() || !node.borrow().is_element() {
                continue;
            }
            if let Some(parent) = veyra_dom::composed_parent(node) {
                let pptr = Rc::as_ptr(&parent) as usize;
                if parents_seen.insert(pptr) {
                    let siblings = parent.borrow().children.clone();
                    let mut acc = 0u64;
                    for sib in siblings.iter().rev() {
                        if !sib.borrow().is_element() {
                            continue;
                        }
                        suffix.insert(Rc::as_ptr(sib) as usize, acc);
                        let mut h = FxHasher::default();
                        h.write_u64(subtree_hash(sib, &mut memo));
                        h.write_u64(acc);
                        acc = h.finish();
                    }
                }
            }
        }
        for (node, scope) in &nodes {
            if scope.is_some() || !node.borrow().is_element() {
                continue;
            }
            let mut h = FxHasher::default();
            h.write_u64(subtree_hash(node, &mut memo));
            h.write_u64(suffix.get(&(Rc::as_ptr(node) as usize)).copied().unwrap_or(0));
            out.insert(Rc::as_ptr(node) as usize, h.finish());
        }
        out
    } else {
        HashMap::new()
    };
    let mut shadow_scopes: FxHashMap<usize, (Vec<CompiledRule>, RuleIndex)> = FxHashMap::default();
    #[cfg(feature = "style-profiling")]
    {
        local.walk += t_walk.elapsed();
    }
    // Map from node ptr to computed style, for parent lookup.
    let mut by_ptr: FxHashMap<usize, Rc<ComputedStyle>> = FxHashMap::default();
    // M78: per-pass map from node ptr to sharing key
    // (parents' keys feed their children's keys) + rolling hash
    // over preceding element siblings, per parent pointer —
    // only used when sens bit 4 is set. Pre-order visit order
    // makes a parent's children consecutive in the loop, so the
    // roll is O(1) amortized per element. Both maps stay empty
    // when the caller passes no cache (`compute_node`) — no key
    // is ever computed there.
    let mut by_ptr_key: FxHashMap<usize, u64> = FxHashMap::default();
    let mut roll: FxHashMap<usize, u64> = FxHashMap::default();
    // M74: map from node ptr to the element's winner snapshot,
    // for the child's parent identity.
    let mut by_ptr_snapshot: FxHashMap<usize, Rc<WinnerSnapshot>> = FxHashMap::default();
    // M74: per-pass winner-identity table — identical winner
    // snapshots share one `Rc<ComputedStyle>` without building
    // the style at all. The table dies with the pass (no
    // invalidation problem: the whole `StyleMap` is cached by
    // `StyleEngine::compute` and `map.clone()` is Rc clones).
    // A hit is resolved by equality on the winner snapshot
    // (see `snapshot_matches`), never by the hash alone — a
    // collision is correctness-neutral (worst case: one element
    // stays unshared). A colliding snapshot never overwrites
    // the stored entry.
    let mut winner_table: FxHashMap<u64, WinnerEntry> = FxHashMap::default();
    // M70 content table, second level (see `content_share`).
    let mut content_table: FxHashMap<u64, Rc<ComputedStyle>> = FxHashMap::default();
    for (node, scope) in &nodes {
        let node = node.clone();
        let scope = *scope;
        if !node.borrow().is_element() {
            continue;
        }
        #[cfg(feature = "style-profiling")]
        {
            local.elements += 1;
        }
        // M73 bucket (viii-b), part 1: the parent-style lookup.
        // M93 (B): the per-element chain opens here — one
        // `Instant::now()` read; every stamp below closes one
        // bucket and opens the next. The work between two stamps
        // (sharing check, raw_sorted prep, match dispatch, cache
        // insert) lands in the FOLLOWING bucket's interval;
        // the inter-element loop work stays untimed, in the
        // remainder. With the feature off this binding and all
        // stamps vanish.
        #[cfg(feature = "style-profiling")]
        let mut t = std::time::Instant::now();
        let parent_key = veyra_dom::composed_parent(&node).map(|p| Rc::as_ptr(&p) as usize);
        let parent_style = parent_key.and_then(|k| by_ptr.get(&k).cloned());
        let parent_snapshot = parent_key.and_then(|k| by_ptr_snapshot.get(&k).cloned());
        #[cfg(feature = "style-profiling")]
        {
            let n = std::time::Instant::now();
            local.plumbing += n - t;
            t = n;
        }
        // M78: the sharing key is computed BEFORE matching
        // (the cache lookup point); the parent's key comes from
        // the map above (pre-order walk guarantees it is there).
        // On a hit the cached (style, snapshot) is used as-is
        // and collect/winners/identity/all_props are all skipped
        // — the key is a pure function of everything matching
        // can observe, and the snapshot identity is a pure
        // function of the winners, so the cached pair is
        // interchangeable with a freshly computed one.
        let mut sharing_key_value = 0u64;
        let mut sharing_hit: Option<(Rc<ComputedStyle>, Rc<WinnerSnapshot>)> = None;
        if scope.is_none() {
            if let Some(c) = cache.as_mut() {
            let pk = parent_key
                .and_then(|k| by_ptr_key.get(&k).copied())
                .unwrap_or(0);
            let parent_ptr = parent_key.unwrap_or(0);
            let prev_hash = roll.get(&parent_ptr).copied().unwrap_or(0);
            // M269: structural key (ancestor chain) excludes
            // the :has hash — otherwise one deep mutation
            // changes every ancestor's key and invalidates
            // the whole document through the chain. The
            // lookup key mixes the node's own :has hash in;
            // children chain from the structural key, and
            // inheritance correctness rides the parent
            // snapshot identity in winner identity... but a
            // sharing hit skips winners, so the parent's
            // resolved style must also be in the lookup key:
            // mix the parent snapshot identity in too.
            let structural = sharing_key(&node, &mut ctx, pk, sens, prev_hash, 0);
            by_ptr_key.insert(Rc::as_ptr(&node) as usize, structural);
            let mut lh = FxHasher::default();
            lh.write_u64(structural);
            lh.write_u64(has_hashes.get(&(Rc::as_ptr(&node) as usize)).copied().unwrap_or(0));
            lh.write_u64(parent_snapshot.as_ref().map(|s| s.identity).unwrap_or(0));
            let k = lh.finish();
            sharing_key_value = k;
            if sens & 4 != 0 {
                let mut rh = FxHasher::default();
                rh.write_u64(prev_hash);
                {
                    let borrowed = node.borrow();
                    rh.write(borrowed.tag_name().unwrap_or("").as_bytes());
                    if let veyra_dom::NodeKind::Element(data) = &borrowed.kind {
                        feed_attrs(&mut rh, &data.attributes);
                    }
                    // M264: a preceding sibling's live state is
                    // observable through sibling combinators
                    // (`input:checked ~ label`) — hash it too.
                    rh.write_u8(
                        (borrowed.focused as u8)
                            | ((borrowed.focus_within as u8) << 1)
                            | ((borrowed.hover as u8) << 2)
                            | ((borrowed.active as u8) << 3)
                            | ((borrowed.dialog_modal as u8) << 4)
                            | ((borrowed.popover_open as u8) << 5)
                            | ((borrowed.fullscreen as u8) << 6),
                    );
                }
                if sens & 64 != 0 {
                    rh.write_u16(veyra_dom::validity::pseudo_signature(&node));
                }
                roll.insert(parent_ptr, rh.finish());
            }
            sharing_hit = c.get(k);
            }
        }
        stats.elements += 1;
        if let Some((style, snapshot)) = sharing_hit {
            stats.sharing_hits += 1;
            // A sharing hit still populates BOTH maps (the
            // child's parent identity comes from the snapshot,
            // and its parent key is already in `by_ptr_key`
            // above) — the same tail as the miss path, minus
            // the work that was skipped.
            #[cfg(feature = "style-profiling")]
            {
                local.sharing_hits += 1;
            }
            by_ptr.insert(Rc::as_ptr(&node) as usize, style.clone());
            by_ptr_snapshot.insert(Rc::as_ptr(&node) as usize, snapshot);
            map.entries.push((node, style));
            continue;
        }
        let scoped = scope.map(|ptr| {
            shadow_scopes
                .entry(ptr)
                .or_insert_with(|| shadow_compiled(ptr, &nodes, compiled, viewport))
        });
        let (eff_compiled, eff_index) = match &scoped {
            Some((rules, idx)) => (rules.as_slice(), idx),
            None => (compiled, index),
        };
        // M223: ancestor containers, nearest first, from the
        // styles computed so far in this pass (pre-order walk
        // guarantees ancestors are done).
        // M228: also collect when this element's inline style
        // uses cq units (sheet-level cq/container-type is
        // already in has_container_rules).
        let inline_cq = node
            .borrow()
            .get_attribute("style")
            .is_some_and(|v| {
                let l = v.to_ascii_lowercase();
                l.contains("cqw") || l.contains("cqh") || l.contains("cqi")
                    || l.contains("cqb") || l.contains("cqmin") || l.contains("cqmax")
            });
        let ancestors: Vec<AncestorContainer> = if has_container_rules || inline_cq {
            let mut list = Vec::new();
            let mut cur = veyra_dom::composed_parent(&node);
            while let Some(anc) = cur {
                let aptr = Rc::as_ptr(&anc) as usize;
                if let Some(astyle) = by_ptr.get(&aptr) {
                    let ctype = astyle
                        .get(PropertyId::ContainerType)
                        .map(|v| v.to_css())
                        .unwrap_or_else(|| "normal".to_string());
                    let is_size = ctype == "inline-size" || ctype == "size";
                    let cname = astyle
                        .get(PropertyId::ContainerName)
                        .map(|v| v.to_css())
                        .filter(|n| n != "none");
                    let size = if is_size {
                        container_sizes.get(&aptr).copied().or_else(|| {
                            // Pre-layout fallback: definite px
                            // width/height from computed style.
                            let px = |prop: PropertyId| match astyle.get(prop) {
                                Some(CssValue::Length(v, LengthUnit::Px)) => Some(*v as f32),
                                _ => None,
                            };
                            match (px(PropertyId::Width), px(PropertyId::Height)) {
                                (Some(w), Some(h)) => Some((w, h)),
                                (Some(w), None) if ctype == "inline-size" => {
                                    Some((w, 0.0))
                                }
                                _ => None,
                            }
                        })
                    } else {
                        None
                    };
                    // container-name may list several names;
                    // register one entry per name (plus the
                    // unnamed entry) at this depth. M228:
                    // non-size ancestors register too — they
                    // are style containers.
                    let names: Vec<Option<String>> = match &cname {
                        Some(n) => {
                            let mut v: Vec<Option<String>> =
                                n.split_whitespace().map(|x| Some(x.to_string())).collect();
                            v.push(None);
                            v
                        }
                        None => vec![None],
                    };
                    for name in names {
                        list.push(AncestorContainer {
                            name,
                            inline_only: ctype == "inline-size",
                            size,
                            is_size_container: is_size,
                            style: Rc::clone(astyle),
                        });
                    }
                }
                cur = veyra_dom::composed_parent(&anc);
            }
            list
        } else {
            Vec::new()
        };
        stats.restyled += 1;
        let (mut regular, mut raw_custom) = compute_winners(
            &node,
            eff_compiled,
            eff_index,
            &mut ctx,
            inline_attr_allowed,
            &ancestors,
            #[cfg(feature = "style-profiling")]
            &mut local,
            #[cfg(feature = "style-profiling")]
            &mut t,
        );
        // M228: resolve cq units against the nearest size
        // container before identity/build, so sharing sees px.
        if has_container_rules || inline_cq {
            let cq = ancestors
                .iter()
                .find(|c| c.is_size_container)
                .and_then(|c| c.size);
            for (_, v) in regular.iter_mut() {
                if contains_cq(v) {
                    *v = rewrite_cq(v, cq, viewport);
                }
            }
            for v in raw_custom.values_mut() {
                if contains_cq(v) {
                    *v = rewrite_cq(v, cq, viewport);
                }
            }
        }
        // M74 bucket (v-a): the winner-identity hash itself
        // (hash of ~4 winners + raw customs + parent identity —
        // not the 72-entry style M73 hashed). M93 (B): the chain
        // makes the raw_sorted clone+sort part of this bucket's
        // interval — it prepares this hash's input, and the
        // stamp below is the first read after it.
        let mut raw_sorted: Vec<(String, CssValue)> =
            raw_custom.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        raw_sorted.sort_by(|a, b| a.0.cmp(&b.0));
        let parent_identity = parent_snapshot.as_ref().map(|s| s.identity).unwrap_or(0);
        let identity = winner_identity(&regular, &raw_sorted, parent_identity);
        #[cfg(feature = "style-profiling")]
        {
            let n = std::time::Instant::now();
            local.identity += n - t;
            t = n;
        }
        // M74 bucket (v-b): the winner-table lookup (and, on a
        // miss, the content-table lookup in `content_share`).
        // The lookup timer stops BEFORE the fresh-drop on the
        // hit path: the drop is bucket (v-c) below, timed
        // separately, so (v-b) and (v-c) never double-count.
        let outcome = match winner_table.get(&identity) {
            Some(entry)
                if snapshot_matches(&entry.snapshot, &regular, &raw_sorted, &parent_snapshot) =>
            {
                WinnerOutcome::Hit(Rc::clone(&entry.style), Rc::clone(&entry.snapshot))
            }
            Some(_) => WinnerOutcome::Collision,
            None => WinnerOutcome::Miss,
        };
        #[cfg(feature = "style-profiling")]
        {
            let n = std::time::Instant::now();
            local.intern += n - t;
            t = n;
        }
        let (style, my_snapshot) = match outcome {
            WinnerOutcome::Hit(style, snapshot) => {
                #[cfg(feature = "style-profiling")]
                {
                    local.intern_hits += 1;
                }
                // M74 bucket (v-c): on a hit the fresh winners
                // are discarded — no style was built, so this is
                // just the small winner vecs + the (usually
                // empty) raw-customs map. The explicit drop is
                // cfg-gated: with the feature off this arm is
                // exactly the two `Rc` clones (the vecs drop at
                // the end of the iteration, as before).
                #[cfg(feature = "style-profiling")]
                {
                    drop(regular);
                    drop(raw_sorted);
                    drop(raw_custom);
                    let n = std::time::Instant::now();
                    local.drop_fresh += n - t;
                    t = n;
                }
                (style, snapshot)
            }
            WinnerOutcome::Collision => {
                #[cfg(feature = "style-profiling")]
                {
                    local.intern_collisions += 1;
                }
                // Winner-hash collision: build, share by content
                // if possible, but do NOT overwrite the stored
                // winner entry.
                let fresh = build_style(
                    &regular,
                    &raw_custom,
                    parent_style.as_deref(),
                    &mut initials,
                    #[cfg(feature = "style-profiling")]
                    &mut local,
                    #[cfg(feature = "style-profiling")]
                    &mut t,
                );
                let (style, _) = content_share(fresh, &mut content_table);
                #[cfg(feature = "style-profiling")]
                {
                    let n = std::time::Instant::now();
                    local.intern += n - t;
                    t = n;
                }
                let snapshot = Rc::new(WinnerSnapshot {
                    regular,
                    raw_custom: raw_sorted,
                    parent: parent_snapshot,
                    identity,
                });
                (style, snapshot)
            }
            WinnerOutcome::Miss => {
                #[cfg(feature = "style-profiling")]
                {
                    local.intern_misses += 1;
                }
                let fresh = build_style(
                    &regular,
                    &raw_custom,
                    parent_style.as_deref(),
                    &mut initials,
                    #[cfg(feature = "style-profiling")]
                    &mut local,
                    #[cfg(feature = "style-profiling")]
                    &mut t,
                );
                let (style, _) = content_share(fresh, &mut content_table);
                #[cfg(feature = "style-profiling")]
                {
                    let n = std::time::Instant::now();
                    local.intern += n - t;
                    t = n;
                }
                let snapshot = Rc::new(WinnerSnapshot {
                    regular,
                    raw_custom: raw_sorted,
                    parent: parent_snapshot,
                    identity,
                });
                winner_table.insert(
                    identity,
                    WinnerEntry {
                        snapshot: Rc::clone(&snapshot),
                        style: style.clone(),
                    },
                );
                (style, snapshot)
            }
        };
        // M78: populate the sharing cache on every
        // resolution (winner hit, collision, or miss) — the next
        // document with the same key gets the hit. A
        // winner-table hit inserts under THIS element's key (its
        // key may differ from the first element's — e.g. same
        // winners via different tags).
        if let Some(c) = cache.as_mut() {
            c.insert(
                sharing_key_value,
                Rc::clone(&style),
                Rc::clone(&my_snapshot),
            );
        }
        // M73 bucket (viii-b), part 2: recording the style.
        by_ptr.insert(Rc::as_ptr(&node) as usize, style.clone());
        by_ptr_snapshot.insert(Rc::as_ptr(&node) as usize, my_snapshot);
        map.entries.push((node, style));
        #[cfg(feature = "style-profiling")]
        {
            let n = std::time::Instant::now();
            local.plumbing += n - t;
            t = n;
        }
    }
    // M77: one flush per pass — the only TLS write in the
    // whole pass (plus reset/take, called by the bench).
    #[cfg(feature = "style-profiling")]
    crate::profile::flush_local(&local);
    (map, stats)
}

pub struct StyleEngine {
    pub stylesheets: Vec<(Stylesheet, Origin)>,
    pub version: u64,
    pub dirty: bool,
    /// Viewport the compiled rules were evaluated against (M12
    /// Fase B). `set_viewport` updates it; styles are only
    /// recomputed when the sheets are media-dependent.
    pub viewport: Viewport,
    /// True when any `@media` condition in the current sheets
    /// changes value across viewports (probed at extreme
    /// viewports — see `sheets_are_media_dependent`). When false,
    /// a resize can never change the cascade, so `set_viewport`
    /// does not dirty the engine.
    has_media_dependent_rules: bool,
    cached: Option<StyleMap>,
    cached_doc_ptr: usize,
    /// Compiled rules + index, built lazily from `stylesheets`
    /// when the sheets change (see `ensure_compiled`). Rebuilt on
    /// `mark_dirty`; `None` means "not built yet".
    compiled: Option<(Vec<CompiledRule>, RuleIndex)>,
    /// M78: cross-document sharing cache (LRU 32) + the
    /// sensitivity mask of the CURRENT compiled rules (see
    /// `sharing_sensitivity`). Both are refreshed in
    /// `ensure_compiled` whenever the rules are rebuilt.
    sharing_cache: SharingCache,
    sensitivity: u16,
    /// M202: CSP style-src-attr gate for this document
    /// (default allowed; the engine sets it per document).
    inline_style_attr_allowed: bool,
    /// M223: laid-out container sizes by node pointer, fed
    /// back by the engine after layout. Empty until the
    /// first layout pass (definite-px fallback applies).
    container_sizes: HashMap<usize, (f32, f32)>,
    /// M223: any `@container` rule in the current sheets.
    has_container_rules: bool,
    /// M269: fingerprint of the current sheet set; an
    /// unchanged set keeps compiled rules + sharing cache.
    sheets_fingerprint: u64,
    /// M269: viewport the compiled rules were built against.
    compiled_viewport: Option<Viewport>,
    /// M269: restyle accounting of the last compute pass.
    pub last_pass: PassStats,
}

fn sheets_fingerprint(sheets: &[(Stylesheet, Origin)]) -> u64 {
    let mut h = FxHasher::default();
    h.write_usize(sheets.len());
    for (sheet, origin) in sheets {
        h.write_u8(*origin as u8);
        h.write(sheet.to_css().as_bytes());
    }
    h.finish()
}

impl StyleEngine {
    pub fn new() -> Self {
        StyleEngine {
            stylesheets: vec![(user_agent_stylesheet(), Origin::UserAgent)],
            version: 0,
            dirty: true,
            viewport: Viewport::default(),
            has_media_dependent_rules: false,
            cached: None,
            cached_doc_ptr: 0,
            compiled: None,
            sharing_cache: SharingCache::new(),
            sensitivity: 0,
            inline_style_attr_allowed: true,
            container_sizes: HashMap::new(),
            has_container_rules: false,
            sheets_fingerprint: 0,
            compiled_viewport: None,
            last_pass: PassStats::default(),
        }
    }

    pub fn add_author_stylesheet(&mut self, sheet: Stylesheet) {
        self.stylesheets.push((sheet, Origin::Author));
        self.has_media_dependent_rules = sheets_are_media_dependent(&self.stylesheets);
        self.has_container_rules = sheets_have_container_rules(&self.stylesheets);
        self.sheets_fingerprint = sheets_fingerprint(&self.stylesheets);
        self.invalidate_compiled();
    }

    /// Replace the whole sheet set (what `Engine` does per
    /// document) and refresh the media-dependence flag.
    pub fn set_stylesheets(&mut self, sheets: Vec<(Stylesheet, Origin)>) {
        // M269: sheets dirty tracking — the engine rebuilds
        // this list on every mutation flush; an unchanged
        // set must keep compiled rules and the persistent
        // sharing cache, or every small mutation pays a full
        // recompile + cold restyle.
        let unchanged = sheets == self.stylesheets;
        let fp = if unchanged { self.sheets_fingerprint } else { sheets_fingerprint(&sheets) };
        self.stylesheets = sheets;
        self.has_media_dependent_rules = sheets_are_media_dependent(&self.stylesheets);
        self.has_container_rules = sheets_have_container_rules(&self.stylesheets);
        if fp != self.sheets_fingerprint {
            self.sheets_fingerprint = fp;
            self.invalidate_compiled();
        } else {
            self.dirty = true;
        }
    }

    /// M223: does any sheet carry an `@container` rule?
    pub fn has_container_rules(&self) -> bool {
        self.has_container_rules
    }

    /// M223: feed laid-out container sizes back (node
    /// pointer -> content-box size). Returns true when the
    /// sizes changed and styles were dirtied for a
    /// container-aware recompute.
    pub fn set_container_sizes(&mut self, sizes: HashMap<usize, (f32, f32)>) -> bool {
        if sizes == self.container_sizes {
            return false;
        }
        self.container_sizes = sizes;
        if self.has_container_rules {
            self.dirty = true;
            true
        } else {
            false
        }
    }

    /// Does any `@media` condition in the current sheets depend
    /// on the viewport? (A resize only needs to recompute styles
    /// when this is true.)
    pub fn has_media_dependent_rules(&self) -> bool {
        self.has_media_dependent_rules
    }

    /// Set the viewport styles are evaluated against. Returns
    /// `true` when the engine was dirtied (viewport changed AND
    /// the sheets are media-dependent); `false` when the viewport
    /// is unchanged or no rule can depend on it — in that case
    /// the cached styles stay valid and no recompute is needed.
    pub fn set_viewport(&mut self, viewport: Viewport) -> bool {
        if viewport == self.viewport {
            return false;
        }
        self.viewport = viewport;
        if self.has_media_dependent_rules || self.has_container_rules {
            self.invalidate_compiled();
            true
        } else {
            false
        }
    }

    /// M202: set the CSP style-src-attr gate. A change
    /// dirties the engine (cached styles were computed under
    /// the other gate).
    pub fn set_inline_style_attr_allowed(&mut self, allowed: bool) {
        if self.inline_style_attr_allowed != allowed {
            self.inline_style_attr_allowed = allowed;
            self.dirty = true;
        }
    }

    /// DOM mutation invalidation: styles recompute, but
    /// compiled rules + sharing cache survive (M269) — the
    /// sharing key is a pure function of observable inputs,
    /// so unchanged subtrees hit instead of restyling.
    pub fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    fn invalidate_compiled(&mut self) {
        self.dirty = true;
        self.compiled = None;
        self.compiled_viewport = None;
    }

    pub fn is_dirty(&self) -> bool {
        self.dirty
    }

    /// Build the compiled rules + index if the sheets changed.
    /// Compilation is once per sheet set, not once per element.
    fn ensure_compiled(&mut self) {
        if self.compiled.is_some()
            && self.compiled_viewport != Some(self.viewport)
            && (self.has_media_dependent_rules || self.has_container_rules)
        {
            self.compiled = None;
        }
        if self.compiled.is_none() {
            let rules = compile_sheets(&self.stylesheets, &self.viewport);
            let index = RuleIndex::new(&rules);
            // M78: the compiled rules changed (stylesheet or a
            // media-dependent viewport change) — the sharing
            // cache's keys were computed under the old rules, so
            // it is cleared, and the sensitivity mask is
            // recomputed from the new rules.
            self.sensitivity = sharing_sensitivity(&rules);
            self.sharing_cache.clear();
            self.compiled_viewport = Some(self.viewport);
            self.compiled = Some((rules, index));
        }
    }

    pub fn compute(&mut self, doc: &Document) -> StyleMap {
        let ptr = Rc::as_ptr(&doc.root) as usize;
        if !self.dirty {
            if let Some(cached) = &self.cached {
                if self.cached_doc_ptr == ptr {
                    return cached.clone();
                }
            }
        }
        // M47 Phase 2: drop the old cached map BEFORE building the
        // new one — otherwise old + new coexist through the whole
        // `compute_map` build (the transient double-buffering peak,
        // ~+134 MB on Wikipedia post-Phase 1). The compiled rules
        // are untouched: they are small and `compute_map` needs them.
        self.cached = None;
        self.cached_doc_ptr = 0;
        self.ensure_compiled();
        let (compiled, index) = self.compiled.as_ref().unwrap();
        // M78: the production path — the sharing cache survives
        // across documents on this engine (the cross-document
        // win); the whole-map cache above already covers the
        // same document.
        // M202: with the style-attr gate closed the winners
        // differ for the same sharing key — bypass the
        // sharing cache entirely for that pass.
        let (map, stats) = compute_map(
            doc,
            compiled,
            index,
            &self.viewport,
            if self.inline_style_attr_allowed && !self.has_container_rules {
                // M223: the sharing key cannot see ancestor
                // containers — bypass while @container rules
                // exist (winner identity still dedupes).
                Some(&mut self.sharing_cache)
            } else {
                None
            },
            self.sensitivity,
            self.inline_style_attr_allowed,
            &self.container_sizes,
        );
        self.last_pass = stats;
        self.cached = Some(map.clone());
        self.cached_doc_ptr = ptr;
        self.dirty = false;
        self.version += 1;
        map
    }

    pub fn compute_node(&mut self, doc: &Document, node: &NodeRef) -> ComputedStyle {
        // Walk from the root to the node, computing along the path.
        self.ensure_compiled();
        let (compiled, index) = self.compiled.as_ref().unwrap();
        // M78: a standalone query — it does NOT participate in
        // cross-document sharing (None): the bench's timed passes
        // and the reconcile test call this, and they must stay
        // cold-comparable (a warm sharing cache would make the
        // anchor wall a warm-repeat median and skip the
        // collect/winners work the reconcile test asserts).
        // Production style computation goes through `compute()`.
        let (map, _stats) = compute_map(
            doc,
            compiled,
            index,
            &self.viewport,
            None,
            0,
            self.inline_style_attr_allowed,
            &self.container_sizes,
        );
        map.get(node).cloned().unwrap_or_default()
    }
}

/// Is any `@media` condition in these sheets viewport-
/// dependent? A condition is dependent when it evaluates
/// differently at different viewports. Probed at four extreme
/// viewports — (1,1), (100000,1), (1,100000), (100000,100000) —
/// which separate every supported feature: width features differ
/// between the 1px and 100000px widths, height features between
/// the heights, `orientation` between (100000,1) landscape and
/// (1,100000) portrait. Static conditions (`screen`, `all`,
/// `print`, malformed, `prefers-*`, …) agree at all four probes.
/// Nested `@media` is walked recursively; `@supports` is
/// treated as applying, so media rules inside it count —
/// a conservative over-approximation (M147 evaluates the
/// condition at compile time, so a false `@supports` never
/// compiles its inner rules; this probe may still report a
/// sheet dependent when it is not, which only costs
/// cross-viewport sharing, never correctness).
/// M223: any `@container` rule anywhere in the sheets
/// (nested included)?
fn sheets_have_container_rules(sheets: &[(Stylesheet, Origin)]) -> bool {
    // M228: container-dependence is wider than @container
    // rules — a container-type/name declaration or a cq unit
    // anywhere also makes styles depend on ancestors (sharing
    // bypass + ancestor collection + size-feedback dirtying).
    fn walk(rules: &[CssRule]) -> bool {
        rules.iter().any(|r| match r {
            CssRule::Container { .. } => true,
            CssRule::Style(style) => style.declarations.declarations.iter().any(|d| {
                matches!(
                    d.property.as_str(),
                    "container-type" | "container-name" | "container"
                ) || contains_cq(&d.value)
            }),
            CssRule::Media { rules, .. }
            | CssRule::Supports { rules, .. }
            | CssRule::Layer { rules, .. } => walk(rules),
            _ => false,
        })
    }
    sheets.iter().any(|(sheet, _)| walk(&sheet.rules))
}

fn sheets_are_media_dependent(sheets: &[(Stylesheet, Origin)]) -> bool {
    // M207 A200-M27: probes must vary color-scheme and
    // reduced-motion too, or a prefers-* sheet looks static and
    // set_viewport never dirties (stale color-scheme).
    const PROBES: [Viewport; 6] = [
        Viewport {
            width: 1.0,
            height: 1.0,
            color_scheme: ColorScheme::Light,
            reduced_motion: ReducedMotion::NoPreference,
        },
        Viewport {
            width: 100_000.0,
            height: 1.0,
            color_scheme: ColorScheme::Light,
            reduced_motion: ReducedMotion::NoPreference,
        },
        Viewport {
            width: 1.0,
            height: 100_000.0,
            color_scheme: ColorScheme::Light,
            reduced_motion: ReducedMotion::NoPreference,
        },
        Viewport {
            width: 100_000.0,
            height: 100_000.0,
            color_scheme: ColorScheme::Light,
            reduced_motion: ReducedMotion::NoPreference,
        },
        Viewport {
            width: 1.0,
            height: 1.0,
            color_scheme: ColorScheme::Dark,
            reduced_motion: ReducedMotion::NoPreference,
        },
        Viewport {
            width: 1.0,
            height: 1.0,
            color_scheme: ColorScheme::Light,
            reduced_motion: ReducedMotion::Reduce,
        },
    ];
    fn rules_dependent(rules: &[CssRule]) -> bool {
        for rule in rules {
            match rule {
                CssRule::Media { condition, rules } => {
                    let first = media_query_applies(condition, &PROBES[0]);
                    if PROBES[1..]
                        .iter()
                        .any(|vp| media_query_applies(condition, vp) != first)
                    {
                        return true;
                    }
                    if rules_dependent(rules) {
                        return true;
                    }
                }
                CssRule::Supports { rules, .. } => {
                    if rules_dependent(rules) {
                        return true;
                    }
                }
                _ => {}
            }
        }
        false
    }
    sheets.iter().any(|(sheet, _)| rules_dependent(&sheet.rules))
}

impl Default for StyleEngine {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc_from(html: &str) -> Document {
        veyra_html::parse_document(html).document
    }


    /// M269 oracle: incremental (persistent sharing cache)
    /// vs fresh full recompute must agree on every element,
    /// while a one-node mutation restyles only a small
    /// budget. Covers class mutation, :has descendant
    /// mutation, and sheet change invalidation.
    #[test]
    fn m269_invalidation_oracle_and_budget() {
        let css = ".hot { color: #ff0000 } div:has(> .hot) { background-color: #00ff00 }                    section:has(+ .hot) { border-top-width: 3px } p { margin-top: 2px }";
        let mut html = String::from("<body>");
        for i in 0..200 {
            html.push_str(&format!("<div id=d{i}><p>x</p><span>y</span></div>"));
        }
        html.push_str("<section id=s></section><i id=tail></i></body>");
        let doc = doc_from(&html);
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(css));
        let _ = engine.compute(&doc);
        // Mutate one deep node: its ancestors' :has flips.
        // Budget note: section:has(+ .hot) makes following
        // siblings observable, so ~100 preceding divs
        // restyle; their children still hit (parent style
        // unchanged). Without sibling-:has the budget is
        // single digits.
        let d100 = doc.get_elements_by_tag_name("div")[100].clone();
        let p100 = d100.borrow().children[0].clone();
        p100.borrow_mut().set_attribute("class", "hot");
        engine.mark_dirty();
        let map = engine.compute(&doc);
        assert!(
            engine.last_pass.restyled < 150,
            "restyled {} of {}",
            engine.last_pass.restyled,
            engine.last_pass.elements
        );
        assert_eq!(
            map.get(&d100).unwrap().get_str("background-color").unwrap().to_css(),
            "#00ff00"
        );
        // Oracle: fresh engine, full recompute, every style equal.
        let mut fresh = StyleEngine::new();
        fresh.add_author_stylesheet(Stylesheet::parse(css));
        let oracle = fresh.compute(&doc);
        assert_eq!(map.entries.len(), oracle.entries.len());
        for ((n1, s1), (n2, s2)) in map.entries.iter().zip(oracle.entries.iter()) {
            assert!(Rc::ptr_eq(n1, n2));
            assert_eq!(**s1, **s2);
        }
        // Sheet change invalidates: new rule applies.
        engine.set_stylesheets(vec![
            (user_agent_stylesheet(), Origin::UserAgent),
            (Stylesheet::parse("p { color: #0000ff }"), Origin::Author),
        ]);
        let map2 = engine.compute(&doc);
        assert_eq!(
            map2.get(&p100).unwrap().get_str("color").unwrap().to_css(),
            "#0000ff"
        );
    }

    #[test]
    fn ua_defaults() {
        let mut engine = StyleEngine::new();
        let doc = doc_from("<div><span>x</span></div><head></head>");
        let map = engine.compute(&doc);
        let div = doc.get_elements_by_tag_name("div")[0].clone();
        let span = doc.get_elements_by_tag_name("span")[0].clone();
        assert_eq!(map.get(&div).unwrap().get_str("display").unwrap().to_css(), "block");
        assert_eq!(map.get(&span).unwrap().get_str("display").unwrap().to_css(), "inline");
        let head = doc.get_elements_by_tag_name("head")[0].clone();
        assert_eq!(map.get(&head).unwrap().get_str("display").unwrap().to_css(), "none");
        assert_eq!(map.get(&div).unwrap().get_str("font-size").unwrap().to_css(), "16px");
    }

    #[test]
    fn m209_ua_template_hidden_and_block_defaults() {
        let mut engine = StyleEngine::new();
        let doc = doc_from("<body><template><div>x</div></template><div hidden>y</div><aside>z</aside><strong>s</strong></body>");
        let map = engine.compute(&doc);
        let disp = |tag: &str| {
            let n = doc.get_elements_by_tag_name(tag)[0].clone();
            map.get(&n).unwrap().get_str("display").unwrap().to_css()
        };
        assert_eq!(disp("template"), "none");
        assert_eq!(disp("aside"), "block");
        let hidden = doc.get_elements_by_tag_name("div")[1].clone();
        assert_eq!(map.get(&hidden).unwrap().get_str("display").unwrap().to_css(), "none");
        let strong = doc.get_elements_by_tag_name("strong")[0].clone();
        assert_eq!(map.get(&strong).unwrap().get_str("font-weight").unwrap().to_css(), "700");
    }

    #[test]
    fn m209_shadow_style_scope_and_inheritance() {
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse("span { color: #ff0000; } div { color: #0000ff; }"));
        let doc = doc_from("<body><div id=host><span>light</span></div></body>");
        let host = doc.get_elements_by_tag_name("div")[0].clone();
        let root = veyra_dom::Node::shadow_root(&host, veyra_dom::ShadowMode::Open);
        let style_el = veyra_dom::Node::element("style");
        veyra_dom::append_child(&style_el, veyra_dom::Node::text("span { color: #00ff00; }")).unwrap();
        veyra_dom::append_child(&root, style_el).unwrap();
        let shadow_span = veyra_dom::Node::element("span");
        veyra_dom::append_child(&root, shadow_span.clone()).unwrap();
        let map = engine.compute(&doc);
        // Shadow sheet wins inside; document span rule does not leak.
        assert_eq!(map.get(&shadow_span).unwrap().get_str("color").unwrap().to_css(), "#00ff00");
        assert_eq!(map.get(&shadow_span).unwrap().get_str("display").unwrap().to_css(), "inline");
    }

    #[test]
    fn m219_cascade_layers() {
        // Unlayered beats layered; later layer beats earlier;
        // statement order wins over block order; !important
        // reverses (earlier layer wins, layered beats unlayered).
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(
            "@layer b, a; @layer a { p { color: #111111 } } @layer b { p { color: #222222 } }",
        ));
        let doc = doc_from("<body><p>x</p></body>");
        let map = engine.compute(&doc);
        let p = doc.get_elements_by_tag_name("p")[0].clone();
        assert_eq!(map.get(&p).unwrap().get_str("color").unwrap().to_css(), "#111111");

        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(
            "@layer a { p { color: #111111 } } p { color: #333333 }",
        ));
        let map = engine.compute(&doc);
        assert_eq!(map.get(&p).unwrap().get_str("color").unwrap().to_css(), "#333333");

        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(
            "@layer a { p { color: #111111 !important } } @layer b { p { color: #222222 !important } } p { color: #333333 !important }",
        ));
        let map = engine.compute(&doc);
        assert_eq!(map.get(&p).unwrap().get_str("color").unwrap().to_css(), "#111111");
    }

    #[test]
    fn inheritance_and_initials() {
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse("body { color: red; font-size: 20px; margin: 5px; }"));
        let doc = doc_from("<body><p>hi</p></body>");
        let map = engine.compute(&doc);
        let p = doc.get_elements_by_tag_name("p")[0].clone();
        let style = map.get(&p).unwrap();
        assert_eq!(style.get_str("color").unwrap().to_css(), "#ff0000"); // inherited
        assert_eq!(style.get_str("font-size").unwrap().to_css(), "20px"); // inherited
        assert_eq!(style.get_str("margin-top").unwrap().to_css(), "16px"); // NOT inherited: UA p margin, not body's 5px
        assert_eq!(style.get_str("display").unwrap().to_css(), "block"); // UA
    }

    #[test]
    fn custom_properties_and_var_fallback_and_cycle() {
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(
            ":root { --main: blue; } p { color: var(--main); } .fb { color: var(--missing, green); } .cyc { --a: var(--b); --b: var(--a); color: var(--a); }",
        ));
        let doc = doc_from("<p>a</p><p class=\"fb\">b</p><p class=\"cyc\">c</p>");
        let map = engine.compute(&doc);
        let ps = doc.get_elements_by_tag_name("p");
        assert_eq!(map.get(&ps[0]).unwrap().get_str("color").unwrap().to_css(), "#0000ff");
        assert_eq!(map.get(&ps[1]).unwrap().get_str("color").unwrap().to_css(), "#008000");
        // Cycle → unset → inherited (black from initial, no parent color) = black
        assert_eq!(map.get(&ps[2]).unwrap().get_str("color").unwrap().to_css(), "#000000");
    }

    /// M205 (A200-H25): shorthand reset + pending-substitution
    /// var(). `border: 1px` must reset an earlier border-style;
    /// `margin: var(--m)` with `--m: 1px 2px` expands AFTER
    /// substitution (2-value margin); an unresolvable var unsets
    /// every longhand and still beats an earlier margin-top.
    #[test]
    fn m205_shorthand_reset_and_var_pending() {
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(
            "div { border-style: solid; border-color: red; } \
             div { border: 1px; } \
             :root { --m: 1px 2px; --b: 3px dashed blue; } \
             p { margin: var(--m); border: var(--b); } \
             span { margin-top: 9px; margin: var(--missing); } \
             em { background-color: red; background: url(x.png); }",
        ));
        let doc = doc_from("<div>d</div><p>p</p><span>s</span><em>e</em>");
        let map = engine.compute(&doc);
        let get = |tag: &str, prop: &str| {
            let node = doc.get_elements_by_tag_name(tag)[0].clone();
            map.get(&node).unwrap().get_str(prop).unwrap().to_css()
        };
        assert_eq!(get("div", "border-width"), "1px");
        assert_eq!(get("div", "border-style"), "none");
        assert_eq!(get("div", "border-color"), "currentcolor");
        assert_eq!(get("p", "margin-top"), "1px");
        assert_eq!(get("p", "margin-right"), "2px");
        assert_eq!(get("p", "margin-bottom"), "1px");
        assert_eq!(get("p", "margin-left"), "2px");
        assert_eq!(get("p", "border-width"), "3px");
        assert_eq!(get("p", "border-style"), "dashed");
        assert_eq!(get("span", "margin-top"), "0px");
        assert_eq!(get("em", "background-color"), "transparent");
        assert_eq!(get("em", "background-image"), "url(\"x.png\")");
    }

    /// M47 Phase 1 (G3): custom properties are shared copy-on-write.
    /// Asserts COMPUTED VALUES, not storage — but the values are
    /// chosen so the aliasing bug this design risks (a defining
    /// element mutating the shared parent map in place) MUST show
    /// up: `.b` follows `.a` in document order, so if `.a`'s
    /// `--c: blue` leaked into the shared map, `.b` and its child
    /// would compute blue instead of the inherited red.
    #[test]
    fn m47_cow_custom_properties_not_aliased() {
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(
            ":root { --c: red; } \
             .a { --c: blue; color: var(--c); } \
             .b { color: var(--c); } \
             .fb { color: var(--missing, green); } \
             .chain { --d: var(--c); color: var(--d); } \
             .own { --e: purple; color: var(--e); }",
        ));
        let doc = doc_from(
            "<div class=\"a\"><span class=\"a-kid\">x</span></div>\
             <div class=\"b\"><span class=\"b-kid\">y</span></div>\
             <p class=\"fb\">f</p><p class=\"chain\">c</p><p class=\"own\">o</p>",
        );
        let map = engine.compute(&doc);
        let color = |node: &NodeRef| {
            map.get(node)
                .and_then(|s| s.get_str("color"))
                .map(|v| v.to_css())
                .unwrap_or_default()
        };
        let custom = |node: &NodeRef, name: &str| {
            map.get(node)
                .and_then(|s| s.custom(name))
                .map(|v| v.to_css())
                .unwrap_or_default()
        };
        let divs = doc.get_elements_by_tag_name("div");
        let spans = doc.get_elements_by_tag_name("span");
        let ps = doc.get_elements_by_tag_name("p");
        // Defining element sees its own custom; its child inherits it.
        assert_eq!(color(&divs[0]), "#0000ff");
        assert_eq!(custom(&divs[0], "--c"), "#0000ff");
        assert_eq!(color(&spans[0]), "#0000ff"); // inherited from .a
        // Sibling AFTER the defining element: still the root's red.
        // (This is the aliasing tripwire.)
        assert_eq!(color(&divs[1]), "#ff0000");
        assert_eq!(custom(&divs[1], "--c"), "#ff0000");
        assert_eq!(color(&spans[1]), "#ff0000"); // inherited from .b
        // var() fallback, chained custom, own-only custom.
        assert_eq!(color(&ps[0]), "#008000");
        assert_eq!(color(&ps[1]), "#ff0000");
        assert_eq!(custom(&ps[1], "--d"), "#ff0000");
        assert_eq!(color(&ps[2]), "#800080");
        assert_eq!(custom(&ps[2], "--e"), "#800080");
        // The own-only element does NOT leak --e to anyone else.
        assert_eq!(custom(&divs[1], "--e"), "");
        assert_eq!(custom(&ps[0], "--e"), "");
    }

    #[test]
    fn collect_stylesheets_and_link_recorded() {
        let doc = doc_from("<head><style>p{color:red}</style><link rel=\"stylesheet\" href=\"a.css\"></head><body><p>x</p></body>");
        let (sheets, ext) = collect_author_stylesheets(&doc);
        assert_eq!(sheets.len(), 1);
        assert_eq!(ext.len(), 1);
        assert_eq!(ext[0].href, "a.css");
        // Invalid CSS in <style> must not break collection.
        let doc2 = doc_from("<style>!!!{</style><p>x</p>");
        let (sheets2, _) = collect_author_stylesheets(&doc2);
        assert_eq!(sheets2.len(), 1);
    }

    #[test]
    fn dirty_flag_and_recompute() {
        let mut engine = StyleEngine::new();
        let doc = doc_from("<p>x</p>");
        let v0 = engine.version;
        let _ = engine.compute(&doc);
        assert!(!engine.is_dirty());
        assert_eq!(engine.version, v0 + 1);
        engine.mark_dirty();
        assert!(engine.is_dirty());
        let _ = engine.compute(&doc);
        assert!(!engine.is_dirty());
    }

    #[test]
    fn invalid_value_dropped() {
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse("p { color: red; display: bogus; opacity: 2; }"));
        let doc = doc_from("<p>x</p>");
        let map = engine.compute(&doc);
        let p = doc.get_elements_by_tag_name("p")[0].clone();
        let s = map.get(&p).unwrap();
        assert_eq!(s.get_str("color").unwrap().to_css(), "#ff0000");
        assert_eq!(s.get_str("display").unwrap().to_css(), "block"); // UA wins, bogus dropped
        assert_eq!(s.get_str("opacity").unwrap().to_css(), "1");
    }

    #[test]
    fn media_subset() {
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse("@media screen { p { color: red } } @media print { p { color: blue } } @media (max-width: 600px) { p { color: green } }"));
        let doc = doc_from("<p>x</p>");
        let map = engine.compute(&doc);
        let p = doc.get_elements_by_tag_name("p")[0].clone();
        assert_eq!(map.get(&p).unwrap().get_str("color").unwrap().to_css(), "#ff0000");
    }

    /// FNV-1a 64 (deterministic across runs).
    fn fnv1a(s: &str) -> u64 {
        let mut h = 0xcbf29ce484222325u64;
        for b in s.as_bytes() {
            h ^= *b as u64;
            h = h.wrapping_mul(0x100000001b3);
        }
        h
    }

    /// Deterministic serialization of a whole computed-style map:
    /// per element (document order) tag|id|class plus every computed
    /// property sorted by name, plus custom properties sorted by
    /// name. Used by the M11 equivalence proof.
    fn dump_style_map(map: &StyleMap) -> String {
        let mut out = String::new();
        for (node, style) in &map.entries {
            let borrowed = node.borrow();
            out.push_str(&format!(
                "<{}>|{}|{}|",
                borrowed.tag_name().unwrap_or("?"),
                borrowed.get_attribute("id").unwrap_or(""),
                borrowed.get_attribute("class").unwrap_or("")
            ));
            let mut props: Vec<(&str, String)> = style
                .values
                .iter()
                .map(|(p, v)| (p.name(), v.to_css()))
                .collect();
            props.sort_by(|a, b| a.0.cmp(b.0));
            for (name, value) in props {
                out.push_str(&format!("{name}={value};"));
            }
            let mut customs: Vec<(&String, String)> = style
                .custom_properties
                .iter()
                .map(|(k, v)| (k, v.to_css()))
                .collect();
            customs.sort_by(|a, b| a.0.cmp(b.0));
            for (name, value) in customs {
                out.push_str(&format!("--{name}={value};"));
            }
            out.push('\n');
        }
        out
    }

    fn style_hash(html: &str, css: &str) -> u64 {
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(css));
        let doc = doc_from(html);
        let map = engine.compute(&doc);
        fnv1a(&dump_style_map(&map))
    }

    /// M11 equivalence proof (computed styles): the hashes below
    /// were recorded from the pre-M11 code. A performance fix that
    /// changes any computed style is wrong — this test must stay
    /// green with these exact values. The first fixture is the
    /// style-compute bench fixture (200 elements, 800 rules).
    #[test]
    fn m11_style_hashes_unchanged() {
        let mut css = String::new();
        for i in 0..200 {
            css.push_str(&format!(
                "div.item{i} {{ color: #{:06x}; margin: 1px 2px; font-size: 14px; }} \
                 p:nth-child(2n+1) {{ font-weight: bold; }} \
                 a[href^=\"https\"] {{ color: blue; }} \
                 @media screen {{ .wrap {{ display: block; }} }}\n",
                0x100000 + (i * 37) % 0xEFFFFF
            ));
        }
        let mut html = String::from("<html><head></head><body><div class=\"wrap\">");
        for i in 0..200 {
            html.push_str(&format!("<p class=\"item{i}\">text {i}</p>"));
        }
        html.push_str("</div></body></html>");
        let cases = [
            ("bench-fixture", style_hash(&html, &css), 0x6a9085a8656cf962u64),
            (
                "flex-grid-page",
                style_hash(
                    "<html><head></head><body><div id=\"hero\" class=\"grid\"><div class=\"cell a\">x</div><div class=\"cell b\">y</div></div><nav class=\"flex\"><a href=\"https://x\">l</a><a href=\"/y\">m</a></nav><p class=\"note\">t</p></body></html>",
                    "#hero { display: grid; grid-template-columns: 1fr 1fr; } .grid .cell { color: red; } .cell.a { font-weight: bold; } nav.flex { display: flex; } a[href^=\"https\"] { color: blue; } p:nth-child(2n+1) { margin-top: 3px; } p.note { font-size: 12px; } @media screen { .grid { gap: 4px; } } :root { --main: green; } p { color: var(--main); }",
                ),
                0xcb0928bc735737b3u64,
            ),
        ];
        for (name, hash, expected) in cases {
            eprintln!("m11 style hash {name} = {hash:#018x}");
            assert_eq!(hash, expected, "style hash moved for {name} — a performance fix changed computed styles");
        }
    }

    // --- M12 Fase B: media queries + viewport -------------------------

    fn div_color(html: &str, css: &str, viewport: Viewport) -> String {
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(css));
        engine.set_viewport(viewport);
        let doc = doc_from(html);
        let map = engine.compute(&doc);
        let div = doc.get_elements_by_tag_name("div")[0].clone();
        map.get(&div)
            .and_then(|s| s.get(PropertyId::Color))
            .map(|v| v.to_css())
            .unwrap_or_default()
    }

    #[test]
    fn media_max_width_applies_below_breakpoint_only() {
        let html = "<html><head></head><body><div>x</div></body></html>";
        let css = "div { color: blue; } @media (max-width: 600px) { div { color: red; } }";
        assert_eq!(div_color(html, css, Viewport::new(500.0, 800.0)), "#ff0000");
        assert_eq!(div_color(html, css, Viewport::new(800.0, 600.0)), "#0000ff");
        assert_eq!(div_color(html, css, Viewport::new(600.0, 600.0)), "#ff0000");
    }

    #[test]
    fn media_min_width_and_orientation() {
        let html = "<html><head></head><body><div>x</div></body></html>";
        let css = "div { color: blue; } @media (min-width: 700px) { div { color: red; } }                    @media (orientation: portrait) { div { color: green; } }";
        // min-width applies at 800w landscape; portrait wins by order at 500w portrait.
        assert_eq!(div_color(html, css, Viewport::new(800.0, 600.0)), "#ff0000");
        assert_eq!(div_color(html, css, Viewport::new(500.0, 800.0)), "#008000");
        assert_eq!(div_color(html, css, Viewport::new(500.0, 400.0)), "#0000ff");
    }

    #[test]
    fn media_combinators_and_not() {
        let html = "<html><head></head><body><div>x</div></body></html>";
        let css = "div { color: blue; }                    @media (min-width: 400px) and (max-width: 600px) { div { color: red; } }                    @media (max-width: 300px), (min-width: 900px) { div { color: green; } }                    @media not (max-width: 600px) { div { color: purple; } }";
        assert_eq!(div_color(html, css, Viewport::new(500.0, 800.0)), "#ff0000");
        assert_eq!(div_color(html, css, Viewport::new(200.0, 800.0)), "#008000");
        assert_eq!(div_color(html, css, Viewport::new(1000.0, 800.0)), "#800080");
        assert_eq!(div_color(html, css, Viewport::new(700.0, 800.0)), "#800080");
    }

    #[test]
    fn media_nested_requires_both_conditions() {
        let html = "<html><head></head><body><div>x</div></body></html>";
        let css = "div { color: blue; }                    @media (max-width: 600px) { @media (orientation: portrait) { div { color: red; } } }";
        assert_eq!(div_color(html, css, Viewport::new(500.0, 800.0)), "#ff0000");
        assert_eq!(div_color(html, css, Viewport::new(500.0, 400.0)), "#0000ff");
        assert_eq!(div_color(html, css, Viewport::new(800.0, 800.0)), "#0000ff");
    }

    #[test]
    fn media_malformed_fails_closed() {
        let html = "<html><head></head><body><div>x</div></body></html>";
        let css = "div { color: blue; } @media (max-width: 600em) { div { color: red; } }                    @media (width: 500px) { div { color: green; } }                    @media (max-width: ) { div { color: purple; } }";
        // M223 pin update: `(width: 500px)` is a valid exact
        // size feature (MQ4), now evaluated — green wins;
        // the em and empty-value queries still fail closed.
        assert_eq!(div_color(html, css, Viewport::new(500.0, 800.0)), "#008000");
        assert_eq!(div_color(html, css, Viewport::new(501.0, 800.0)), "#0000ff");
    }

    #[test]
    fn container_queries_match_nearest_ancestor() {
        // M223: definite-px fallback (pre-layout) + named
        // selection + inline-size height rejection.
        fn p_color(html: &str, css: &str) -> String {
            let mut engine = StyleEngine::new();
            engine.add_author_stylesheet(Stylesheet::parse(css));
            let doc = doc_from(html);
            let map = engine.compute(&doc);
            let el = doc.get_elements_by_tag_name("p")[0].clone();
            map.get(&el)
                .and_then(|st| st.get(PropertyId::Color))
                .map(|v| v.to_css())
                .unwrap_or_default()
        }
        let html = "<html><head></head><body>\
            <div style='container-type: inline-size; width: 600px'>\
              <div style='container: card / inline-size; width: 300px'>\
                <p>x</p></div></div></body></html>";
        let css = "p { color: blue; } \
            @container (min-width: 500px) { p { color: red; } } \
            @container card (max-width: 400px) { p { color: green; } } \
            @container (min-height: 10px) { p { color: purple; } }";
        // Nearest unnamed = inner (300px): min-width 500 fails.
        // Named card = inner: max-width 400 holds -> green.
        // Height query on inline-size container: rejected.
        assert_eq!(p_color(html, css), "#008000");
        let css2 = "p { color: blue; } \
            @container (max-width: 400px) { p { color: red; } }";
        assert_eq!(p_color(html, css2), "#ff0000");
        // No container ancestor: query false.
        let html3 = "<html><head></head><body><p>x</p></body></html>";
        assert_eq!(p_color(html3, css2), "#0000ff");
    }

    #[test]
    fn set_viewport_dirties_only_when_media_dependent() {
        let doc = doc_from("<html><head></head><body><div>x</div></body></html>");
        // No media rules: viewport change does not dirty, version stays.
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse("div { color: blue; }"));
        assert!(!engine.has_media_dependent_rules());
        let _ = engine.compute(&doc);
        let v0 = engine.version;
        assert!(!engine.set_viewport(Viewport::new(400.0, 600.0)));
        let _ = engine.compute(&doc);
        assert_eq!(engine.version, v0);
        // Static @media screen: still not dependent.
        let mut engine2 = StyleEngine::new();
        engine2.add_author_stylesheet(Stylesheet::parse(
            "@media screen { div { color: red; } }",
        ));
        assert!(!engine2.has_media_dependent_rules());
        // Width-dependent rule: viewport change dirties and recomputes.
        let mut engine3 = StyleEngine::new();
        engine3.add_author_stylesheet(Stylesheet::parse(
            "div { color: blue; } @media (max-width: 600px) { div { color: red; } }",
        ));
        assert!(engine3.has_media_dependent_rules());
        let _ = engine3.compute(&doc);
        let v3 = engine3.version;
        assert!(engine3.set_viewport(Viewport::new(400.0, 600.0)));
        let _ = engine3.compute(&doc);
        assert_eq!(engine3.version, v3 + 1);
        // Same viewport again: no-op.
        assert!(!engine3.set_viewport(Viewport::new(400.0, 600.0)));
    }

    // --- M74 differential proof ------------------------------------
    // The new winner-identity path must produce byte-identical
    // StyleMaps to a legacy path that builds every style fresh
    // with no sharing at all (pre-M70 algorithm, same Phase A/B
    // building blocks — the M11 pinned hashes guard the blocks
    // themselves). Any divergence is a sharing bug.

    /// Legacy path (test-only): build every element's style
    /// fresh, no winner table, no content table.
    fn compute_map_legacy(doc: &Document, compiled: &[CompiledRule], index: &RuleIndex) -> StyleMap {
        let mut map = StyleMap::default();
    let mut stats = PassStats::default();
        let mut ctx = MatchContext::new();
        let mut by_ptr: FxHashMap<usize, Rc<ComputedStyle>> = FxHashMap::default();
        // M92 (c): the legacy path builds styles the same way,
        // so it gets its own per-pass initial-value cache.
        let mut initials = InitialCache::new();
        // M77: with the feature ON the phase fns take a
        // `&mut LocalProfile`; legacy has no timers, so pass a
        // discarded default (never flushed, never read).
        #[cfg(feature = "style-profiling")]
        let mut discarded = crate::profile::LocalProfile::default();
        // M93 (B): the phase fns also take the chained
        // timestamp; same treatment — a discarded instant.
        #[cfg(feature = "style-profiling")]
        let mut discarded_t = std::time::Instant::now();
        for node in descendants_inclusive(&doc.root) {
            if !node.borrow().is_element() {
                continue;
            }
            let parent_style = veyra_dom::parent_node(&node)
                .and_then(|p| by_ptr.get(&(Rc::as_ptr(&p) as usize)).cloned());
            let (regular, raw_custom) = compute_winners(
                &node,
                compiled,
                index,
                &mut ctx,
                true,
                &[],
                #[cfg(feature = "style-profiling")]
                &mut discarded,
                #[cfg(feature = "style-profiling")]
                &mut discarded_t,
            );
            let style = Rc::new(build_style(
                &regular,
                &raw_custom,
                parent_style.as_deref(),
                &mut initials,
                #[cfg(feature = "style-profiling")]
                &mut discarded,
                #[cfg(feature = "style-profiling")]
                &mut discarded_t,
            ));
            by_ptr.insert(Rc::as_ptr(&node) as usize, style.clone());
            map.entries.push((node, style));
        }
        map
    }

    fn assert_maps_identical(new: &StyleMap, legacy: &StyleMap, name: &str) {
        assert_eq!(new.len(), legacy.len(), "{name}: entry count differs");
        let a = dump_style_map(new);
        let b = dump_style_map(legacy);
        assert_eq!(a, b, "{name}: StyleMaps differ (new vs legacy)");
    }

    /// One differential comparison: the same sheet list feeds
    /// both the new path (via `StyleEngine`) and the legacy
    /// path (via `compile_sheets` directly).
    fn differential_sheets(html: &str, extra_css: &str, name: &str) {
        let doc = doc_from(html);
        let (mut author_sheets, _) = collect_author_stylesheets(&doc);
        if !extra_css.is_empty() {
            author_sheets.push(Stylesheet::parse(extra_css));
        }
        let mut engine = StyleEngine::new();
        for s in &author_sheets {
            engine.add_author_stylesheet(s.clone());
        }
        let new_map = engine.compute(&doc);
        let mut all = vec![(user_agent_stylesheet(), Origin::UserAgent)];
        for s in &author_sheets {
            all.push((s.clone(), Origin::Author));
        }
        let compiled = compile_sheets(&all, &Viewport::default());
        let index = RuleIndex::new(&compiled);
        let legacy_map = compute_map_legacy(&doc, &compiled, &index);
        assert_maps_identical(&new_map, &legacy_map, name);
    }

    #[test]
    fn winner_hash_differential_wiki() {
        // Byte-identical to the M72/M73 bench anchor fixture.
        let mut html = String::from(
            "<!DOCTYPE html><html><head><title>Wiki-scale</title><style>\
            article{margin:8px} h2{font-size:20px} p{line-height:1.5} \
            a{color:#00f} ul{margin:4px} li{padding:2px} b{font-weight:700} \
            </style></head><body>",
        );
        for i in 0..1150 {
            html.push_str(&format!(
                "<article><h2>Heading {i}</h2><p>Some <b>bold</b> and <a href=\"/x\">linked</a> text with &amp; entities.</p><ul><li>one</li><li>two</li></ul></article>"
            ));
        }
        html.push_str("</body></html>");
        differential_sheets(&html, "", "wiki-1150");
        // Sharing must be EXACT, not coarser: distinct stored
        // Rcs == distinct content identities (the M70 count).
        let doc = doc_from(&html);
        let mut engine = StyleEngine::new();
        let (author_sheets, _) = collect_author_stylesheets(&doc);
        for s in author_sheets {
            engine.add_author_stylesheet(s);
        }
        let map = engine.compute(&doc);
        let mut rcs: std::collections::HashSet<usize> = std::collections::HashSet::new();
        let mut contents: std::collections::HashSet<u64> = std::collections::HashSet::new();
        for (_, style) in &map.entries {
            rcs.insert(Rc::as_ptr(style) as usize);
            contents.insert(style_identity(style));
        }
        assert_eq!(
            rcs.len(),
            contents.len(),
            "distinct stored Rcs ({}) != distinct content styles ({}) — sharing is coarser than M70",
            rcs.len(),
            contents.len()
        );
    }

    #[test]
    fn winner_hash_differential_m11() {
        let mut css = String::new();
        for i in 0..200 {
            css.push_str(&format!(
                "div.item{i} {{ color: #{:06x}; margin: 1px 2px; font-size: 14px; }} \
                 p:nth-child(2n+1) {{ font-weight: bold; }} \
                 a[href^=\"https\"] {{ color: blue; }} \
                 @media screen {{ .wrap {{ display: block; }} }}\n",
                0x100000 + (i * 37) % 0xEFFFFF
            ));
        }
        let mut html = String::from("<html><head></head><body><div class=\"wrap\">");
        for i in 0..200 {
            html.push_str(&format!("<p class=\"item{i}\">text {i}</p>"));
        }
        html.push_str("</div></body></html>");
        differential_sheets(&html, &css, "m11-bench-fixture");
        differential_sheets(
            "<html><head></head><body><div id=\"hero\" class=\"grid\"><div class=\"cell a\">x</div><div class=\"cell b\">y</div></div><nav class=\"flex\"><a href=\"https://x\">l</a><a href=\"/y\">m</a></nav><p class=\"note\">t</p></body></html>",
            "#hero { display: grid; grid-template-columns: 1fr 1fr; } .grid .cell { color: red; } .cell.a { font-weight: bold; } nav.flex { display: flex; } a[href^=\"https\"] { color: blue; } p:nth-child(2n+1) { margin-top: 3px; } p.note { font-size: 12px; } @media screen { .grid { gap: 4px; } } :root { --main: green; } p { color: var(--main); }",
            "m11-flex-grid",
        );
    }

    #[test]
    fn winner_hash_differential_scaling() {
        // Ported from bench.rs `run_style_profile_bench` (same
        // generators, same levels): series A tag-flood, B
        // class-scoped, C mixed-interleaved, D mixed-grouped.
        fn classed_markup(repeat: usize) -> String {
            let mut out = String::from(
                "<!DOCTYPE html><html><head><title>Wiki-classed</title></head><body>",
            );
            for i in 0..repeat {
                let id = if i % 100 == 0 {
                    format!(" id=\"a{i}\"")
                } else {
                    String::new()
                };
                out.push_str(&format!(
                    "<article{id} class=\"c{}\"> <h2>Heading {i}</h2><p class=\"d{}\">Some <b>bold</b> and <a href=\"/x\">linked</a> text with &amp; entities.</p><ul><li>one</li><li>two</li></ul></article>",
                    i % 100,
                    i % 50
                ));
            }
            out.push_str("</body></html>");
            out
        }
        fn series_css(series: char, n: usize) -> String {
            let mut rules: Vec<(u8, String)> = Vec::new();
            for j in 0..n {
                let color = 0x100000 + (j * 37) % 0xEFFFFF;
                match series {
                    'A' => rules.push((
                        0,
                        format!("p {{ color: #{color:06x}; }}\n"),
                    )),
                    'B' => rules.push((
                        2,
                        format!(".c{} {{ color: #{color:06x}; }}\n", j % 100),
                    )),
                    'C' | 'D' => match j % 4 {
                        0 => rules.push((
                            0,
                            format!("p {{ color: #{color:06x}; }}\n"),
                        )),
                        1 => rules.push((
                            2,
                            format!(".c{} {{ color: #{color:06x}; }}\n", j % 100),
                        )),
                        2 => rules.push((
                            1,
                            format!("article p {{ color: #{color:06x}; }}\n"),
                        )),
                        _ => rules.push((
                            3,
                            format!("#a{j} {{ color: #{color:06x}; }}\n"),
                        )),
                    },
                    _ => unreachable!(),
                }
            }
            if series == 'D' {
                rules.sort_by_key(|(k, _)| *k);
            }
            rules.into_iter().map(|(_, s)| s).collect()
        }
        let html = classed_markup(1150);
        for series in ['A', 'B', 'C', 'D'] {
            for &n in &[7usize, 100, 500, 2000] {
                let css = series_css(series, n);
                differential_sheets(&html, &css, &format!("scaling-{series}-{n}"));
            }
        }
    }

    #[test]
    fn winner_hash_differential_adversarial() {
        // Same winners, different parents: inherited color differs
        // (catches a missing parent identity).
        differential_sheets(
            "<div class=\"r\"><p class=\"k\">a</p></div><div class=\"b\"><p class=\"k\">b</p></div>",
            ".r{color:red} .b{color:blue} .k{font-size:14px}",
            "adv-same-winners-diff-parents",
        );
        // Same parents, different winners.
        differential_sheets(
            "<div><p class=\"k1\">a</p><p class=\"k2\">b</p></div>",
            ".k1{color:red} .k2{color:blue}",
            "adv-same-parents-diff-winners",
        );
        // var() incl. cycles.
        differential_sheets(
            "<p>a</p><p class=\"fb\">b</p><p class=\"cyc\">c</p>",
            ":root { --main: blue; } p { color: var(--main); } .fb { color: var(--missing, green); } .cyc { --a: var(--b); --b: var(--a); color: var(--a); }",
            "adv-var-cycles",
        );
        // Customs defined vs undefined (M47 shape).
        differential_sheets(
            "<div class=\"a\"><span class=\"a-kid\">x</span></div><div class=\"b\"><span class=\"b-kid\">y</span></div>",
            ":root { --c: red; } .a { --c: blue; color: var(--c); } .b { color: var(--c); }",
            "adv-customs-defined-vs-undefined",
        );
        // inherit / initial / unset.
        differential_sheets(
            "<div class=\"red\"><p class=\"inh\">a</p><p class=\"ini\">b</p><p class=\"uns\">c</p><span class=\"uns2\">d</span></div>",
            ".red{color:red} .inh{color:inherit} .ini{color:initial} .uns{color:unset} .uns2{color:unset}",
            "adv-inherit-initial-unset",
        );
        // Inline styles: same class, different style attrs; same
        // style attr on different elements (must share).
        differential_sheets(
            "<p class=\"k\" style=\"color:red\">a</p><p class=\"k\" style=\"color:blue\">b</p><p class=\"k\" style=\"color:red\">c</p>",
            ".k{font-size:14px}",
            "adv-inline-styles",
        );
        // Deep nesting, alternating classes.
        let mut deep = String::from("<div class=\"a\">");
        for i in 0..25 {
            deep.push_str(&format!("<div class=\"{}\">", if i % 2 == 0 { "a" } else { "b" }));
        }
        deep.push_str("x");
        for _ in 0..26 {
            deep.push_str("</div>");
        }
        differential_sheets(&deep, ".a{color:red} .b{color:blue} div{margin:1px}", "adv-deep-nesting");
        // Same winner via different origins: !important vs normal,
        // id vs class — the winner is the winner.
        differential_sheets(
            "<p id=\"y\" class=\"x\">a</p><p class=\"x\">b</p><p id=\"z\">c</p>",
            ".x{color:red} #y{color:red} #z{color:red !important} p{color:red}",
            "adv-same-winner-diff-origin",
        );

    }

    // --- M78: sharing cache adversarial tests -------------------------
    // All five compare a warm-cache engine against a FRESH engine
    // on the same document: the cache must never change a style.
    // (`dump_style_map` carries tag/id/class + every property,
    // so equal dumps mean equal styles.)

    /// Styles for `html` on a fresh engine (empty cache).
    fn fresh_dump(html: &str, css: &str) -> String {
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(css));
        let doc = doc_from(html);
        let map = engine.compute(&doc);
        dump_style_map(&map)
    }

    #[test]
    fn sharing_cache_cross_document_shares_styles() {
        let css = "article{color:red} h2{font-size:20px} p{margin:1px} b{font-weight:700} a{color:blue} ul{margin:0px} li{color:green}";
        let a = "<html><head></head><body><article><h2>One</h2><p>text <b>bold</b> <a href=\"/x\">link</a></p><ul><li>one</li><li>two</li></ul></article></body></html>";
        let b = "<html><head></head><body><article><h2>Two</h2><p>other <b>bold</b> <a href=\"/x\">link</a></p><ul><li>one</li><li>two</li></ul></article></body></html>";
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(css));
        let doc_a = doc_from(a);
        let map_a = engine.compute(&doc_a);
        let hits_before = engine.sharing_cache.hits;
        let doc_b = doc_from(b);
        let map_b = engine.compute(&doc_b);
        // B's styles are byte-identical to A's (same structure,
        // same sheets, only text differs) AND the cache served
        // them: every element of B hit.
        assert_eq!(dump_style_map(&map_b), dump_style_map(&map_a));
        assert!(
            engine.sharing_cache.hits > hits_before,
            "cross-document hits expected"
        );
        assert_eq!(dump_style_map(&map_b), fresh_dump(b, css));
        assert!(engine.sharing_cache.len() <= SharingCache::CAPACITY);
    }

    #[test]
    fn sharing_cache_same_attrs_different_sibling_position() {
        // The position trap from the M78 probe, as a unit test:
        // doc B shifts one <ul>'s indices (extra leading <li>)
        // and adds class x to one <p>. Same attrs, different
        // positions must NOT share.
        let css = "li:first-child{color:red} li:nth-child(2){color:blue} li+li{margin-top:1px} li~li{padding:0px} p:not(.x){color:green} p:empty{color:gray} article>p{font-weight:700} article p{line-height:2} ul li{margin:1px}";
        let a = "<html><head></head><body><article><h2>One</h2><p>text</p><p></p><ul><li>a</li><li>b</li><li>c</li></ul></article><article><h2>Two</h2><p>text</p><p></p><ul><li>a</li><li>b</li><li>c</li></ul></article></body></html>";
        let b = "<html><head></head><body><article><h2>One!</h2><p>text</p><p></p><ul><li>a</li><li>b</li><li>c</li></ul></article><article><h2>Two!</h2><p>text</p><p></p><ul><li>NEW</li><li>a</li><li>b</li><li>c</li></ul></article><article><h2>Three!</h2><p class=\"x\">text</p><p></p><ul><li>a</li><li>b</li><li>c</li></ul></article></body></html>";
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(css));
        let doc_a = doc_from(a);
        let _ = engine.compute(&doc_a);
        let doc_b = doc_from(b);
        let map_b = engine.compute(&doc_b);
        assert_eq!(dump_style_map(&map_b), fresh_dump(b, css));
        // The shifted "a" (now 2nd child) is blue, not red.
        let lis = doc_b.get_elements_by_tag_name("li");
        let shifted = map_b.get(&lis[4]).unwrap();
        assert_eq!(shifted.get_str("color").unwrap().to_css(), "#0000ff");
        let first = map_b.get(&lis[0]).unwrap();
        assert_eq!(first.get_str("color").unwrap().to_css(), "#ff0000");
    }

    #[test]
    fn sharing_cache_same_attrs_different_parent_style() {
        let css = ".r{color:red} .b{color:blue} .k{font-size:14px}";
        let a = "<html><head></head><body><div class=\"r\"><p class=\"k\">a</p></div></body></html>";
        let b = "<html><head></head><body><div class=\"b\"><p class=\"k\">b</p></div></body></html>";
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(css));
        let doc_a = doc_from(a);
        let _ = engine.compute(&doc_a);
        let doc_b = doc_from(b);
        let map_b = engine.compute(&doc_b);
        assert_eq!(dump_style_map(&map_b), fresh_dump(b, css));
        // The .k child inherits a different color per parent.
        let p = doc_b.get_elements_by_tag_name("p")[0].clone();
        assert_eq!(
            map_b.get(&p).unwrap().get_str("color").unwrap().to_css(),
            "#0000ff"
        );
    }

    #[test]
    fn sharing_cache_stylesheet_change_invalidates() {
        let html = "<html><head></head><body><p>text</p></body></html>";
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse("p{color:red}"));
        let doc = doc_from(html);
        let map1 = engine.compute(&doc);
        let p = doc.get_elements_by_tag_name("p")[0].clone();
        assert_eq!(
            map1.get(&p).unwrap().get_str("color").unwrap().to_css(),
            "#ff0000"
        );
        // Replace the whole sheet set: the next compute must
        // follow the NEW rules, never the cached red.
        engine.set_stylesheets(vec![
            (user_agent_stylesheet(), Origin::UserAgent),
            (Stylesheet::parse("p{color:blue}"), Origin::Author),
        ]);
        let misses_before = engine.sharing_cache.misses;
        let map2 = engine.compute(&doc);
        assert_eq!(
            map2.get(&p).unwrap().get_str("color").unwrap().to_css(),
            "#0000ff"
        );
        assert!(
            engine.sharing_cache.misses > misses_before,
            "recompute after a sheet change must miss, not serve stale styles"
        );
        assert_eq!(dump_style_map(&map2), fresh_dump(html, "p{color:blue}"));
    }

    #[test]
    fn sharing_cache_lru_eviction_still_correct() {
        // M269: capacity 4096, generational eviction. 40
        // distinct keys fit; correctness after a second
        // document reusing the persistent cache is the
        // assertion (eviction is never a correctness event).
        let mut css = String::new();
        for i in 0..40 {
            css.push_str(&format!(".c{i}{{color:#{:06x}}}", 0x100000 + (i * 37) % 0xEFFFFF));
        }
        let mut html_a = String::from("<html><head></head><body>");
        for i in 0..40 {
            html_a.push_str(&format!("<div class=\"c{i}\">x</div>"));
        }
        html_a.push_str("</body></html>");
        let mut engine = StyleEngine::new();
        engine.add_author_stylesheet(Stylesheet::parse(&css));
        let doc_a = doc_from(&html_a);
        let _ = engine.compute(&doc_a);
        assert!(engine.sharing_cache.len() <= SharingCache::CAPACITY);
        // Doc B carries only the FIRST key (c0): hit or miss,
        // it must compute the right style.
        let html_b = "<html><head></head><body><div class=\"c0\">x</div></body></html>";
        let doc_b = doc_from(html_b);
        let map_b = engine.compute(&doc_b);
        assert_eq!(dump_style_map(&map_b), fresh_dump(html_b, &css));
        let div = doc_b.get_elements_by_tag_name("div")[0].clone();
        assert_eq!(
            map_b.get(&div).unwrap().get_str("color").unwrap().to_css(),
            "#100000"
        );
    }
}
