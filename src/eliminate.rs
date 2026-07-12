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

/// Whether `v` fixes its full output column identity by its own flags, making any
/// prior `reorder` invisible. Both terminators emit columns in flag order regardless
/// of input order; the `-a`/`-x` exclusions refuse `uniq`'s input-order-dependent
/// modes (see spec-phase7-dead-reorder.md). The flat arg scan can hit a consumed
/// value spelling `-g`/`-f`, but that only ever *accepts a group-mode uniq*, which
/// is already correct — the exclusions close the only miscompile direction.
fn imposes_column_list(v: &Verb) -> bool {
    let has = |flag: &str| v.args.iter().any(|a| a.text == flag);
    match v.name.text {
        "uniq" => (has("-g") || has("-f")) && !has("-a") && !has("-x"),
        "template" => has("-f"),
        _ => false,
    }
}

/// Phase 7: drop every `reorder` whose only effect (column order) is erased by an
/// immediately-following `imposes_column_list` terminator — including runs of
/// consecutive `reorder`s, closed by one right-to-left scan. Returns the removed
/// tokens (each verb's name + args verbatim, plus one `+` per verb) for the guard.
/// Run *after* `eliminate_dead_verbs` so a dead `cat` between a `reorder` and its
/// terminator is already gone (keeps the pass a one-scan fixpoint).
pub fn eliminate_dead_reorder(chain: &mut Chain) -> Vec<String> {
    let n = chain.verbs.len();
    let mut dead = vec![false; n];
    for i in (0..n).rev() {
        dead[i] = chain.verbs[i].name.text == "reorder"
            && (i + 1 < n && (imposes_column_list(&chain.verbs[i + 1]) || dead[i + 1]));
    }

    let mut removed = Vec::new();
    let mut i = 0;
    chain.verbs.retain(|v| {
        let keep = !dead[i];
        if !keep {
            removed.push(v.name.text.to_string());
            removed.extend(v.args.iter().map(|a| a.text.to_string()));
            removed.push("+".to_string());
        }
        i += 1;
        keep
    });
    removed
}
