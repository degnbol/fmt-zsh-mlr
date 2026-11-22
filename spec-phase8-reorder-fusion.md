# Phase 8 implementation spec — live `reorder` fusion (full-cover)
Status: shelved — no `uniq`/`template` + `reorder` chain exists in the work or dotfiles
scripts. Before any revival, fix the two miscompiles listed under the TODO.md entry, and
drop the guard extension: declare the terminator's old list as a removed token
(`removed = [old, "+", "reorder", <reorder args without its -f value>]`), which the
current `render_guarded` accepts.

Fold a *live* `reorder` that immediately **follows** a column-list-imposing
terminator into that terminator's own field list, then drop the `reorder`. The dual
of Phase 7 (which *deletes* a dead `reorder` **before** such a terminator).

```zsh
mlr -t uniq -g a,b + reorder -f b,a f.tsv   # ->  mlr -t --from f.tsv uniq -g b,a
```

`uniq -g a,b` emits columns `a,b` (group order); the trailing `reorder -f b,a`
permutes them to `b,a`, which reaches stdout. That is exactly what `uniq -g b,a`
emits — so fold the order into the group list and delete the `reorder`.

## Scope: full-cover only (this phase)

The reorder's field list must be a permutation of **exactly** the terminator's
emitted fields. Then the folded list is the reorder's list *verbatim* — an existing
source token — so the rewrite reuses `&'a str` slices and needs no owned-string
machinery. Deliberately deferred to a later phase (they require making `Tok.text`
an owned/`Cow` value so a *new* list string can be rendered):

- **Partial cover** — `uniq -g a,b,c + reorder -f c` → `uniq -g c,a,b`. The fold
  (`reorder list ++ terminator's remaining fields in original order`) is a string
  not present in source.
- **Count columns** — `uniq -c`/`-n` append `count`. Refused outright here
  (see traps); a narrower "reorder that leaves `count` trailing is foldable" rule
  is a future widening.

`-e` (move-to-end) rides along for free in full cover: when the list names every
emitted field, `-f` (front) and `-e` (end) produce the *same* output — the list
itself — so both are accepted (verified: `uniq -g a,b + reorder -e -f b,a` ==
`uniq -g b,a`).

## Why it is safe (verified against mlr 6.20.2)

`reorder`'s entire effect is column *order* (Phase 7 establishes this). When it is
the last verb, that order reaches stdout unchanged. A preceding terminator that
fixes its full emitted column set by its own flags, in flag order, means the fused
`terminator <permuted list>` emits those same columns in the reorder's order. The
group/template key set is untouched (same dedup key, same first-appearance row
order) — only the column *order* changes, and the reorder is what set it.

Empirical proof (each pair byte-identical stdout):

| Chain | Equals |
|---|---|
| `uniq -g a,b + reorder -f b,a` | `uniq -g b,a` |
| `uniq -g a,b + reorder -e -f b,a` | `uniq -g b,a` |
| `template -f a,b,c + reorder -f c,b,a` | `template -f c,b,a` |

### Traps that must be refused (left byte-for-byte)

- **Count column** — `uniq -g a,b -c + reorder -e -f b` emits `a,count,b`, which
  no `uniq -g LIST -c` produces (`count` always trails). `reorder -f count` moves
  `count` to the front. Refuse any `uniq` with `-c`/`-n`. `-o` (which only *names*
  the count field, meaningful only alongside `-c`/`-n` — it adds no column itself)
  is refused with them for simplicity, not because it changes the schema.
- **`template -t`** — output columns come from a *file header* (data-dependent):
  `template -f a,b -t hdr.tsv` emits `hdr.tsv`'s columns. Refuse when `-t` present.
- **Non-full cover** — `uniq -g a,b,c + reorder -f c` (subset) or `reorder -f a,b,c`
  over `uniq -g a,b` (names an unemitted field). Refuse (partial cover is deferred).
- **Pivot / reverse reorder** — `-a`/`-b` (put after/before), `-r` (reverse) are not
  order-list-only; refuse any reorder flag other than `-f`/`-e`.
- **Reorder not the last verb, or terminator not immediately before it** —
  `uniq -g a,b + sort -nr a + reorder -f b,a` (intervening `sort`), or a second
  trailing reorder. Strict adjacency of `[terminator, reorder]` as the final two
  verbs; refuse otherwise. (A trailing bare `cat` is removed by Phase 6 first, so
  `terminator + reorder + cat` still fuses — see wiring.)

## New recognizers (`src/eliminate.rs`)

Both walk the verb's flat args by the **arity table** (never a flat scan), reusing
the parser's flag/value pairing so a value spelling `-g`/`-f`/`-c` cannot be
mistaken for a flag. Requires exposing the parser's pairing helper:

```rust
// src/chain.rs — make the existing helper crate-visible (no logic change).
pub(crate) fn flag_consumes(t: &Table, verb: Option<&str>, a: &Tok) -> Option<bool>
```

The terminator's emitted-field-list value token (its index), or `None` to refuse.
Stricter than Phase 7's `imposes_column_list` (a boolean flat scan, adequate for
*deletion*): fusion *reads and rewrites* the list, so it needs exact extraction and
the count/`-t`/`-a`/`-x` refusals below.

```rust
fn terminator_field_list_idx(v: &Verb, t: &Table) -> Option<usize> {
    let verb = v.name.text;
    let mut list: Option<usize> = None;
    let mut i = 0;
    while i < v.args.len() {
        let tok = &v.args[i];
        let bare = tok.text.split('=').next().unwrap();
        let consumes = flag_consumes(t, Some(verb), tok)?; // unknown flag → refuse
        match (verb, bare) {
            ("uniq", "-g" | "-f") | ("template", "-f") => {
                if list.is_some() { return None; } // two competing lists → refuse
                list = Some(i + 1);                // value is the next token (these consume)
            }
            ("template", "--fill-with") => {} // the ONLY column-inert flag, explicitly allowed
            // Everything else refuses: uniq's input-order/count modes (-a/-x/-c/-n),
            // its count-field name (-o), template -t (file-header columns), and — the
            // load-bearing part — any *unrecognised-here* flag a future mlr table adds.
            // An open `_ => {}` arm would silently accept a new column-touching flag on
            // upgrade (a miscompile), and the multiset guard does NOT back this decision
            // (see "The guard extension"). Refuse-by-default is the safety net.
            _ => return None,
        }
        i += if consumes { 2 } else { 1 };
    }
    list
}
```

The order-only `reorder`'s field-list value token, or `None`. Returns a `&'a str`
tied to the *source* lifetime (not the `&Verb` borrow), so the caller can drop the
borrow and still hold it while mutating the chain:

```rust
fn reorder_full_list<'a>(v: &Verb<'a>, t: &Table) -> Option<&'a str> {
    let mut list: Option<&'a str> = None;
    let mut i = 0;
    while i < v.args.len() {
        let tok = &v.args[i];
        let bare = tok.text.split('=').next().unwrap();
        let consumes = flag_consumes(t, Some("reorder"), tok)?;
        match bare {
            "-f" => { if list.is_some() { return None; } list = Some(v.args[i + 1].text); }
            "-e" => {}
            _ => return None, // -a/-b/-r/-o or a positional → not order-list-only
        }
        i += if consumes { 2 } else { 1 };
    }
    list // None if no -f
}
```

## The fusion pass (`src/eliminate.rs`)

Returns *both* the removed tokens (for the existing multiset credit) and the
declared permutation (for the guard extension):

```rust
pub struct Fusion {
    pub removed: Vec<String>,           // reorder name + args verbatim + one `+`
    pub permuted: Vec<(String, String)>, // (terminator's old list, new list)
}

/// Phase 8: fuse a live full-permutation `reorder` (the last verb) into the field
/// list of the terminator immediately before it, then drop the reorder. Full-cover
/// only — the folded list is the reorder's list verbatim, so no owned strings.
pub fn fuse_reorder<'a>(chain: &mut Chain<'a>, t: &Table) -> Fusion {
    let none = Fusion { removed: Vec::new(), permuted: Vec::new() };
    let n = chain.verbs.len();
    if n < 2 || chain.verbs[n - 1].name.text != "reorder" {
        return none;
    }
    let Some(new_list) = reorder_full_list(&chain.verbs[n - 1], t) else { return none };
    let Some(idx) = terminator_field_list_idx(&chain.verbs[n - 2], t) else { return none };
    let old_list = chain.verbs[n - 2].args[idx].text; // &'a str (Copy)

    // Full cover: the reorder must name exactly the emitted field set.
    let key = |s: &str| { let mut f: Vec<&str> = s.split(',').collect(); f.sort(); f };
    if key(old_list) != key(new_list) {
        return none;
    }

    chain.verbs[n - 2].args[idx].text = new_list; // verbatim &'a str reuse
    let reorder = chain.verbs.pop().unwrap();
    let mut removed = vec![reorder.name.text.to_string()];
    removed.extend(reorder.args.iter().map(|a| a.text.to_string()));
    removed.push("+".to_string());
    Fusion { removed, permuted: vec![(old_list.to_string(), new_list.to_string())] }
}
```

No owned strings, no `Cow`: the mutation assigns one `&'a str` (the reorder's list
token) over another (the terminator's list token), both slices into the source.

## The guard extension — and what actually backs safety

**Where safety lives.** The static recognizers (`terminator_field_list_idx`,
`reorder_full_list`) are the *primary and only* net for the semantic decisions:
that the right token is the terminator's emitted list, that no count/`-t`/`-a`/`-x`
mode is in play, and that the reorder fully covers that list. The guard extension
does **not** re-derive or back any of these. Concretely: if
`terminator_field_list_idx` mis-identifies the list token, the fold writes a
wrong-but-permutation-valid value, declares the matching `(old, new)`, and the
guard's swap *balances* — the miscompile passes. So the recognizers must be
airtight (hence the explicit inert-allowlist above); treat the guard as a
secondary net that catches only *non-permutation drift*, not a backstop for
list identification or mode detection.

**What the guard adds.** `render_guarded` today refuses any change to a *value*
token: its multiset check is `before == after ++ removed`, and rewriting `a,b` →
`b,a` leaves `a,b` in `before` and `b,a` in `after` unmatched. The extension adds a
**one-instance permutation credit**: the pass declares `(old, new)` pairs it
reordered; the guard (1) proves each is a true field permutation — catching a fold
that dropped/added a field *relative to its own declared `old`* — then (2) rewrites
*one* occurrence of `old` to `new` in the `before` bag so the rest of the multiset
must still balance exactly. This is count-scoped, not position-scoped: the bag is a
multiset, so swapping any single matching instance is equivalent, and an incidental
collision (a field list equal to an unrelated token) is harmless.

```rust
pub fn render_guarded(
    chain: &Chain,
    original: &[Tok],
    removed: &[String],
    permuted: &[(String, String)],   // NEW
    base_col: usize,
    t: &Table,
) -> Option<String> {
    // Safety: each declared permutation must preserve the field multiset. A fold
    // bug that added/dropped a field fails here → refuse, never miscompile.
    for (old, new) in permuted {
        let mut a: Vec<&str> = old.split(',').collect();
        let mut b: Vec<&str> = new.split(',').collect();
        a.sort();
        b.sort();
        if a != b {
            return None;
        }
    }
    let rendered = render(chain, base_col, t);

    let mut before: Vec<String> =
        original.iter().flat_map(|tk| normalize(tk.text, t)).collect();
    // Credit each permutation: rewrite one instance of the old field list to the
    // new one, so the terminator's reordered value matches what render emitted.
    // One-instance / count-scoped — multiset semantics make the choice irrelevant.
    for (old, new) in permuted {
        let pos = before.iter().position(|x| x == old)?; // declared old absent → refuse
        before[pos] = new.clone();
    }
    before.sort();

    let after = normalized_bag(rendered.tokens.iter().cloned().chain(removed.iter().cloned()), t);
    (before == after).then_some(rendered.text)
}
```

(`normalize` leaves comma-separated field lists untouched — they are never `then`/
`+`/`--from` nor keys in the rename/combine maps — so the raw `old`/`new` strings
compare directly against the normalized bag.) Existing callers with no permutation
pass `&[]`: the loop is a no-op and behaviour is unchanged.

**Worked check** — `uniq -g a,b + reorder -f b,a` (globals/`--from` symmetric, elided):

```
original : uniq -g a,b + reorder -f b,a
before   : {uniq, -g, a,b, +, reorder, -f, b,a}
 swap a,b→b,a : {uniq, -g, b,a, +, reorder, -f, b,a}
rendered : uniq -g b,a                    (reorder popped, list rewritten)
removed  : {reorder, -f, b,a, +}
after    : {uniq, -g, b,a} ∪ removed = {uniq, -g, b,a, reorder, -f, b,a, +}
before' == after  ✓   (both: uniq, -g, +, reorder, -f, b,a×2)
```

## Wiring (`src/format.rs`, both call sites)

The `permuted` parameter is now required, so **both** call sites must change —
`gz_pipe_to_from` (`format.rs:144-146`) as well as `visit` (`format.rs:185-187`).
Run fusion after the Phase 6/7 eliminations at each, then pass `fusion.permuted` to
the guard. The `visit` site:

```rust
let mut removed = eliminate_dead_verbs(&mut chain);
removed.extend(eliminate_dead_reorder(&mut chain));
let fusion = fuse_reorder(&mut chain, t);
removed.extend(fusion.removed);
let text = render_guarded(&chain, &args, &removed, &fusion.permuted, indent_col(...), t)?;
```

`gz_pipe_to_from` gets the same three-pass block (it already calls
`eliminate_dead_verbs` + `eliminate_dead_reorder`; add `fuse_reorder` for parity —
a decompressor-pipe chain can end in `uniq -g … + reorder …` just as a standalone
one can) and passes `&fusion.permuted` to its `render_guarded`, which uses
`&original` in place of `&args` as today. Do **not** leave it passing `&[]`: that
would silently disable fusion on the gz path — an asymmetry with no justification.

**One-pass fixpoint (load-bearing — same reason as Phase 7).** `format_source`
whole-file-refuses if one `format_pass` is not already a fixpoint. Order preserves
convergence:

- Phase 6 removes a trailing bare `cat` *before* fusion, so `terminator + reorder +
  cat` collapses to `terminator + reorder` and still fuses in the same pass.
- Phase 7 acts on a `reorder` *before* an imposing terminator; Phase 8 on one
  *after*. Disjoint positions — neither re-exposes work for the other.
- Fusion deletes the trailing reorder and leaves the terminator last; it creates no
  new reorder adjacency. A second pass finds no reorder → no-op.

## No table or generator changes

Every flag used (`uniq -g/-f/-c/-n/-a/-x/-o`, `template -f/-t/--fill-with`,
`reorder -f/-e/-a/-b/-r`) is already in `verb_flags`. `mlr-table.json`,
`mlr-table.json.py`, `table.rs`, and `render.rs`'s table logic are untouched (only
`render_guarded` gains the `permuted` parameter).

## Tests (`tests/cli.rs`, new `reorder_fusion` fn)

```rust
// Headline: full-cover -f fuses into the group list; reorder dropped.
check("mlr -t uniq -g a,b + reorder -f b,a f.tsv\n",
      "mlr -t --from f.tsv uniq -g b,a\n");
// uniq -f is the -g synonym; fuse into it.
check("mlr -t uniq -f a,b + reorder -f b,a f.tsv\n",
      "mlr -t --from f.tsv uniq -f b,a\n");
// template -f.
check("mlr -t template -f a,b,c + reorder -f c,b,a f.tsv\n",
      "mlr -t --from f.tsv template -f c,b,a\n");
// -e rides free in full cover (same output as -f).
check("mlr -t uniq -g a,b + reorder -e -f b,a f.tsv\n",
      "mlr -t --from f.tsv uniq -g b,a\n");
// Identity reorder → still drops the reorder.
check("mlr -t uniq -g a,b + reorder -f a,b f.tsv\n",
      "mlr -t --from f.tsv uniq -g a,b\n");
// then→+ / short-flag canon rides along; no trailing file.
check("mlr --tsv uniq -g a,b then reorder -f b,a\n",
      "mlr -t uniq -g b,a\n");
// Composes with dead-cat (Phase 6 clears the trailing cat first).
check("mlr -t uniq -g a,b + reorder -f b,a + cat f.tsv\n",
      "mlr -t --from f.tsv uniq -g b,a\n");

// Traps — reorder stays live/unfusable, chain left intact.
// Partial cover (deferred).
check("mlr -t uniq -g a,b,c + reorder -f c f.tsv\n",
      "mlr -t --from f.tsv uniq -g a,b,c + reorder -f c\n");
// Names a field the terminator doesn't emit.
check("mlr -t uniq -g a,b + reorder -f b,a,c f.tsv\n",
      "mlr -t --from f.tsv uniq -g a,b + reorder -f b,a,c\n");
// Count column present.
check("mlr -t uniq -g a,b -c + reorder -f b,a f.tsv\n",
      "mlr -t --from f.tsv uniq -g a,b -c + reorder -f b,a\n");
// template with -t → data-dependent columns.
check("mlr -t template -f a,b -t hdr.tsv + reorder -f b,a f.tsv\n",
      "mlr -t --from f.tsv template -f a,b -t hdr.tsv + reorder -f b,a\n");
// Non-order-only reorder flag.
check("mlr -t uniq -g a,b + reorder -e f.tsv\n",
      "mlr -t --from f.tsv uniq -g a,b + reorder -e\n");
// Intervening verb — terminator not immediately before the reorder.
check("mlr -t uniq -g a,b + sort -nr a + reorder -f b,a f.tsv\n",
      "mlr -t --from f.tsv uniq -g a,b + sort -nr a + reorder -f b,a\n");
// Terminator, but the reorder isn't the last verb.
check("mlr -t uniq -g a,b + reorder -f b,a + head -n 1 f.tsv\n",
      "mlr -t --from f.tsv uniq -g a,b + reorder -f b,a + head -n 1\n");
// A single-field list whose name normalizes away (`then`/`+`/`--from`): the guard's
// `position(x == old)?` finds no match → refuse. Safe (single-field cover is always
// identity, so nothing is lost); pins the guard's absent-old refuse branch so a
// future change can't silently turn it into a miscompile.
check("mlr -t uniq -g then + reorder -f then f.tsv\n",
      "mlr -t --from f.tsv uniq -g then + reorder -f then\n");
// reorder before an imposing terminator is Phase 7's dead case, not fusion —
// (already covered there; listed to pin the boundary).
```

Every `check` also asserts idempotence (second pass is a no-op) via the existing
harness. Confirm each trap's rendered form matches the `then→+` / short-flag /
trailing→`--from` canonicalisation the other phases already apply.
```
