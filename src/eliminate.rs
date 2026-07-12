//! Computation-equivalent verb eliminations. Each rule mutates the chain and
//! returns the exact tokens it removed, so `render_guarded`'s multiset check can
//! account for them (after + removed == before) — any undeclared drop still aborts.

use crate::chain::{Chain, Verb};

fn is_dead_cat(v: &Verb) -> bool {
    v.name.text == "cat" && v.args.is_empty()
}

/// Phase 6: drop every bare (zero-arg) `cat`, which is pure identity, keeping at
/// least one verb (mlr needs one). Returns the removed tokens — one `cat` name
/// plus one `+` separator per eliminated verb (removing any verb drops exactly
/// one of the N-1 separators, regardless of position). Order-independent.
pub fn eliminate_dead_verbs(chain: &mut Chain) -> Vec<String> {
    let n_dead = chain.verbs.iter().filter(|v| is_dead_cat(v)).count();
    if n_dead == 0 {
        return Vec::new();
    }
    // If nothing but dead cats, one must survive; otherwise all go.
    let mut to_remove = if n_dead == chain.verbs.len() { n_dead - 1 } else { n_dead };

    let mut removed = Vec::new();
    chain.verbs.retain(|v| {
        if to_remove > 0 && is_dead_cat(v) {
            to_remove -= 1;
            removed.push("cat".to_string());
            removed.push("+".to_string());
            false
        } else {
            true
        }
    });
    removed
}
