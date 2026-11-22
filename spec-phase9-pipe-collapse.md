# Phase 9 implementation spec — pipe `|` → `+` collapse

Collapse `mlr A | mlr B` into one invocation: A's input side, B's output side,
both verb chains `+`-joined, the intermediate serialization gone.

```zsh
mlr --icsv --otsv cut -f a f.csv | mlr -t sort -f a
# ->
mlr --c2t --from f.csv cut -f a + sort -f a
```

Conversion-`cat` needs no machinery of its own — it is this collapse composed
with dead-`cat` (Phase 6), which runs on the merged chain:

```zsh
mlr --c2t --from f.csv cat | mlr -t uniq -a   # ->  mlr --c2t --from f.csv uniq -a
```

## Contract and its environment condition

Byte-identical stdout on correct input, as always — with one condition now made
explicit: **no `.mlrrc`** (defaults are dkvp; `$MLRRC`/`~/.mlrrc`/`./.mlrrc` are
assumed absent or seam-inert). An mlrrc can inject any main flag invisibly
(`implicit-csv-header`, `ofmt`, `from`, `prepipe-*` are all mlrrc-legal), and the
script's *run-time* mlrrc is unknowable in principle — a repo is formatted on one
machine and run on others. Phase 5 already carries this condition silently (an
mlrrc `prepipe-zstdcat` breaks `gzcat f.gz | mlr …` → `mlr --from f.gz …`), so
this is a pre-existing contract tier, not a new concession. The formatter reads
no environment; a future explicit opt-in flag could layer mlrrc awareness on
top. (This machine itself violates the condition — `zshenv` exports an `MLRRC`
containing `tsv`, seam-inertly as it happens — which is exactly why the
behavioral tests must neutralize it; see Tests.)

Two tiers of non-identity are accepted, and *only* these — anything that can
diverge **silently** (exit 0, clean stderr) on correct input must be statically
refused:

- **Mismatch repair**: a format-spelling mismatch between value-lossless seam
  formats (`mlr --otsv A | mlr --icsv B`) is B misparsing A's bytes = malformed,
  not owed identity; the collapse fires and silently repairs it.
- **Crash repair**: divergences that require a stage to abort with a stderr
  diagnostic. Members: a separator/newline inside a value at a matched lite seam
  (no quoting to absorb it), and heterogeneous records aborting A at a csv/tsv
  seam (probed: `mlr --idkvp --ocsv sort -f a het.dkvp | mlr --icsv --ojson cat`
  emits 1 of 2 records; note the *pipeline* still exits 0 — the last stage's
  code — so the abort is loud only on stderr). The collapse emits everything.

Neither tier extends to header-ness flags or to non-quoting seam formats: those
diverge silently and are refused — see the divergence table and the seam
classes below.

## The seam is a computation

The naive model — "A's output format vanishes with the pipe, nothing to check" —
is wrong. Serializing and re-parsing performs four real operations the collapse
deletes — header handling, type re-inference, auto-flatten, auto-unflatten —
each verified divergent on **correct** input with **matching formats**
(mlr 6.20.2):

| # | Correct pipe (all `-t` unless shown) | Collapsed | Divergence |
|---|---|---|---|
| 1 | `mlr -t --ho cat f \| mlr -t --hi filter '${1} > 2'` | drops `--ho`/`--hi` | rows out vs nothing — headerless seams are *legitimate* and rename B's fields positionally |
| 2 | `put '$s = "1"'` in A, `typeof($s)` in B | same, `+`-joined | `int` vs `string` — the seam re-infers types from text |
| 3 | `put '$m = {"k":1}'` in A, `cut -f m.k` in B | same | auto-flatten happens at the seam; collapsed `cut` sees a map, emits nothing |
| 4 | `stats1 -a mean -f x` (mean 2.0) in A, `typeof` in B | same | `int` vs `float` — Go `%v` prints `2.0` as `2`; even non-DSL verbs create floats |
| 5 | `--ofmt '%.0f'` on A, `stats1 sum` in B | keeps `--ofmt`? drops? | truncation at the seam vanishes either way (the TODO's original verified hazard) |
| 6 | `mlr --icsv --ojson cat dot.csv \| mlr --ijson --ocsv cat` (dot.csv has columns `a` and `a.b`) | same, `+`-joined | **auto-unflatten**: the seam builds maps from dotted keys; column `a` is silently destroyed, exit 0 |
| 7 | `mlr --icsv cat q.csv \| mlr --ojson cat` (q.csv value `"x,y"`) | same | the *default dkvp seam* is not value-lossless: the quoted comma splits into two fields, silently |

A JSON seam is *almost* lossless (strings and maps survive) but #4 still holds —
no per-seam-format exemption is worth forking the safety argument. #6 confirms
auto-unflatten fires only for non-JSON input formats (a dotted key read *from*
JSON passes verbatim), which is what makes the nested-capability rule below an
equivalence rather than an implication. #7 is what forces seam formats into
losslessness classes: nidx additionally renames every field positionally
(`a=5,b=6` → `1=5,2=6` across an nidx seam — divergence #1 with no header flag
in sight), and that holds even for a *matched* nidx seam, since names are
re-derived per record.

Verified safe, pinning the model's asymmetry: `--hi` on **A** rides freely
(`mlr -t --hi --from f.tsv label a,b,c | mlr -t uniq -f a,b,c` collapses
byte-identically) — it is an A-*input* atom, nowhere near the seam.

## Safety model: atoms + two verb allowlists

### The atom model

Every *classified* global decomposes into atoms, each tagged:

- **side**: `i` (input) or `o` (output); `--from` and trailing files are a third,
  A-only kind (input-source).
- Non-format atoms carry a **drop** bit: whether deleting them at the seam
  preserves the records B computes. Record-changing flags (`--hi`, `--ho`) and
  value-formatting flags (`--ofmt`, `--ofmtf`, `--ofmte`): false.
- Format-spelling atoms instead carry a **seam class** (see below) — a flat
  droppable-bit is unsound because format losslessness is a property of the
  seam *pair* plus A's input, not of one flag (divergence #7).

Merge = keep A's `i`-atoms + input-source, keep B's `o`-atoms, **drop** A's
`o`-atoms and B's `i`-atoms. Refusal rules: *a dropped non-format atom must have
`drop: true`* (`--ofmt` on A refused / kept on B is a table row, not a special
case), *the seam-class rule must pass*, and *at most one `i`-atom and one
`o`-atom per command* (mlr's last-wins for repeated format flags is not
modeled). Any global on either side **not in the atom map → refuse the
collapse** (`--seed`, `--tz`, `--load`, separators, `-n`, `-p`, `-T`, comment
flags, `--allow-ragged-csv-input`, …). Each can be promoted later with its own
vetting; refuse-by-default means they never need enumerating.

### Seam classes

The dropped seam pair (A's effective output format, B's effective input format;
absence = dkvp per the contract) is gated by the *weakest* class of the two:

- **lossless** — `csv`, `tsv`, `json`, `jsonl`, `yaml`: quoting/escaping makes
  serialize∘parse identity on values (tsv's `\t`/`\n` escapes verified).
  Collapse with the full A-allowlist; a mismatched pair of lossless spellings is
  the mismatch-repair tier. The nested-capable members (`json`, `jsonl`, `yaml`)
  additionally require the **nested-capability equivalence**: A's effective
  input format and both seam formats must agree on nested-capability — a nested
  seam over a flat A-input *unflattens* dotted keys (divergence #6), a flat seam
  over a nested A-input *flattens* maps (#3's input-side variant). Disagreement
  refuses.
- **equality** — `dkvp`, `csvlite`, `tsvlite`: not value-lossless (#7; lite
  separator crashes), but safe when the seam formats **equal A's effective input
  format**: every pass-through value was already representable in that format
  (it was parsed from it), and allowlist-created values are separator-free ints,
  ISO-8601 text, or empties (dkvp/lite round-trip empty values verbatim). One
  restriction: A-verbs that mint **new column names from opaque tokens**
  (`rename`, `label`, `template`, and the `-o` count-name flag on
  `count`/`count-distinct`/`uniq`) are refused under an equality-arm seam — a
  quoted token can spell a separator into a name (`rename a,'x=y'` at a dkvp
  seam silently splits the pair). This arm is what keeps the bare
  `mlr A | mlr B` default-dkvp pipe collapsible.
- **never** — `nidx` (positional renaming even when matched), `pprint`,
  `markdown`, `xtab` (unvetted; pprint's `-` empty-value encoding and padding
  make equality-arm analysis non-trivial): refuse when on either seam side.
  Promotable individually with vetting.

The lite io-both shortcuts `--csvlite`/`--tsvlite` decompose like the others;
their atoms are equality-class. Mixed lite/full seams (`--ocsvlite | --icsv`)
fail both arms — refused, not not-owed.

Shortcuts decompose before analysis: `-c`/`-t`/`-j` → same-format `(i,o)` pairs,
`--X2Y` → cross pairs, `-N` → `--hi --ho`. Rename runs first
(`--tsv` → `-t` → `[--itsv, --otsv]`), then atomize; deterministic, no iteration.
**Only zero-arity flags may decompose or be dropped** — the guard's `normalize`
and `removed`-credit are per-token and cannot duplicate or carry a value. All
format atoms, `--hi`/`--ho`, and the savers are zero-arity (verified against the
probed table). Value-carrying classified atoms (`--ofmt`) are legal only because
`drop: false` means they are never deleted — refused or kept verbatim.

The `--X2Y` family (~100 flags) is generated mechanically from mlr's own matrix
letters — `c t j l d n x p m y` = csv tsv json jsonl dkvp nidx xtab pprint
markdown yaml — then filtered against the probed flag inventory (generated names
mlr lacks are dropped, not fatal). `-p`/`-T` are *not* format savers — the flags
themselves are zero-arity, but their *expansions* carry a `--fs` value — and
stay unclassified (their nidx halves would be never-class regardless).

Rendering recomposes the merged atom pair to the shortest spelling that exists in
the inventory: same format → `-c`/`-t`/`-j`, cross → `--c2t`/`--t2c`/…, no saver
→ the long atoms. Mirrors `apply_combine`.

**Defaults need representation only as the contract's dkvp pin, and no
elision.** When *both* sides of a comparison are absent (bare `mlr A | mlr B`),
the default's identity is a free variable — any consistent default merges
correctly against itself, and the equality arm passes by construction. But the
seam-class rule and the nested-capability equivalence compare seam formats
against A's *input*, so whenever exactly one side of a comparison is explicit,
the analysis consumes the contract's "defaults are dkvp" pin. Explicit source
flags are never dropped for equalling a default (that would be a new rewrite
with its own guard problem).

### A-side verb allowlist (seam-transparent verbs)

Criterion: every value the verb contributes to output is (a) verbatim input
text, (b) a created **int** (int→text→int is always exact), or (c) a created
string that cannot re-infer as numeric. Floats fail (#4), maps fail (#3),
numeric-looking strings fail (#2).

Allowlist v1, curated with a one-line justification each:

- **Verbatim pass-through**: `cat` (`-n`/`-g` counters are ints), `cut`, `head`,
  `tail`, `tac`, `sort`, `sort-within-records`, `reorder`, `regularize`,
  `group-by`, `group-like`, `decimate`, `grep`, `having-fields`,
  `skip-trivial-records`, `template` (fills are empty strings), `fill-down`
  (copies existing values), `rename`, `label`, `unsparsify`, `sparsify`
- **Int creators**: `uniq` (all modes; counts are ints), `count`,
  `count-distinct`, `count-similar`
- **Non-numeric string creators**: `sec2gmt`, `sec2gmtdate` (ISO-8601 text)
- **RNG row-passers**: `sample`, `shuffle`, `bootstrap` — rows pass verbatim;
  unseeded output is nondeterministic in *both* forms, so no identity is lost
  (`--seed` present refuses as an unclassified global). Behavioral tests must
  seed; see Tests.

Excluded, each for a proven reason: `put`/`filter` (opaque DSL: #2/#3, plus
`emit`/`print`/`tee` statements writing in A's vanishing output format),
`stats1`/`stats2`/`merge-fields`/`fraction`/`histogram` (float creators, #4),
`nest`/`unflatten`/`json-parse`/`reshape` (map creators), `tee`/`split` (side
files written in A's output format, which the merge deletes),
`format-values`/`json-stringify` (numeric-looking strings), `fill-empty`
(`-v 1` reintroduces #2; promotable later as flagless-only), everything else
(unvetted → refuse).

Two entries are **flag-conditional** (the allowlist schema carries a per-verb
forbidden-flag list): `unsparsify` and `template` refuse `--fill-with` — its
opaque filler reintroduces #2 exactly like `fill-empty -v` (probed:
`--fill-with 0` crosses a tsv seam as `int`, stays `string` collapsed).
`sparsify -s` only *reads* a filler value — unconditional; `template -t` reads
its side file with A's input atoms, which the merge keeps — safe. Under an
equality-class seam, the name-minting entries (`rename`, `label`, `template`,
`-o` on the count verbs) are additionally refused — see Seam classes.

### B-side verb allowlist

Once A is seam-transparent, B's verbs receive identical records in both forms,
so record-transform logic is automatically safe. The only hazard class: a verb
that **instantiates its own input reader from the global flags**, because the
merge swaps B's input atoms for A's.

- `join` — the `-f` side file is parsed with the global input format; refused.
  Two cheap later promotions: allow when A's and B's input atoms are identical,
  or when `join` carries its own `-i` override.
- `seqgen` — probed identical mid-chain vs piped (replaces upstream both ways),
  but semantically pointless in B (`| mlr seqgen` discards A); left unvetted.
- `tee`/`split`/`put`/`filter` in B are safe: side writes and DSL output use
  B's *output* atoms, which the merge keeps.

Encoding: an explicit enumerated `B_ALLOWLIST` (all current verbs minus the
above), not `all_verbs − denylist` — computing the complement at generation time
would silently admit a future reader-instantiating verb on an mlr upgrade.
Generation warns for any probed verb in neither list; the formatter refuses
verbs absent from the emitted list. Refuse-by-default survives version bumps.

### Recognized shape

- Stages are bare `command` nodes whose head is `mlr`; the connector is exactly
  `|` (never `|&` — stderr routing would change). A `redirected_statement` stage
  (`mlr B > out`, `2>err`) breaks the run. Env-prefixed `mlr` (`FOO=1 mlr …`)
  is refused today — either as a non-mlr stage (grammar `name` field) or by
  `parse_chain` (head token is no known verb), depending on how tree-sitter
  fields the assignment; both paths refuse, so the mechanism needn't be pinned.
- B must read the seam: no `--from`, no trailing files, no bare `-` operand.
- A reading stdin is fine (`cat f | mlr A | mlr B` → `cat f | mlr merged`).
- A's trailing files stay trailing on the merged chain; the existing
  trailing→`--from` move then applies as usual.

## Fold mechanics (`src/format.rs`)

One holistic **pipeline folder** replaces the `gz_pipe_to_from` special case:
scan the `pipeline` node's stage list, fold maximal runs of collapsible mlr
stages, emit a single `Edit` per folded run. Overlapping edits stay structurally
impossible (today that is guaranteed only by `skip_mlr`; two independent rules
matching `gzcat f.gz | mlr A | mlr B` would corrupt via `replace_range`).

**Accumulator sweep.** Left-to-right: `acc = merge(acc, next)` on success; on
refusal, flush `acc` (as an edit if it changed), restart from `next`. The gz
decompressor head is stage 0 of the first accumulator. After the sweep, the
Phase 4–8 passes run on each merged chain (dead `cat` → conversion-`cat` free).

**One-pass fixpoint (load-bearing).** `format_source` whole-file-refuses if one
`format_pass` is not a fixpoint, so partial folds must be stable. They are,
because refusals survive further right-merges: a refusal lives either in the
left side (its verbs' A-transparency, its `o`-atoms, `--ofmt`) — untouched by
merging more onto the right — or in the right side's input atoms / B-verbs, and
a successful `C|D` merge preserves C's input atoms while verb sets only grow
(an A-unsafe or B-unsafe verb never leaves a merged chain). A merge that
succeeds but whose `render_guarded` refuses falls back to flushing both stages
standalone — stability holds either way, since the guard's inputs are identical
on pass 2. So if pass 1 flushed `M | C`, pass 2 re-derives the same refusal.
The three-stage golden test pins
this: `mlr cut … | mlr stats1 … | mlr sort …` folds to
`mlr cut … + stats1 … | mlr -t sort …` — left pair merges, then `stats1` sits on
the A side of the next seam and refuses — and is stable.

## Guard (`src/render.rs`)

`normalize` learns atom decomposition: rename → atomize, zero-arity flags only
(`-t` → `[--itsv, --otsv]`, `--c2t` → `[--icsv, --otsv]`; `-N` → `[--hi, --ho]`
already exists). The multiset check verifies **no argument drifted**: before =
A's + B's argument tokens, after = merged tokens, `removed`-credit = exactly the
dropped seam atoms. It does *not* verify merge direction — a side-swap bug
(emitting `--t2c` for `--c2t` while declaring the complementary atoms as
`removed`) balances the bags, because `removed` is rule-chosen: same trust tier
as `eliminate.rs`, and the same division of labor as Phase 8 (recognizer owns
semantics, guard catches drift). The atom re-pairing golden therefore asserts
the exact saver spelling. Worked example, A `-t` + B `-c` → `--t2c`:

```
before  : {-t, -c, …}            → atoms {--itsv, --otsv, --icsv, --ocsv, …}
after   : {--t2c, …}             → atoms {--itsv, --ocsv, …}
removed : {--otsv, --icsv}                        (the declared seam)
after ∪ removed == before  ✓
```

The coarser equivalence (the guard cannot distinguish `-t` from
`--itsv --otsv`) is by design — the merge's whole action is re-pairing atoms
across two commands — and every equivalence class member is a documented mlr
keystroke-saver, the same trust basis as `RENAME`.

The structural deletion (`|` and B's `mlr` head) never enters the bags: as with
the gz rule, the closed recognizer proves the deletion; the multiset proves no
*argument* token was added or dropped. One bookkeeping consequence: the merged
chain contains one **junction `+`** present in neither original token list.
Push a synthetic `+` into `original` at merge time — the same trick
`gz_pipe_to_from` uses for `file_tok` (format.rs:141-143) — or the first golden
fails on an unbalanced separator.

## Generator and table changes (`mlr-table.json.py`, `table.rs`)

New curated data, each integrity-checked against the probed inventory like
`RENAME`/`OPERAND_ARITY`:

```python
FORMAT_LETTERS = {"c": "csv", "t": "tsv", "j": "json", "l": "jsonl", "d": "dkvp",
                  "n": "nidx", "x": "xtab", "p": "pprint", "m": "markdown", "y": "yaml"}
# lossless: quoting/escaping makes the seam identity on values.
# equality: droppable only when seam == A's effective input format.
# never:    refuse on either seam side (nidx renames positionally; rest unvetted).
SEAM_CLASS = {"csv": "lossless", "tsv": "lossless", "json": "lossless",
              "jsonl": "lossless", "yaml": "lossless",
              "dkvp": "equality", "csvlite": "equality", "tsvlite": "equality",
              "nidx": "never", "pprint": "never", "markdown": "never", "xtab": "never"}
NESTED_FORMATS = {"json", "jsonl", "yaml"}
# side: 'i'|'o'.  drop: deleting it at the seam preserves the records B computes.
NONFORMAT_ATOMS = {"--hi": ("i", False), "--ho": ("o", False),
                   "--ofmt": ("o", False), "--ofmtf": ("o", False), "--ofmte": ("o", False)}
A_VERBS = {...}          # verb -> forbidden flags ("unsparsify": ["--fill-with"], ...);
                         # one-line justification each
A_NAME_MINTERS = [...]   # rename, label, template (+ -o on count verbs):
                         # refused under equality-class seams
B_VERBS = [...]          # everything probed minus join/seqgen; explicit, not computed
```

`DECOMPOSE` (saver → atom pair) is generated from `FORMAT_LETTERS` and filtered
against the inventory; generation warns on probed verbs in neither verb list.
`table.rs` grows accessors mirroring the JSON; `selftest` covers the letter-map
generation and the classifier tables offline.

## Tests

**`tests/cli.rs` goldens** (existing `check`/`unchanged` harness; idempotence is
asserted by `check` automatically):

- basic 2-stage collapse; conversion-`cat`; atom re-pairing (`-t` + `-c` →
  `--t2c`, asserting the exact saver spelling — the guard cannot); the
  equality-arm default pipe (`mlr sort -f a f.dkvp | mlr uniq -g a`); full
  3-stage collapse; the **partial** 3-stage accumulator pin (above);
  `gzcat f.gz | mlr A | mlr B` full fold; `--hi`-on-A rides; an all-`tsvlite`
  pipe (A-input, seam, output — the equality arm's lite case); the equality-arm
  restriction pair: `rename` under a default-dkvp seam refuses, the same
  `rename` under a `-t` seam collapses.
- `unchanged()` refusals: `--ho` on A; `--hi` on B; `-N` on either; `--ofmt` on
  A; `put`/`filter` in A; `unsparsify --fill-with` in A; `join` in B;
  unclassified global (`--seed`); repeated same-side format flags
  (`--icsv --itsv`); `|&`; a redirected stage; B carrying `--from` / trailing
  file / `-`; nested-equivalence violations both ways (`--ijson` A with tabular
  seam; flat A-input with `--ojson` seam); a `nidx` seam; a `pprint` seam;
  mixed lite/full seam (`--ocsvlite | --icsv`); csv A-input with default-dkvp
  seam (#7).

**`test.sh` behavioral differ** (new section, live mlr): `export
MLRRC=/dev/null` and run in a fixture dir with no `./.mlrrc` — this machine's
real mlrrc (`tsv`) would otherwise silently change every default seam under
test. For each corpus case, run the *formatter* on the pipe form, assert it
rewrote, execute **both forms** against fixture data, byte-diff stdout —
testing the emitted command, not a hand-written expectation. Corpus: every
A-allowlisted verb at least once, each feeding a maximally type-sensitive B
(`put '$t=typeof(…)'`, `--ojson`); RNG verbs run seeded, with a comment that
production collapses are exactly the unseeded ones (`--seed` refuses), covered
by argument-transfer, not identity.

**Hazard pins**: divergences #1–#7 asserted both ways — the formatter refuses
the shape *and* pipe-vs-plus genuinely diverges under live mlr (plus the
`--fill-with` typeof probe). The second half documents why each refusal exists
and trips on an mlr version that changes the seam behavior, prompting
re-vetting instead of cargo-culting.

**Coverage guard**: a loop asserting every verb in the emitted `A_VERBS` appears
in the behavioral corpus — the allowlist cannot grow without a test.
