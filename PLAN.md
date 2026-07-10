# Plan: `fmt-zsh-mlr` — mlr-invocation formatter for zsh source

A cosmetic, computation-preserving formatter that rewrites `mlr` command
invocations inside **zsh** source. Not a general zsh formatter (`shfmt` owns
general layout); it formats mlr *invocations* only. Sibling `fmt-zsh-<what>`
binaries are the home for other zsh-preference formatters.

**Primary benefit:** move mlr *formatting knowledge* out of the `/mlr` skill's
prose into a deterministic tool — every rule the tool enforces is skill prose
that can be deleted, permanently shrinking the skill's per-session context.

## Shipped (phases 1–3)

- **Rewrites (all computation-preserving):** `then`→`+`; long→short/canonical
  flag spelling (`--tsv`→`-t`, `--hi --ho`→`-N`, …); width-gated reflow (canonical
  one-line render ≤ 80 cols → one line; > 80 → style-A one-verb-per-line with the
  `+ \` continuation shfmt leaves byte-identical); guarded single-literal trailing
  filename → `--from`.
- **Correctness stance:** cosmetic-or-noop. Refuse (leave the command
  byte-for-byte) on any unknown flag/verb or ambiguity — never guess an arity.
  Per-invocation guard, purely textual/AST (never runs mlr): formatter idempotence
  + a token-multiset check modulo the alias map. Fail either → write nothing.
- **Host:** Rust over tree-sitter-zsh (georgeharker fork, C source vendored). The
  per-verb consumes-arg walk and re-emission are hand-coded over quote-resolved
  word nodes; quoted DSL bodies stay opaque. `+\`-split chains are stitched
  post-parse; emitted `+ \` re-parses as one command (idempotent).
- **Generated table** (`mlr-table.json`, built by `mlr-table.json.py`, embedded at
  compile time, mlr-version-stamped — currently **6.20.2**): per-(context,flag)
  consumes-arg bit (behaviorally probed), verb list, non-chain-mode list, long↔short
  rename map, `--hi --ho`↔`-N` fold, and `operand_verbs` (see below).
- **Invocation:** manual CLI (stdin/stdout or `-i`); silent `Skill(commit)` hook
  (`config/claude/hooks/fmt-zsh-mlr.sh`) reformatting session-edited zsh files in
  place; nvim external formatter (conform.nvim + `formatprg`, after shfmt).
- **Skill prose retired:** `/mlr` skill's *Short flags only*, *Line breaks*, and
  filename-placement cosmetics deleted; semantic guidance kept.

## Pending: operand arity → move trailing filename after operand verbs

The `--from` move currently fires only when the last verb takes **no** positional
operand. That guard is a coarse boolean (`operand_verbs`): if the last verb takes
any positional, the move is refused. So the dominant case —
`mlr -t filter '$x > 0' data.tsv` — leaves the file trailing instead of producing
`mlr -t --from data.tsv filter '$x > 0'`. Output is correct, just not canonical;
the filename-placement prose is only half-retired.

The refusal is *over*-conservative: a trailing **bareword** after a verb whose
operand slot is already filled (by the quoted DSL) is unambiguously a file.

### Verified argument-arity facts (mlr 6.20.2, from Go source `pkg/transformers/`)

- Every flag (global and per-verb) consumes **0 or 1** argument (comma-lists like
  `-f a,b,c` are one token). Already assumed by the shipped consumes-arg walk.
- Verbs take **0, 1, or 2** positional operands before the trailing filename list:

  | operands | verbs |
  |---|---|
  | **2** | `sub`, `gsub`, `ssub` (old text, new text) |
  | **1** | `put`†, `filter`†, `grep`, `group-by`, `label`, `rename`, `sec2gmt`, `sec2gmtdate`, `tee` |
  | **0** | everything else (`split`'s positional is an input filename, not an operand) |

  † `put`/`filter` take their 1 DSL operand **only when `-f`/`-e` is absent** (those
  flags supply the expression instead).

- **The behavioral probe cannot produce this.** It distinguishes only
  operand/no-operand, not 1 vs 2, and misclassifies verbs: it false-flags
  `aux-list`/`seqgen` (harmless over-refusal today) and leaves `sub`/`gsub`/`ssub`
  uncovered. `sub`'s own `--help` usage line omits the two positionals — help text
  lies, so only the Go source is authoritative for arity.

- **Current tool is safe despite the gaps:** all genuine 1-operand verbs are in
  `operand_verbs` (moves refused); `sub`/`gsub`/`ssub` always carry ≥ 2 positionals,
  so the "exactly one trailing literal" move never triggers; `split`'s move is a
  correct file→`--from`.

### The change

1. **Replace `operand_verbs` (boolean) with a per-verb operand-arity table
   (0/1/2).** Source-derived and mlr-version-stamped, checked in like the rename map
   (the behavioral probe can't supply it; help usage is unreliable). Regenerate by
   re-analysing the Go source on an mlr bump.
2. **Walk consumes `arity` leading positionals per verb** into the verb's args
   (not the trailing run), respecting `put`/`filter`'s `-f`/`-e` (arity 0 when
   present). Only genuine trailing files remain in `trailing`.
3. **Drop the render-time `verb_takes_operand` refusal.** With operands consumed,
   the existing rule — move iff `trailing` is exactly one bare literal word and no
   `--from` is already present — is sufficient and safe.

Result: `filter '$x' file` → `--from file`; `sub -f x old new` (no file) → left
alone (arity 2 → no trailing file); `sub -f x old new file` → `--from file`;
`put -f s.mlr a b` → two files → left alone.

### Testing to add

- `filter`/`put`/`grep`/`group-by`+file → moved; `filter`/`put` with no file →
  untouched; `put -f s.mlr` + one/two files → correct file handling.
- `sub`/`gsub`/`ssub`: 2 operands with 0/1/2 trailing files — never mangled
  (the load-bearing case: `sub -f x old new` must stay put).
- Arity table's own test: assert each verb's operand count against the source facts
  above, including the 2-operand trio and a `put -f` (conditional) case.

## Deferred (unchanged)

- **Oversized-inline-DSL advisory** — rewrites nothing, retires no prose,
  manual-CLI-only. Metric documented for a later version; not in scope here.
- **pipe → chain** — rejected outright: not reliably computation-preserving
  (re-serialization/re-inference across the pipe).
