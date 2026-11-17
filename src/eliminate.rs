//! Computation-equivalent verb eliminations. Each rule mutates the chain and
//! returns the exact tokens it removed, so `render_guarded`'s multiset check can
//! account for them (after + removed == before) — any undeclared drop still aborts.

use crate::chain::{Chain, Verb};

fn is_dead_cat(v: &Verb) -> bool {
    v.name.text == "cat" && v.args.is_empty()
}

/// Whether verb `i`'s arguments are unknown before run time: one of its args,
/// or for the last verb one of the trailing tokens, may expand into flags.
///
/// Args:
///     chain: A parsed chain.
///     i: Index of a verb in `chain.verbs`.
fn verb_open(chain: &Chain, i: usize) -> bool {
    let trailing: &[_] = if i + 1 == chain.verbs.len() { &chain.trailing } else { &[] };
    chain.verbs[i].args.iter().chain(trailing).any(|t| t.may_expand())
}

/// Phase 6: drop every bare (zero-arg) `cat`, which is pure identity, keeping at
/// least one verb (mlr needs one) and any `verb_open` verb. Returns
/// the removed tokens (see `remove_verbs`). Order-independent.
pub fn eliminate_dead_verbs(chain: &mut Chain) -> Vec<String> {
    let n = chain.verbs.len();
    let mut dead: Vec<bool> = (0..n).map(|i| is_dead_cat(&chain.verbs[i]) && !verb_open(chain, i)).collect();
    // If nothing but dead cats, one must survive; otherwise all go.
    if dead.iter().all(|&d| d) {
        dead[n - 1] = false;
    }
    remove_verbs(chain, &dead)
}

/// Remove the verbs marked in `dead`.
///
/// Args:
///     chain: The chain to edit.
///     dead: One flag per verb of `chain`; true removes that verb.
///
/// Returns:
///     The removed tokens: each removed verb's name and args verbatim, plus one
///     `+` per removed verb (removing any verb drops exactly one of the N-1
///     separators, whatever its position).
fn remove_verbs(chain: &mut Chain, dead: &[bool]) -> Vec<String> {
    let mut removed = Vec::new();
    let mut marks = dead.iter();
    chain.verbs.retain(|v| {
        let is_dead = *marks.next().unwrap();
        if is_dead {
            removed.push(v.name.text.to_string());
            removed.extend(v.args.iter().map(|a| a.text.to_string()));
            removed.push("+".to_string());
        }
        !is_dead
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
/// consecutive `reorder`s, closed by one right-to-left scan. A `verb_open`
/// verb imposes nothing. Returns the removed tokens (see `remove_verbs`).
/// Run *after* `eliminate_dead_verbs` so a dead `cat` between a `reorder` and its
/// terminator is already gone (keeps the pass a one-scan fixpoint).
pub fn eliminate_dead_reorder(chain: &mut Chain) -> Vec<String> {
    let n = chain.verbs.len();
    let imposes = |j: usize| imposes_column_list(&chain.verbs[j]) && !verb_open(chain, j);
    let mut dead = vec![false; n];
    for i in (0..n).rev() {
        dead[i] = chain.verbs[i].name.text == "reorder" && (i + 1 < n && (imposes(i + 1) || dead[i + 1]));
    }
    remove_verbs(chain, &dead)
}
