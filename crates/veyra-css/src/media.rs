//! Media query evaluation (M12 Fase B).
//!
//! The CSS parser already produces `CssRule::Media { condition,
//! rules }` (parser.rs); this module EVALUATES the condition
//! string against a `Viewport`. The condition parser is a small
//! hand-rolled cursor parser over the lowercased condition
//! (media query keywords are ASCII case-insensitive).
//!
//! Supported (per the M12 plan):
//! - media types `all` / `screen` (anything else, incl. `print`,
//!   never applies — this engine has no print output);
//! - features `(max-width|min-width|max-height|min-height: Npx)`
//!   with `px` values (decimals allowed; `em`/`rem`/unitless
//!   non-zero values are unsupported → the feature is false);
//! - `(orientation: portrait|landscape)` (portrait iff height
//!   >= width);
//! - combinators `and`, `,` (or), `not`, `only` (`only` is a
//!   no-op); nested `@media` is handled by the caller (compile-
//!   time recursion in veyra-style: an inner rule applies only
//!   if the outer condition also applies).
//!
//! NOT supported (documented gaps — each makes the query
//! evaluate to false; fail closed, never crash, never silently
//! apply):
//! - range syntax `(width > 600px)`, `(400px <= width <= 800px)`
//!   (M228, also used by `@container`);
//! - `resolution`, `hover`, `pointer`, `prefers-*` other than
//!   `prefers-color-scheme` and `prefers-reduced-motion` (M21),
//!   `aspect-ratio` (unknown features → false);
//! - `or` as a keyword (only `,` is the or-combinator).
//!
//! Malformed conditions (unbalanced parens, missing colon or
//! value, garbage tokens) make the whole query false. `not`
//! negates a well-formed query; a malformed query is false
//! outright — it is never negated into true.

/// A viewport in CSS px, for media evaluation.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Viewport {
    pub width: f32,
    pub height: f32,
    /// The emulated color scheme (`prefers-color-scheme`).
    /// Default `Light`: the engine has no OS preference to read,
    /// and web content defaults to light unless told otherwise
    /// (CDP `Emulation.setEmulatedMedia`, M21).
    pub color_scheme: ColorScheme,
    /// The emulated reduced-motion preference
    /// (`prefers-reduced-motion`). Default `NoPreference`: the
    /// engine has no OS preference to read (CDP
    /// `Emulation.setEmulatedMedia`, M21). Note the engine never
    /// animates (no CSS animations/transitions), so `Reduce` and
    /// `NoPreference` behave identically for rendering — the
    /// field exists so media queries (and `matchMedia`, if a
    /// future binding exposes it) answer truthfully.
    pub reduced_motion: ReducedMotion,
}

/// The `prefers-color-scheme` media feature's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorScheme {
    Light,
    Dark,
}

impl Default for ColorScheme {
    fn default() -> Self {
        ColorScheme::Light
    }
}

/// The `prefers-reduced-motion` media feature's value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReducedMotion {
    NoPreference,
    Reduce,
}

impl Default for ReducedMotion {
    fn default() -> Self {
        ReducedMotion::NoPreference
    }
}

impl Viewport {
    pub fn new(width: f32, height: f32) -> Self {
        Viewport {
            width,
            height,
            color_scheme: ColorScheme::Light,
            reduced_motion: ReducedMotion::NoPreference,
        }
    }

    /// The same viewport with an emulated color scheme (CDP
    /// `Emulation.setEmulatedMedia`).
    pub fn with_color_scheme(mut self, color_scheme: ColorScheme) -> Self {
        self.color_scheme = color_scheme;
        self
    }

    /// The same viewport with an emulated reduced-motion
    /// preference (CDP `Emulation.setEmulatedMedia`).
    pub fn with_reduced_motion(mut self, reduced_motion: ReducedMotion) -> Self {
        self.reduced_motion = reduced_motion;
        self
    }
}

impl Default for Viewport {
    /// The engine's default viewport (800×600, same as
    /// `LayoutEngine::new`).
    fn default() -> Self {
        Viewport {
            width: 800.0,
            height: 600.0,
            color_scheme: ColorScheme::Light,
            reduced_motion: ReducedMotion::NoPreference,
        }
    }
}

/// Does this media condition apply at `viewport`? An empty
/// condition applies (the M2 subset behaviour, kept).
pub fn media_query_applies(condition: &str, viewport: &Viewport) -> bool {
    let lower = condition.trim().to_ascii_lowercase();
    if lower.is_empty() {
        return true;
    }
    // Split the query list on top-level commas (`,` is "or").
    let mut depth = 0i32;
    let mut start = 0usize;
    for (i, b) in lower.bytes().enumerate() {
        match b {
            b'(' => depth += 1,
            b')' => depth -= 1,
            b',' if depth == 0 => {
                if eval_query(&lower[start..i], viewport) {
                    return true;
                }
                start = i + 1;
            }
            _ => {}
        }
    }
    eval_query(&lower[start..], viewport)
}

/// Evaluate one query (no top-level comma). `not` negates a
/// well-formed query; a malformed query is false outright.
fn eval_query(query: &str, vp: &Viewport) -> bool {
    let mut p = Cursor::new(query);
    p.skip_ws();
    let mut negated = false;
    if p.eat_ident("not") {
        negated = true;
        p.skip_ws();
    } else if p.eat_ident("only") {
        p.skip_ws();
    }
    match eval_query_rest(&mut p, vp) {
        Ok(result) => {
            if negated {
                !result
            } else {
                result
            }
        }
        Err(()) => false,
    }
}

fn eval_query_rest(p: &mut Cursor, vp: &Viewport) -> Result<bool, ()> {
    let mut result = true;
    // A feature-only query starts with the feature itself; after a
    // media type (or after the first feature) every feature needs
    // a preceding `and`.
    let mut first = true;
    if p.peek() == Some(b'(') {
        // Feature-only query: `(max-width: 600px)`.
    } else if let Some(ty) = p.ident() {
        match ty.as_str() {
            "all" | "screen" => {}
            "print" | "speech" => result = false,
            _ => return Err(()), // M200: unknown type = not-all.
        }
        first = false;
    } else {
        return Err(()); // Empty query (e.g. just "not") or garbage.
    }
    // M228: `or` combinator (MQ4): or of and-groups.
    let mut or_result = false;
    loop {
        p.skip_ws();
        if p.at_end() {
            break;
        }
        let mut is_or = false;
        if !first {
            if p.eat_ident("and") {
            } else if p.eat_ident("or") {
                is_or = true;
            } else {
                return Err(());
            }
            p.skip_ws();
        }
        first = false;
        if p.peek() != Some(b'(') {
            return Err(());
        }
        let v = eval_feature(p, vp)?;
        if is_or {
            or_result = or_result || result;
            result = v;
        } else {
            result = result && v;
        }
    }
    Ok(or_result || result)
}

/// Evaluate one `(feature: value)` group. `Ok(false)` = the
/// feature does not hold (or is unknown/unsupported);
/// `Err(())` = malformed (the whole query is false).
fn eval_feature(p: &mut Cursor, vp: &Viewport) -> Result<bool, ()> {
    if !p.eat(b'(') {
        return Err(());
    }
    p.skip_ws();
    // M228 range syntax, value-first: `(400px <= width <= 800px)`.
    if matches!(p.peek(), Some(b'0'..=b'9' | b'.' | b'+' | b'-')) {
        let lo = parse_px(p)?.ok_or(())?;
        p.skip_ws();
        let op1 = parse_cmp(p)?;
        p.skip_ws();
        let name = p.ident().ok_or(())?;
        let actual = range_feature_value(&name, vp)?;
        p.skip_ws();
        let mut result = cmp_apply(lo, op1, actual);
        if let Ok(op2) = parse_cmp(p) {
            // Chained comparisons must point the same way
            // (`400px <= width <= 800px`); mixed = malformed.
            if cmp_dir(op1) != cmp_dir(op2) {
                return Err(());
            }
            p.skip_ws();
            let hi = parse_px(p)?.ok_or(())?;
            result = result && cmp_apply(actual, op2, hi);
            p.skip_ws();
        }
        if !p.eat(b')') {
            return Err(());
        }
        return Ok(result);
    }
    let name = p.ident().ok_or(())?;
    p.skip_ws();
    // M228 range syntax, feature-first: `(width >= 400px)`,
    // and boolean context `(width)`.
    if matches!(p.peek(), Some(b'<' | b'>' | b'=')) {
        let actual = range_feature_value(&name, vp)?;
        let op = parse_cmp(p)?;
        p.skip_ws();
        let v = parse_px(p)?.ok_or(())?;
        p.skip_ws();
        if !p.eat(b')') {
            return Err(());
        }
        return Ok(cmp_apply(actual, op, v));
    }
    if p.eat(b')') {
        // Boolean context: non-zero size features are true.
        return Ok(range_feature_value(&name, vp)? != 0.0);
    }
    if !p.eat(b':') {
        return Err(());
    }
    p.skip_ws();
    match name.as_str() {
        "max-width" | "min-width" | "max-height" | "min-height" | "width" | "height"
        | "inline-size" | "block-size" | "min-inline-size" | "max-inline-size"
        | "min-block-size" | "max-block-size" => {
            let v = parse_px(p)?;
            p.skip_ws();
            if !p.eat(b')') {
                return Err(());
            }
            let Some(v) = v else {
                return Err(()); // M200: non-px = not-all, `not` must not flip.
            };
            Ok(match name.as_str() {
                "max-width" | "max-inline-size" => vp.width <= v,
                "min-width" | "min-inline-size" => vp.width >= v,
                "max-height" | "max-block-size" => vp.height <= v,
                "min-height" | "min-block-size" => vp.height >= v,
                "width" | "inline-size" => (vp.width - v).abs() < 0.01,
                _ => (vp.height - v).abs() < 0.01,
            })
        }
        "orientation" => {
            let v = p.ident().ok_or(())?;
            p.skip_ws();
            if !p.eat(b')') {
                return Err(());
            }
            Ok(match v.as_str() {
                "portrait" => vp.height >= vp.width,
                "landscape" => vp.width > vp.height,
                _ => return Err(()),
            })
        }
        // `prefers-color-scheme` (M21): the one `prefers-*`
        // feature the engine evaluates, against the emulated
        // scheme on the viewport (default Light). An unknown
        // value fails closed, like every unknown feature.
        "prefers-color-scheme" => {
            let v = p.ident().ok_or(())?;
            p.skip_ws();
            if !p.eat(b')') {
                return Err(());
            }
            Ok(match v.as_str() {
                "light" => vp.color_scheme == ColorScheme::Light,
                "dark" => vp.color_scheme == ColorScheme::Dark,
                _ => return Err(()),
            })
        }
        // `prefers-reduced-motion` (M21): same pattern — the
        // emulated preference on the viewport (default
        // NoPreference). Unknown values fail closed.
        "prefers-reduced-motion" => {
            let v = p.ident().ok_or(())?;
            p.skip_ws();
            if !p.eat(b')') {
                return Err(());
            }
            Ok(match v.as_str() {
                "reduce" => vp.reduced_motion == ReducedMotion::Reduce,
                "no-preference" => vp.reduced_motion == ReducedMotion::NoPreference,
                _ => return Err(()),
            })
        }
        _ => {
            // M200 A200-H24: unknown feature = "not all" per
            // spec — Err makes the whole query false even
            // under `not`.
            skip_balanced(p)?;
            Err(())
        }
    }
}


/// M228: comparison operator in range syntax.
#[derive(Clone, Copy, PartialEq)]
enum Cmp { Lt, Le, Gt, Ge, Eq }

fn parse_cmp(p: &mut Cursor) -> Result<Cmp, ()> {
    match p.peek() {
        Some(b'<') => { p.pos += 1; if p.eat(b'=') { Ok(Cmp::Le) } else { Ok(Cmp::Lt) } }
        Some(b'>') => { p.pos += 1; if p.eat(b'=') { Ok(Cmp::Ge) } else { Ok(Cmp::Gt) } }
        Some(b'=') => { p.pos += 1; Ok(Cmp::Eq) }
        _ => Err(()),
    }
}

fn cmp_dir(c: Cmp) -> i8 {
    match c { Cmp::Lt | Cmp::Le => -1, Cmp::Gt | Cmp::Ge => 1, Cmp::Eq => 0 }
}

fn cmp_apply(a: f32, op: Cmp, b: f32) -> bool {
    match op {
        Cmp::Lt => a < b,
        Cmp::Le => a <= b,
        Cmp::Gt => a > b,
        Cmp::Ge => a >= b,
        Cmp::Eq => (a - b).abs() < 0.01,
    }
}

/// M228: the actual value of a range-capable size feature.
/// `min-`/`max-` prefixed names are invalid in range syntax.
fn range_feature_value(name: &str, vp: &Viewport) -> Result<f32, ()> {
    match name {
        "width" | "inline-size" => Ok(vp.width),
        "height" | "block-size" => Ok(vp.height),
        _ => Err(()),
    }
}

/// M228: evaluate an `@container` condition against the
/// selected container's size (`vp`) and style. `style_eval`
/// receives the raw inside of each `style(...)` term
/// (case preserved — custom property names/values are
/// case-sensitive) and answers whether it matches the
/// container's computed style. Grammar: `and`/`or`/`not`,
/// parenthesised groups, size features (incl. range syntax),
/// and `style(...)` terms. Malformed = false, never negated
/// into true (same fail-closed rule as media queries).
pub fn container_condition_applies(
    condition: &str,
    vp: &Viewport,
    style_eval: &dyn Fn(&str) -> bool,
) -> bool {
    let mut p = Cursor::new(condition.trim());
    match parse_cond_or(&mut p, vp, style_eval) {
        Ok(v) => {
            p.skip_ws();
            v && p.at_end()
        }
        Err(()) => false,
    }
}

fn parse_cond_or(p: &mut Cursor, vp: &Viewport, se: &dyn Fn(&str) -> bool) -> Result<bool, ()> {
    let mut result = parse_cond_and(p, vp, se)?;
    loop {
        p.skip_ws();
        if p.eat_ident("or") {
            let rhs = parse_cond_and(p, vp, se)?;
            result = result || rhs;
        } else {
            return Ok(result);
        }
    }
}

fn parse_cond_and(p: &mut Cursor, vp: &Viewport, se: &dyn Fn(&str) -> bool) -> Result<bool, ()> {
    let mut result = parse_cond_unary(p, vp, se)?;
    loop {
        p.skip_ws();
        if p.eat_ident("and") {
            let rhs = parse_cond_unary(p, vp, se)?;
            result = result && rhs;
        } else {
            return Ok(result);
        }
    }
}

fn parse_cond_unary(p: &mut Cursor, vp: &Viewport, se: &dyn Fn(&str) -> bool) -> Result<bool, ()> {
    p.skip_ws();
    if p.eat_ident("not") {
        return Ok(!parse_cond_unary(p, vp, se)?);
    }
    parse_cond_primary(p, vp, se)
}

fn parse_cond_primary(p: &mut Cursor, vp: &Viewport, se: &dyn Fn(&str) -> bool) -> Result<bool, ()> {
    p.skip_ws();
    // style(...) term: capture the balanced inside verbatim.
    let save = p.pos;
    if p.eat_ident("style") {
        p.skip_ws();
        if p.eat(b'(') {
            let start = p.pos;
            let mut depth = 1i32;
            while let Some(b) = p.peek() {
                p.pos += 1;
                match b {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            let inner = std::str::from_utf8(&p.s[start..p.pos - 1])
                                .map_err(|_| ())?;
                            return Ok(se(inner.trim()));
                        }
                    }
                    _ => {}
                }
            }
            return Err(());
        }
        p.pos = save;
    }
    if p.peek() == Some(b'(') {
        // Size feature first; on failure retry as a group.
        let save = p.pos;
        if let Ok(v) = eval_feature(p, vp) {
            return Ok(v);
        }
        p.pos = save + 1;
        let v = parse_cond_or(p, vp, se)?;
        p.skip_ws();
        if !p.eat(b')') {
            return Err(());
        }
        return Ok(v);
    }
    Err(())
}

/// Skip to the matching ')' of the '(' already consumed.
/// `Err(())` when the input ends first (unbalanced).
fn skip_balanced(p: &mut Cursor) -> Result<(), ()> {
    let mut depth = 1i32;
    while let Some(b) = p.peek() {
        p.pos += 1;
        match b {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Ok(());
                }
            }
            _ => {}
        }
    }
    Err(())
}

/// Parse `<number>px` at the cursor. `Ok(Some(v))` = a px value;
/// `Ok(None)` = a well-formed number with a non-px unit
/// (unsupported → the feature is false); `Err(())` = no number,
/// a negative length, or a unitless non-zero value (malformed).
fn parse_px(p: &mut Cursor) -> Result<Option<f32>, ()> {
    let mut neg = false;
    if p.eat(b'-') {
        neg = true;
    } else {
        let _ = p.eat(b'+');
    }
    let start = p.pos;
    let mut digits = 0usize;
    let mut seen_dot = false;
    while let Some(b) = p.peek() {
        match b {
            b'0'..=b'9' => {
                p.pos += 1;
                digits += 1;
            }
            b'.' if !seen_dot => {
                seen_dot = true;
                p.pos += 1;
            }
            _ => break,
        }
    }
    if digits == 0 {
        return Err(());
    }
    let num: f32 = std::str::from_utf8(&p.s[start..p.pos])
        .map_err(|_| ())?
        .parse()
        .map_err(|_| ())?;
    let num = if neg { -num } else { num };
    if num < 0.0 {
        return Err(());
    }
    p.skip_ws();
    let unit = p.ident().unwrap_or_default();
    if unit.is_empty() {
        // Unitless: only 0 is a valid length.
        if num == 0.0 {
            Ok(Some(0.0))
        } else {
            Err(())
        }
    } else if unit == "px" {
        Ok(Some(num))
    } else {
        Ok(None)
    }
}

/// Cursor over the lowercased condition bytes.
struct Cursor<'a> {
    s: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(s: &'a str) -> Self {
        Cursor {
            s: s.as_bytes(),
            pos: 0,
        }
    }

    fn at_end(&self) -> bool {
        self.pos >= self.s.len()
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r' | 0x0c)) {
            self.pos += 1;
        }
    }

    /// Read an identifier (`-`? `[a-z0-9_-]+`), or `None`.
    fn ident(&mut self) -> Option<String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let mut n = 0usize;
        while matches!(self.peek(), Some(b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'_')) {
            self.pos += 1;
            n += 1;
        }
        if n == 0 {
            return None;
        }
        // M228: keywords/features are ASCII case-insensitive;
        // the container evaluator feeds the un-lowercased
        // condition (style() contents stay verbatim).
        Some(String::from_utf8_lossy(&self.s[start..self.pos]).to_ascii_lowercase())
    }

    fn peek_ident(&self) -> Option<String> {
        let mut c = Cursor {
            s: self.s,
            pos: self.pos,
        };
        c.ident()
    }

    /// Consume the identifier `kw` if it is next (word-exact:
    /// `notable` does not eat `not`).
    fn eat_ident(&mut self, kw: &str) -> bool {
        if self.peek_ident().as_deref() == Some(kw) {
            let _ = self.ident();
            true
        } else {
            false
        }
    }

    fn eat(&mut self, b: u8) -> bool {
        if self.peek() == Some(b) {
            self.pos += 1;
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vp(w: f32, h: f32) -> Viewport {
        Viewport::new(w, h)
    }

    #[test]
    fn m2_subset_still_applies() {
        let v = vp(800.0, 600.0);
        assert!(media_query_applies("", &v));
        assert!(media_query_applies("all", &v));
        assert!(media_query_applies("screen", &v));
        assert!(media_query_applies("SCREEN", &v));
        assert!(media_query_applies("  screen  ", &v));
        assert!(!media_query_applies("print", &v));
        assert!(media_query_applies("not print", &v));
        assert!(!media_query_applies("not screen", &v));
        assert!(media_query_applies("only screen", &v));
        assert!(!media_query_applies("only print", &v));
    }

    #[test]
    fn width_height_features() {
        assert!(media_query_applies("(max-width: 600px)", &vp(500.0, 800.0)));
        assert!(media_query_applies("(max-width: 600px)", &vp(600.0, 800.0))); // inclusive
        assert!(!media_query_applies("(max-width: 600px)", &vp(601.0, 800.0)));
        assert!(!media_query_applies("(min-width: 600px)", &vp(500.0, 800.0)));
        assert!(media_query_applies("(min-width: 600px)", &vp(600.0, 800.0)));
        assert!(media_query_applies("(max-height: 400px)", &vp(800.0, 400.0)));
        assert!(!media_query_applies("(max-height: 400px)", &vp(800.0, 401.0)));
        assert!(media_query_applies("(min-height: 400px)", &vp(800.0, 800.0)));
        assert!(media_query_applies("(max-width: 600.5px)", &vp(600.0, 800.0)));
        assert!(!media_query_applies("(max-width: 600.5px)", &vp(601.0, 800.0)));
    }

    #[test]
    fn combinators() {
        let narrow = vp(500.0, 800.0);
        let wide = vp(700.0, 800.0);
        assert!(media_query_applies(
            "screen and (max-width: 600px)",
            &narrow
        ));
        assert!(!media_query_applies("screen and (max-width: 600px)", &wide));
        assert!(media_query_applies(
            "(min-width: 400px) and (max-width: 600px)",
            &narrow
        ));
        assert!(!media_query_applies(
            "(min-width: 400px) and (max-width: 600px)",
            &wide
        ));
        assert!(media_query_applies(
            "(max-width: 600px), (min-width: 900px)",
            &narrow
        ));
        assert!(!media_query_applies(
            "(max-width: 600px), (min-width: 900px)",
            &wide
        ));
        assert!(media_query_applies(
            "(max-width: 600px), (min-width: 900px)",
            &vp(1000.0, 800.0)
        ));
        assert!(media_query_applies("not (max-width: 600px)", &wide));
        assert!(!media_query_applies("not (max-width: 600px)", &narrow));
        assert!(media_query_applies("not print and (max-width: 600px)", &narrow));
    }

    #[test]
    fn orientation() {
        assert!(media_query_applies("(orientation: portrait)", &vp(400.0, 800.0)));
        assert!(!media_query_applies("(orientation: portrait)", &vp(800.0, 400.0)));
        assert!(media_query_applies("(orientation: portrait)", &vp(600.0, 600.0))); // height >= width
        assert!(media_query_applies("(orientation: landscape)", &vp(800.0, 400.0)));
        assert!(!media_query_applies("(orientation: landscape)", &vp(400.0, 800.0)));
        assert!(media_query_applies(
            "screen and (orientation: landscape) and (min-width: 700px)",
            &vp(800.0, 400.0)
        ));
        assert!(!media_query_applies(
            "screen and (orientation: landscape) and (min-width: 700px)",
            &vp(800.0, 800.0)
        ));
    }

    #[test]
    fn malformed_and_unsupported_fail_closed() {
        let v = vp(500.0, 800.0);
        for bad in [
            "(max-width: )",
            "(max-width: 600)",
            "(max-width: 600em)",
            "(max-width: 600rem)",
            "(max-width: -100px)",
            "(max-width 600px)",
            "((max-width: 600px)",
            "(max-width: 600px",
            "screen and",
            "and (max-width: 600px)",
            "not",
            "(width: 600px)",       // exact width: unsupported gap
            "(height: 600px)",      // exact height: unsupported gap
            "(width > 600px)",      // range: 500 > 600 is false
            "(resolution: 2dppx)",  // unsupported feature
            "(prefers-color-scheme: dark)",
            "(aspect-ratio: 16/9)",
        ] {
            assert!(
                !media_query_applies(bad, &v),
                "{bad} must fail closed, got true"
            );
        }
    }

    #[test]
    fn range_syntax() {
        let v = vp(500.0, 800.0);
        assert!(media_query_applies("(width >= 400px)", &v));
        assert!(media_query_applies("(width > 400px)", &v));
        assert!(!media_query_applies("(width > 500px)", &v));
        assert!(media_query_applies("(width = 500px)", &v));
        assert!(media_query_applies("(400px <= width <= 800px)", &v));
        assert!(!media_query_applies("(600px <= width <= 800px)", &v));
        assert!(media_query_applies("(800px >= width >= 400px)", &v));
        assert!(!media_query_applies("(400px <= width >= 800px)", &v)); // mixed dirs
        assert!(media_query_applies("(height >= 700px)", &v));
        assert!(media_query_applies("(inline-size < 600px)", &v));
        assert!(!media_query_applies("(min-width >= 400px)", &v)); // prefixed invalid
        assert!(media_query_applies("(width)", &v));
        assert!(!media_query_applies("(width)", &vp(0.0, 800.0)));
        assert!(media_query_applies("(max-width: 400px) or (min-width: 450px)", &v));
        assert!(!media_query_applies("not (width >= 400px)", &v));
    }

    #[test]
    fn container_condition_style_and_range() {
        let v = vp(500.0, 800.0);
        let se = |inner: &str| inner == "--theme: dark";
        assert!(container_condition_applies("style(--theme: dark)", &v, &se));
        assert!(!container_condition_applies("style(--theme: light)", &v, &se));
        assert!(container_condition_applies(
            "(width >= 400px) and style(--theme: dark)", &v, &se));
        assert!(!container_condition_applies(
            "(width >= 600px) and style(--theme: dark)", &v, &se));
        assert!(container_condition_applies(
            "style(--theme: light) or (400px <= width <= 800px)", &v, &se));
        assert!(container_condition_applies("not style(--theme: light)", &v, &se));
        assert!(!container_condition_applies("not (unknown: x)", &v, &se));
        assert!(!container_condition_applies("style(--theme: dark) garbage", &v, &se));
    }

    /// M21: `prefers-color-scheme` is evaluated against the
    /// viewport's emulated scheme (default Light). Dark matches
    /// only on a Dark viewport; an unknown value fails closed.
    #[test]
    fn prefers_color_scheme_matches_emulated_scheme() {
        let light = vp(800.0, 600.0);
        assert!(media_query_applies("(prefers-color-scheme: light)", &light));
        assert!(!media_query_applies("(prefers-color-scheme: dark)", &light));
        let dark = vp(800.0, 600.0).with_color_scheme(ColorScheme::Dark);
        assert!(media_query_applies("(prefers-color-scheme: dark)", &dark));
        assert!(!media_query_applies("(prefers-color-scheme: light)", &dark));
        assert!(!media_query_applies("(prefers-color-scheme: sepia)", &light));
        assert!(!media_query_applies("(prefers-color-scheme: sepia)", &dark));
        // Combined with a size feature, both must hold.
        assert!(media_query_applies(
            "(prefers-color-scheme: dark) and (max-width: 900px)",
            &dark
        ));
        assert!(!media_query_applies(
            "(prefers-color-scheme: dark) and (max-width: 900px)",
            &light
        ));
    }

    /// M21: `prefers-reduced-motion` is evaluated against the
    /// viewport's emulated preference (default NoPreference).
    #[test]
    fn prefers_reduced_motion_matches_emulated_preference() {
        let plain = vp(800.0, 600.0);
        assert!(media_query_applies("(prefers-reduced-motion: no-preference)", &plain));
        assert!(!media_query_applies("(prefers-reduced-motion: reduce)", &plain));
        let reduced = vp(800.0, 600.0).with_reduced_motion(ReducedMotion::Reduce);
        assert!(media_query_applies("(prefers-reduced-motion: reduce)", &reduced));
        assert!(!media_query_applies(
            "(prefers-reduced-motion: no-preference)",
            &reduced
        ));
        assert!(!media_query_applies("(prefers-reduced-motion: banana)", &plain));
    }
}
