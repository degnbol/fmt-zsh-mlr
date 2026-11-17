# Planned work: verb-elimination and pipe-collapse

Extends the formatter from purely-cosmetic rewrites to computation-*equivalent*
ones that drop redundant verbs or collapse pipelines. Every rule below preserves
byte-identical stdout on **correct** input; malformed calls are not owed identity.

## Design constraints (every rule obeys these)

- **Static-only.** Rewrites derive from source tokens + the mlr table alone, with
  zero assumptions about the data. Never read an input file. Anything needing a
  data fact (e.g. "the file has exactly columns a,b,c") is refused, left untouched.
- **Refuse-by-default.** Any shape a rule doesn't positively recognise is left
  byte-for-byte unchanged — a missed beautification, never a wrong rewrite.
- **The check is preserved, not weakened.** Each rule declares the exact tokens it
  removes; `render_guarded` then verifies `after + removed == before`, so an
  accidental drop/add of any *other* token still aborts the rewrite. The
  `format_source` fixpoint check independently confirms that one pass reaches a
  fixpoint (which also covers multiple eliminations in one chain); only nested
  chains get one more pass per level. No new guard.

## Safety model: proven-terminator allowlist

The eliminations are one idea — *a verb whose effect on stdout is fully overwritten
by a later verb* — but safety comes from an allowlist of
`(eliminable_verb, static_condition, terminator_verb)` triples, **not** from
modelling which dimension every verb reads. The reads are pervasive and non-obvious,
and a single missed one is a silent miscompile. Look-alike traps that must NOT be
generalised into:

- `sort … + sort …` — mlr sort is **stable**, so an earlier sort survives as a
  secondary key. Earlier sorts are almost never dead.
- `reorder -f y + cut -f x,y` — `cut` preserves *input* order, so `reorder` reaches
  the output. `reorder` is dead only before a verb that *imposes* a full column
  list.
- `sort … + stats1 -g` — group output order tracks input row order, which the sort
  sets. Aggregation reads row order implicitly.

## Done through Phase 7

Phases 4–7 are shipped: trailing-file → `--from`, decompressor-pipe → `--from`,
dead `cat`, and dead `reorder` before a column-list-imposing terminator (`uniq
-f/-g`, `template -f`). Strict adjacency only; `eliminate.rs` holds the reorder
recognizer and pass. Later phases below still pending.

## Deferred: live `reorder` fusion into terminator field-list

Phase 7 only *deletes* a `reorder` whose effect is erased. The dual case is a *live*
`reorder` immediately **after** a column-list-imposing terminator, folded into that
terminator's field list:

```zsh
mlr -t uniq -g a,b + reorder -f b,a f.tsv   # ->  mlr -t uniq -g b,a f.tsv
```

Safe because the terminator's group/template field set is unchanged (same dedup key,
same first-appearance row order) — only the emitted column *order* changes, and the
reorder is what set it.

Narrow scope to keep the safety argument small:

- **Order-only flags only** (`-f` front, `-e` end). Refuse `-b`/`-a` (pivot),
  `-r` (reverse) until there's a real case.
- **Permutation must cover exactly the terminator's emitted fields.** Fold =
  reorder's list, then the terminator's remaining fields in original order
  (`uniq -g a,b,c + reorder -f c` → `uniq -g c,a,b`). A reorder naming a field the
  terminator doesn't emit → refuse.
- **No `count` column involved.** `uniq -c`/`-n` appends `count`, which the `-g`
  list can't reorder; a reorder touching it → refuse.

Two pieces of new machinery:

- A permutation engine applying `-f`/`-e` to the terminator's emitted column list,
  plus the terminator's column-identity (uniq group list ± trailing `count`;
  template `-f` list).
- **A guard extension** — the hard part. This *rewrites a value token* (`a,b` →
  `b,a`), which the `render_guarded` multiset check is built to reject. Needs a
  position-scoped "these two comma-lists are permutation-equivalent here" credit,
  and a bug in it is a **miscompile**, not a conservative refuse — so it carries the
  bulk of the review cost.

## Deferred: `cut`/`having-fields` -> schema-imposing verb

Generalises Phase 7's idea to projection: `cut -f LIST` (and `having-fields`) is dead
before any verb whose output schema is fixed by its own flags (`uniq -f/-g`,
`template -f`, `stats1/stats2`, `count[-distinct]`, …) **iff `LIST ⊇ {fields the
terminator reads}`** — the projection dropped nothing the terminator needs.

```zsh
mlr -t cut -f g,x + stats1 -a sum -f x -g g f.tsv   # ->  mlr -t stats1 -a sum -f x -g g f.tsv
```

Needs machinery the tool lacks (today `-f`'s value is an opaque token): a helper that
yields a field *set* only for a plain, single, literal, comma-separated `-f LIST`
with no regex/complement/order sibling flags — and `None` (refuse) for everything
else (`cut -r`, `cut -x`, `cut -o`, `having-fields --any-defined`, comma-in-name,
repeated `-f`). Plus a table annotation of each terminator's field-reading flags.

## Deferred: pipe `|` -> `+` collapse (and conversion-`cat`)

`mlr A | mlr B`  ->  `mlr <merged-globals> A + B`. A big win, but needs a
globals-by-direction model the tool lacks — the **foundation** of this phase, not an
afterthought. Classify each global flag:

| Category | Examples | Role in merge |
|---|---|---|
| input-format | `--icsv`, `--itsv`, `--hi` | merged call takes A's |
| output-format | `--ocsv`, `--otsv`, `--ho` | merged call takes B's |
| shortcut (i+o) | `-c`/`-t`/`-j`, `--c2t` | decompose to (in,out), recompose |
| output-number | `--ofmt`, `--ofmtf`, `--ofmte` | rides output side |
| input-source | `--from`, `--mfrom`, bare files | A's source |

Tag directions in the generated table (`mlr-table.json.py`) so they survive mlr
version bumps.

Merge: input-format <- A, output-format <- B, drop the vanished intermediate,
recompose. Preconditions:

- **No seam check needed.** `A.output-format == B.input-format` is guaranteed for
  correct input (a mismatch is B misparsing A's bytes = malformed, not owed). B
  carrying its own input-source isn't the recognised shape, so it falls out for
  free — no guard for broken calls.
- **Refuse if A carries `--ofmt`/`--ofmtf`/`--ofmte`.** Verified hazard: these
  truncate at the seam the collapsed chain doesn't have, so a downstream computation
  diverges (`--ofmt '%.0f'` over `1.4,1.4` then `stats1 sum`: pipe=2, plus=3).
  Default formatting round-trips (Go `%v` is shortest-exact), so this is the only
  value-hazard refusal.
- `join` and other `-f`-file verbs need per-verb vetting before enabling.

Conversion-`cat` needs no separate machinery — it is dead-`cat` (Phase 6) composed
with this collapse:

```zsh
mlr --c2t --from f.csv cat | mlr -t uniq -a   # ->  mlr --c2t --from f.csv uniq -a
```

## Dropped: `reorder` -> `template` file-normalisation

Data-dependent, so out of scope under static-only: `reorder -f a,b,c` **keeps** extra
columns while `template -f a,b,c` **drops** them, so they are equal only when every
file has exactly columns `{a,b,c}` — a fact not in the source.
