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

## Shelved: live `reorder` fusion into terminator field-list

The dual of Phase 7: a *live* `reorder` immediately **after** a column-list-imposing
terminator, folded into that terminator's field list:

```zsh
mlr -t uniq -g a,b + reorder -f b,a f.tsv   # ->  mlr -t --from f.tsv uniq -g b,a
```

Full-cover design in `spec-phase8-reorder-fusion.md`. Shelved: no script in work or
dotfiles has this shape. Two miscompiles in that spec must be refused first:

- **Duplicate names under `-e`.** `reorder -e` keeps each name's *last* position;
  `uniq`/`template` keep the *first* (`uniq -g a,b,b + reorder -e -f b,a,b` emits
  `a b`, `uniq -g b,a,b` emits `b a`). Refuse a reorder list with duplicates.
- **Expansions in the lists.** `uniq -g $(f),a + reorder -f a,$(f)` would run `$(f)`
  once fewer; `${x:-a,b}`, `$arr[1,2]`, `{a,b}` split wrongly on `,`. Accept only
  literal words.

Partial cover (`uniq -g a,b,c + reorder -f c` → `uniq -g c,a,b`) and `count` columns
need a list string not present in the source, so a further phase.

## Check: brace expansion in the chain parser

`{a,b}` is parsed as one value token, but zsh expands it to separate words. Check
whether any shipped rewrite (e.g. Phase 4's trailing file → `--from` on `f{1,2}.tsv`)
changes meaning.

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

## Phase 9 (spec'd): pipe `|` -> `+` collapse (and conversion-`cat`)

`mlr A | mlr B`  ->  `mlr <merged-globals> A + B`. Design resolved in
`spec-phase9-pipe-collapse.md` (adversarially reviewed against live mlr). The
seam is a *computation* (header handling, type re-inference, auto-flatten,
auto-unflatten) and not every format is value-lossless across it — an earlier
draft's "no seam check needed / `--ofmt` is the only value hazard" claim was
disproven by behavioral probes (legit `--ho`|`--hi` seams; DSL strings like
`"1"` re-inferring as int; maps (un)flattening at the seam; `stats1` floats
like 2.0 round-tripping to int; dkvp seams splitting comma values; nidx seams
renaming fields positionally). Safety model: side-tagged global **atoms** with
seam classes (lossless / equality-with-A-input / never; merge keeps A·in +
B·out; `--ofmt`-on-A refusal falls out), a **seam-transparent A-verb allowlist**
(verbatim text, created ints, non-numeric strings only; name-minting verbs
excluded under equality-class seams), a broad **B-verb allowlist** (all but
`join`, whose `-f` side file is parsed with the dropped input atoms, and
unvetted `seqgen`), and an accumulator sweep whose partial folds are
one-pass-stable. Contract is conditional on no/seam-inert mlrrc (a tier phase 5
already carries implicitly). Conversion-`cat` is dead-`cat` (Phase 6) composed
with this collapse — no separate machinery.

## Dropped: `reorder` -> `template` file-normalisation

Data-dependent, so out of scope under static-only: `reorder -f a,b,c` **keeps** extra
columns while `template -f a,b,c` **drops** them, so they are equal only when every
file has exactly columns `{a,b,c}` — a fact not in the source.
