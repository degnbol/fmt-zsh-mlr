# Plan: `fmt-zsh-mlr` — mlr-invocation formatter for zsh source

A cosmetic, computation-preserving formatter that rewrites `mlr` command
invocations inside **zsh** source. Not a general zsh formatter (`shfmt` owns
general layout); it formats mlr *invocations* only. Sibling `fmt-zsh-<what>`
binaries are the home for other zsh-preference formatters.

**Primary benefit:** move mlr *formatting knowledge* out of the `/mlr` skill's
prose into a deterministic tool — every rule the tool enforces is skill prose
that can be deleted, permanently shrinking the skill's per-session context.

## Shipped (phases 1–4)

- **Rewrites (all computation-preserving):** `then`→`+`; long→short/canonical
  flag spelling (`--tsv`→`-t`, `--hi --ho`→`-N`, …); width-gated reflow (canonical
  one-line render ≤ 80 cols → one line; > 80 → style-A one-verb-per-line with the
  `+ \` continuation shfmt leaves byte-identical); guarded single-literal trailing
  filename → `--from` (the walk consumes each verb's positional operands first, so
  the move fires after 1/2-operand verbs — `filter '$x' file` → `--from file`).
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
  rename map, `--hi --ho`↔`-N` fold, and `operand_arity` (per-verb 0/1/2 count,
  hand-curated from the Go source — the probe can't distinguish 1 vs 2).
- **Invocation:** manual CLI (stdin/stdout or `-i`); silent `Skill(commit)` hook
  (`config/claude/hooks/fmt-zsh-mlr.sh`) reformatting session-edited zsh files in
  place; nvim external formatter (conform.nvim + `formatprg`, after shfmt).
- **Skill prose retired:** `/mlr` skill's *Short flags only*, *Line breaks*, and
  filename-placement cosmetics deleted; semantic guidance kept.

## Verb operand-arity reference (regenerate on mlr bump)

The `--from` move relies on knowing how many positional operands each verb
consumes before its trailing filename list. `operand_arity` in `mlr-table.json`
is hand-curated (a behavioral probe distinguishes only operand/no-operand, not
1 vs 2, and misses `sub`/`gsub`/`ssub`); the walk consumes that many leading
positionals per verb so only genuine trailing files reach `trailing`. On an mlr
version bump, re-derive these counts from the Go source `pkg/transformers/` and
update `OPERAND_ARITY` in `mlr-table.json.py` (the selftest asserts them).

### Verified argument-arity facts (mlr 6.20.2, from Go source `pkg/transformers/`)

- Every flag (global and per-verb) consumes **0 or 1** argument (comma-lists like
  `-f a,b,c` are one token).
- Verbs take **0, 1, or 2** positional operands before the trailing filename list:

  | operands | verbs |
  |---|---|
  | **2** | `sub`, `gsub`, `ssub` (old text, new text) |
  | **1** | `put`†, `filter`†, `grep`, `group-by`, `label`, `rename`, `sec2gmt`, `sec2gmtdate`, `tee` |
  | **0** | everything else (`split`'s positional is an input filename, not an operand) |

  † `put`/`filter` take their 1 DSL operand **only when `-f`/`-e` is absent** (those
  flags supply the expression instead); the walk applies that conditional.

- **`sub`'s own `--help` usage line omits the two positionals** — help text is
  unreliable, so only the Go source is authoritative for arity.
- **Underfilled run** (fewer positionals than the arity — malformed mlr, e.g.
  `sub -f x old`): the walk consumes all of them and leaves `trailing` empty, so
  the file move never fires and the `split_off` never underflows.

## Deferred (unchanged)

- **Oversized-inline-DSL advisory** — rewrites nothing, retires no prose,
  manual-CLI-only. Metric documented for a later version; not in scope here.
- **pipe → chain** — rejected outright: not reliably computation-preserving
  (re-serialization/re-inference across the pipe).
