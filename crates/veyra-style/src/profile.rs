//! Style-compute profiling counters (M73).
//!
//! Measurement only. With the `style-profiling` feature OFF (the
//! default) this whole file compiles to nothing: the module is
//! empty, every call site in `computed.rs` is `cfg`'d out, and the
//! shipped hot path is byte-identical to the uninstrumented build
//! (Gate 2 proves it: identical battery counts and M11 hashes).
//! With the feature ON, per-element `Instant` timers accumulate
//! into a plain (non-TLS) `LocalProfile` that `compute_map`
//! threads through `compute_winners` / `build_style` as a
//! cfg-gated `&mut` parameter (M77: the old per-call
//! `PROFILE.with` + `RefCell` adds ran OUTSIDE every timed
//! interval and inflated the wall without inflating the buckets
//! — that is why the buckets reconciled at only ~78–83%).
//! At the end of the pass `compute_map` flushes the local into
//! the thread-local `StyleProfile` in ONE `PROFILE.with` call
//! (`flush_local`), which the bench reads after each pass.
//!
//! Timer overhead (M93): one `Instant::now()` READ per bucket
//! boundary, chained — a single timestamp threaded through the
//! per-element flow (`compute_winners` / `build_style` /
//! `compute_map`), one chain per element. Each stamp closes one
//! bucket and opens the next, so the clock-call overhead lands
//! INSIDE the buckets instead of in the remainder. A winner hit
//! pays 9 reads (open + 8 stamps), a miss/collision 11 reads
//! (open + 10 stamps), a sharing hit 2 reads, plus 2 reads for
//! the per-pass walk pair. The bench calibrates the pair cost
//! once and reports the bound; the eval doc applies the
//! correction where it matters. (M74–M92 used one PAIR per
//! bucket: 8/hit + 10/miss + 1 walk = 73,663 pairs at the
//! anchor — the old bench formula's 9 pairs/element, 92,050,
//! was wrong; see §1 of the M93 eval.)
//! Counters (decls, winners, intern hits/misses) are plain
//! field adds on the local, ~1 ns each — no TLS, no `RefCell`.
//!
//! Buckets (plan §3.1; M74 meanings for (v-a)/(v-b)/(v-c)):
//!   (vii) inline — `parse_inline_style_for`
//!   (i+ii) collect — whole `collect_matched_declarations`
//!     (matching and clone/push are split by the bench-side
//!     replay, not by per-rule timers in the hot path)
//!   (iii) winners — `winning_declarations` + winners partition
//!   (iv) all_props — the 72-property fill + `var()` resolution
//!     (+ the output map allocation)
//!   (v-a) identity — M74: the WINNER-identity hash
//!     (`winner_identity`: regular winners + raw customs +
//!     parent winner identity). M73 hashed the whole built
//!     72-entry style here; M74 hashes ~4 winners instead.
//!   (v-b) intern — M74: winner-table lookup + snapshot
//!     equality, plus (on a winner miss) the content-table
//!     lookup in `content_share` (including its `style_identity`
//!     hash). The hit path stops this clock before (v-c).
//!   (v-c) drop_fresh — M74: dropping the fresh winner vecs on
//!     a winner HIT (no style was built, so this is ~0).
//!     M73 dropped the whole fresh 72-entry style here.
//!   (vi) customs — custom-properties resolution
//!   (viii-a) walk — the `descendants_inclusive` walk, per pass
//!   (viii-b) plumbing — per-element parent lookup + `by_ptr`
//!     insert + `map.entries` push
//!   (viii) remainder — wall minus the buckets above, computed
//!     by the bench (loop scaffolding, `is_element` checks, and
//!     everything else in `compute_map` / `compute_node`).

#![cfg(feature = "style-profiling")]

use std::cell::RefCell;
use std::time::Duration;

/// One full `compute_map` pass, as accumulated per-element timers
/// plus counts. All durations are raw sums over the pass (median
/// across runs is taken by the bench).
#[derive(Debug, Default, Clone, Copy)]
pub struct StyleProfile {
    /// Styled elements in the pass.
    pub elements: u64,
    /// (vii) `parse_inline_style_for` per element.
    pub inline: Duration,
    /// (i)+(ii) whole `collect_matched_declarations` per element.
    pub collect: Duration,
    /// (iii) `winning_declarations` + winners partition.
    pub winners: Duration,
    /// (iv) `all_props` fill + `var()` resolution (+ map alloc).
    pub all_props: Duration,
    /// (v-a) M74: the winner-identity hash per element
    /// (`winner_identity` — regular winners + raw customs +
    /// parent winner identity). M73 hashed the whole built
    /// 72-entry style here.
    pub identity: Duration,
    /// (v-b) M74: winner-table lookup / insert / snapshot
    /// equality, plus (on a winner miss) the content-table
    /// lookup in `content_share`.
    pub intern: Duration,
    /// (v-c) M74: dropping the fresh winner vecs on a winner
    /// HIT (no style was built on a hit, so this is ~0).
    /// M73 dropped the whole fresh 72-entry style here.
    pub drop_fresh: Duration,
    /// (vi) custom-properties resolution per element.
    pub customs: Duration,
    /// (viii-a) the `descendants_inclusive` walk, once per pass.
    pub walk: Duration,
    /// (viii-b) per-element plumbing outside the phases: parent
    /// lookup (`parent_node` + `by_ptr` get) and the `by_ptr`
    /// insert + `map.entries` push.
    pub plumbing: Duration,
    /// Declarations cloned in `collect` (matched + inline).
    pub decls_cloned: u64,
    /// Winners surviving the cascade, summed over elements.
    pub winners_count: u64,
    /// Interning hits / misses / hash collisions.
    pub intern_hits: u64,
    pub intern_misses: u64,
    pub intern_collisions: u64,
    /// M78: cross-document sharing-cache hits in the pass
    /// (elements whose style came from `StyleEngine`'s LRU-32
    /// cache — collect/winners/identity/all_props all skipped).
    /// Counted separately from `intern_hits`: a sharing hit
    /// never consults the winner table.
    pub sharing_hits: u64,
    /// Elements that define at least one custom property.
    pub customs_defined: u64,
    /// Elements carrying a non-empty `style` attribute.
    pub inline_present: u64,
}

impl StyleProfile {
    /// Sum of the ten timed buckets (excludes the remainder).
    pub fn buckets_sum(&self) -> Duration {
        self.inline
            + self.collect
            + self.winners
            + self.all_props
            + self.identity
            + self.intern
            + self.drop_fresh
            + self.customs
            + self.walk
            + self.plumbing
    }
}

thread_local! {
    static PROFILE: RefCell<StyleProfile> = const { RefCell::new(StyleProfile {
        elements: 0,
        inline: Duration::ZERO,
        collect: Duration::ZERO,
        winners: Duration::ZERO,
        all_props: Duration::ZERO,
        identity: Duration::ZERO,
        intern: Duration::ZERO,
        drop_fresh: Duration::ZERO,
        customs: Duration::ZERO,
        walk: Duration::ZERO,
        plumbing: Duration::ZERO,
        decls_cloned: 0,
        winners_count: 0,
        intern_hits: 0,
        intern_misses: 0,
        intern_collisions: 0,
        sharing_hits: 0,
        customs_defined: 0,
        inline_present: 0,
    }) };
}

/// M77: the per-pass local accumulator. A plain (non-TLS)
/// `StyleProfile` used as scratch inside one `compute_map`
/// pass: every per-element write is a plain struct-field add
/// (`local.inline += d`), ~1 ns, no thread-local lookup, no
/// `RefCell` borrow. `compute_map` flushes it into the
/// thread-local once at the end of the pass (`flush_local`).
/// With the feature OFF this type does not exist and the
/// `&mut LocalProfile` parameters in `computed.rs` vanish
/// with it — the shipped hot path is byte-identical.
pub type LocalProfile = StyleProfile;

/// Add a finished per-pass local into the thread-local in ONE
/// `PROFILE.with` call. The only TLS access per pass (plus
/// `reset`/`take`, which the bench calls outside the pass).
pub fn flush_local(local: &LocalProfile) {
    PROFILE.with(|p| {
        let q = &mut *p.borrow_mut();
        q.elements += local.elements;
        q.inline += local.inline;
        q.collect += local.collect;
        q.winners += local.winners;
        q.all_props += local.all_props;
        q.identity += local.identity;
        q.intern += local.intern;
        q.drop_fresh += local.drop_fresh;
        q.customs += local.customs;
        q.walk += local.walk;
        q.plumbing += local.plumbing;
        q.decls_cloned += local.decls_cloned;
        q.winners_count += local.winners_count;
        q.intern_hits += local.intern_hits;
        q.intern_misses += local.intern_misses;
        q.intern_collisions += local.intern_collisions;
        q.sharing_hits += local.sharing_hits;
        q.customs_defined += local.customs_defined;
        q.inline_present += local.inline_present;
    });
}

/// Clear the accumulator before a timed pass.
pub fn reset_style_profile() {
    PROFILE.with(|p| *p.borrow_mut() = StyleProfile::default());
}

/// Snapshot the accumulator after a timed pass.
pub fn take_style_profile() -> StyleProfile {
    PROFILE.with(|p| *p.borrow())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::computed::{collect_author_stylesheets, StyleEngine};

    /// The buckets are disjoint sub-intervals of one full pass,
    /// so their sum must not exceed the wall time of that pass,
    /// and the intern outcomes must account for every element.
    #[test]
    fn profile_buckets_reconcile() {
        let html = "<html><head><style>p{color:red} .a{font-size:20px}</style></head>\
             <body><p class=\"a\">x</p><p>y</p><div><p>z</p></div></body></html>";
        let doc = veyra_html::parse_document(html).document;
        let mut engine = StyleEngine::new();
        let (sheets, _) = collect_author_stylesheets(&doc);
        for s in sheets {
            engine.add_author_stylesheet(s);
        }
        let expected_elements = veyra_dom::descendants_inclusive(&doc.root)
            .iter()
            .filter(|n| n.borrow().is_element())
            .count() as u64;
        let ps = doc.get_elements_by_tag_name("p");
        let target = ps[0].clone();
        // Warm: compiles the rules (not timed, not counted).
        let _ = engine.compute_node(&doc, &target);
        reset_style_profile();
        let t0 = std::time::Instant::now();
        let _ = engine.compute_node(&doc, &target);
        let wall = t0.elapsed();
        let p = take_style_profile();
        assert_eq!(p.elements, expected_elements);
        assert_eq!(
            p.intern_hits + p.intern_misses + p.intern_collisions,
            expected_elements,
            "every element does exactly one intern lookup"
        );
        assert!(p.decls_cloned > 0);
        assert!(p.winners_count > 0);
        let sum = p.buckets_sum();
        assert!(
            sum <= wall,
            "buckets {sum:?} exceed wall {wall:?} — timers overlap or double-count"
        );
    }
}
