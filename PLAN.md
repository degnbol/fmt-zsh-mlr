# Plan: `fmt-zsh-mlr` — mlr-invocation formatter for zsh source

A cosmetic, computation-preserving formatter that rewrites `mlr` command
invocations inside **zsh** source. Analogous to the `rules.py` / `astfix` idiom
in `config/ast-grep/` (generator + checked-in data + `test.sh`), but a
hand-written parser+emitter rather than declarative rules.

**Framing (settled — was over-scoped).** This is *not* a general zsh formatter.
`shfmt` already owns general zsh layout; DSL formatting is deferred indefinitely;
no other pass is planned. This tool formats mlr *invocations* only. The
aspiration for other zsh-preference formatters is real but lives in **separate
sibling binaries** (`fmt-zsh-root`, `fmt-zsh-uv`, `fmt-zsh-python`, …), not as
extra passes here. Hence the `fmt-zsh-<what>` naming scheme (see Name/home).

Cosmetic means: rewrites that change nothing mlr computes — only layout and
canonical spelling.

## Primary benefit

Offload mlr *formatting knowledge out of the `/mlr` skill's prose and into a
deterministic tool.* Every layout/spelling rule the tool enforces is a line the
skill no longer needs to load into every session. The payoff is not "format ~11
chains" — it is **permanently shrinking the `/mlr` skill's context footprint**.
Corollary: the set of rewrites the tool performs == the set of skill prose it
renders deletable. Landing the tool includes *deleting* that prose (not
rewording it — rewording keeps the context cost).

## Invocation model (settled)

Two entry points:

1. **Manual CLI** — reads a file or stdin; writes stdout or edits in place. Also
   registered as an nvim external formatter (`formatprg` / conform.nvim / `gq`),
   like `shfmt`. This is the only path that surfaces the advisory (below).
2. **Silent commit-time hook** — a `PreToolUse` hook with `"if": "Skill(commit)"`,
   sibling to the existing hooks on that matcher (`edit-context.sh`,
   `learning-review.sh`, `lint-pre-commit.sh`). Reformats the **session-edited**
   shell files, **silently**, in place. File source: the `edited-files` marker
   (`/tmp/claude-hooks/<sid>/edited-files`, written by `track-edits.sh`) that
   `lint-pre-commit.sh` already iterates — not `git status`. This scopes the
   reformat to files Claude touched this session, matching `/commit`'s
   "only commit files you worked on" policy.

**Why `Skill(commit)`, not `PostToolUse` or `Stop`:**

- Not `PostToolUse` (every edit): too frequent; would rewrite files Claude is
  mid-edit on, breaking the next `Edit`'s `old_string` match.
- Not `Stop`: fires constantly, **cannot inject `additionalContext`** (so it can
  never communicate), and races the existing Stop edit-tracking mechanism.
- Not a git `pre-commit` hook: outside the Claude loop, and would silently
  reformat *hand-written* commits too. The manual CLI covers that case on demand.
- `Skill(commit)` fires exactly when Claude commits, is scoped to Claude's
  workflow, and at that point the work is done — so no *subsequent* edit can hit
  a stale `old_string` from the reformat. Zero notification needed: Claude must
  Read before it can Edit, and the harness tracks file state, so a silent on-disk
  reformat is simply re-read on next access.
- Staging order (verified): a `PreToolUse` hook necessarily runs *before*
  `/commit`'s body, and `/commit` stages via `git commit <paths>` (`--only` mode,
  which re-adds working-tree bytes for the named paths). So the reformat always
  precedes staging and post-format bytes land in the index — **no re-stage in the
  hook needed.** `lint-pre-commit.sh` is a working sibling on this matcher relying
  on the identical ordering.

**This is a silent rewriter, NOT a lint-tier diagnostic.** It must not join the
existing `lint-tier.zsh` subsystem — that pipeline exists to make Claude *fix*
things via exit 2, which would put the formatting knowledge back into context,
defeating the whole point.

### Correctness stance — cosmetic-or-noop, verified per invocation

- **Refuse, don't mangle.** Any unknown flag or genuine ambiguity → leave that
  command **byte-for-byte unchanged**. Refuse is the default for *any*
  uncertainty, per-command (other commands in the file still format). Never guess
  an arity.
- **Per-invocation guard, purely textual/AST — never executes mlr.** Before
  writing back, assert (1) formatter idempotence (`format(format(x)) == format(x)`,
  running *our* code) and (2) a static token-multiset check: the multiset of
  resolved argument tokens is preserved modulo the known alias map. If either
  fails → write nothing. Do **not** run the mlr command as a check — it could
  produce files, or hang on big inputs.
- **Idempotent:** `format(format(x)) == format(x)`.

## Scope of rewrites (settled set — closed)

The cut is cosmetic (tool owns, retires skill prose) vs semantic (skill keeps).

**Tool performs (all computation-preserving):**

1. `then` → `+` (chain separator).
2. Long → short/canonical flag spelling: `--tsv`→`-t`, `--csv`→`-c`,
   `--json`→`-j`, headerless long forms → `--hi`/`--ho`/`-N`, etc. (Retires the
   skill's *"Short flags only"* and format-spelling tips.)
3. **`+ \` one-verb-per-line reflow** (see Emission/reflow). (Retires the skill's
   *"Line breaks"* section.)
4. **Single literal trailing filename → `--from`** *(guarded)*. Move a trailing
   input file to `--from` iff the trailing input is **exactly one bare literal
   word** — no glob metachar, no `$`, no `$(`, no `{`. Rationale: `--from` binds
   exactly one word, and glob/brace/command-sub/variable tokens have unknowable
   runtime word-arity (an array `$files` or `raw/*.tsv` expands to ≠1 word, so
   `--from <it>` would bind only the first and silently drop the rest). Zero /
   multiple / any non-literal trailing token → leave the trailing group alone
   (the file stays a valid trailing positional). Multiple literal files are *not*
   folded to repeated `--from` (verbose, low value). (Retires *"Filenames at the
   very end… or via `--from`"*.)

**Advisory (rewrites nothing) — manual-CLI-only:**

- **Flag oversized inline DSL.** When a `put`/`filter` body is multi-statement,
  warn to extract it to `-f script.mlr`. Metric (computed by inspecting the
  opaque `raw_string`, no DSL formatting): flag iff the body **contains a
  newline** OR has **≥3 top-level `;`-separated statements**, char-count backstop
  ~120. **Suppressed in the hook** (a silent `Skill(commit)` hook has no channel
  to surface it — Stop/silent hooks can't inject context, `systemMessage` doesn't
  reach the model). Lowest-priority feature; fine to defer out of v1.

**Explicitly rejected (NOT deferred):**

- **pipe → chain.** `mlr … | mlr …` is **not** reliably computation-preserving:
  each pipe **re-serializes and re-reads**, re-running type inference and number
  formatting on the intermediate text (a float that re-infers differently, an
  `--ofmt`, a quoting edge → divergent output). Safe only under a long
  conjunction (both ends mlr, identical global format flags, no header-transition
  flags, no intervening non-mlr command) that is hard to verify statically, and
  even then the re-inference risk remains. Highest-risk, lowest-frequency
  transform → the tool must never perform it. "Prefer chaining over piping" stays
  as *human-facing skill advice* (authoring-time judgment).

**Out of scope — no DSL formatting in v1.** DSL bodies inside quotes (`put '…'`,
`filter '…'`, and `"…"`) are passed through **opaque**. There are no within-DSL
formatting preferences to apply (the `/mlr` skill lists none). Opacity holds for
both quote styles — `'…'` is a `raw_string`, `"…"` is a `string` whose contents
live in `string_content`; neither exposes a word-level `then`/`+`.

## Emission / reflow (settled)

- **Chain separator render: `+ \`** — plus, space, backslash. **Forced by
  shfmt**, not aesthetic: your shfmt (`shfmt -ln zsh -i 4 -bn -ci -sr`, from
  `nvim/ftplugin/sh.lua`) collapses `+\` (no space) back onto one line but
  **preserves** `<space>\`. Emitting `+\` would let shfmt silently undo the
  entire reflow on every real script. Verified: style-A `+ \` output is
  byte-identical through those exact shfmt flags (a fixed point).
- **Style A — globals alone on line 1; every verb (including the first) on its
  own left-aligned line.** Chosen over "globals + first verb on line 1" because
  the trailing-`+ \` design exists precisely to give a clean scannable verb
  column; a first verb riding on the globals line is offset by the globals' width
  and *not in the column*.
- **Break rule — width-gated, single stable metric:** compute the **canonical
  one-line render width** (a property of content, not current layout → keeps the
  break decision idempotent). If **absolute column width ≤ 80 → one line**; if
  **> 80 → reflow to style A**. Measured as absolute on-screen column
  *including indentation* (a command at 8-col indent has 72 cols of budget).
  N = 80 is the single tunable constant (the code-line standard; 78 is a
  prose/email convention, rejected). Applies uniformly to single-verb and chains
  (short single-verb and short chains stay inline; long ones break).
- **Hang-indent: enclosing-block indent + 4 spaces.** Matches shfmt `-i 4`;
  shfmt itself re-indents continuation lines to this (verified: it repairs a
  flush-left continuation to 4 spaces), so on real scripts it is self-enforcing.
  Compute the command's own indent from the **byte offset between the preceding
  newline and `start_byte`** (tab-safe), *not* `start_point.column`.

Example (globals long enough to break, or a multi-verb chain):

```zsh
mlr -t --from data.tsv \
    filter '$score > 0.5' + \
    cut -f name,score + \
    sort -nr score
```

## Tool decision and rationale

**Host parse: tree-sitter-zsh via the native Rust `tree-sitter` crate.** The zsh
parser yields command boundaries and quote-resolved word nodes, and solves the
one non-negotiable requirement — quote-aware tokenization — for free: a quoted
DSL body arrives as a single opaque node, so a `then`/`+` inside it is never seen
at the arg level.

**mlr-arg transform: hand-written.** There is no tree-sitter grammar for the mlr
*command-line* argument grammar (the nvim "miller" grammar is the DSL). So the
per-verb chain walk and re-emission are hand-coded over the word nodes.

**Substrate: Rust (settled).** The deciding axis is *not* speed or distribution
(the hook fires at commit time, latency-irrelevant) but:

- **Correctness modeling.** "Refuse, don't mangle" is a state machine
  (global ctx → verb ctx, consumes-arg bits, positional separator detection).
  Rust's exhaustive `enum`/`match` makes an unhandled state a compile error; for
  a tool that rewrites code unsupervised, that beats a Python runtime `else`.
- **Zero runtime dependency.** A static binary in `~/.local/bin/` — no
  interpreter, no wheel resolution — for a hook that fires often.
- **No new toolchain.** The dotfiles already ship Rust tools (`anyrun-qalc`,
  `zsh/completion/complgen`); tree-sitter is native Rust (no binding layer).

The **generator/prober is language-independent** (build-time); Python is fine
there (fastest to author). The plan's original Python lean was only by analogy
to `rules.py`, which is a build-time generator, not a hot path.

Rejected hosts:

- **ast-grep as the rewriter.** Declarative match→static-fix: cannot carry the
  stateful consumes-arg walk, cannot compute the `+ \` reflow, cannot scope
  renames by position, cannot pipe through an external formatter. Only ever a
  locator — a role tree-sitter fills here.
- **Headless-nvim.** Enormous startup per format; must run with no editor; nvim's
  only mlr asset (the DSL grammar) doesn't apply to chain formatting. nvim is a
  *consumer* (external formatter), never a dependency.
- **Formatter frameworks (Topiary / shfmt / beautysh).** None hosts the stateful
  consumes-arg walk (#2 of {token-sub, stateful-consumes-arg, computed-reflow}) —
  the language-independent blocker. Topiary's predicates are local-only; shfmt is
  a fixed non-extensible Go layout formatter (it is our *coexistence partner*, not
  a host); beautysh is a regex indenter.

### Reused infrastructure (borrow, don't build)

- **`tree-sitter` crate** — parsing, `TreeCursor` traversal, byte-range splicing
  (`start_byte`/`end_byte`/`utf8_text`). Spine for both the left-to-right walk and
  re-splicing rewritten spans.
- **`ropey`** (or plain byte-buffer edits) for the source-splice.
- **`pretty`** (Wadler–Lindig for Rust) — reflow backend: build a doc of
  subcommands and let `group`/`nest` emit the `+ \` continuations rather than
  hand-managing columns.
- **Idempotence discipline** (from Topiary): format twice, assert byte-equality —
  a test invariant.
- Design vocabulary only: difftastic's `atom_nodes` (opaque subtrees) matches how
  we treat quoted DSL bodies.

## Algorithm (mlr pass)

1. Parse the zsh source; visit each `command` node whose head word is `mlr`.
2. **Stitch split chains (see Re-parse, below):** if an mlr command's *last
   argument word is `+`*, absorb the immediately-following sibling `command`
   node; repeat while the previous fragment ends in `+`. This reconstructs a
   `+\`-continued chain (which the grammar splits into multiple command nodes)
   into one logical command before the walk.
3. Collect argument word-nodes (quoting already resolved; opaque quoted bodies
   stay single nodes).
4. **Non-chain modes:** if the first token is a standalone mode (`help`,
   `version`, `repl`, `lecat`, `termcvt`, `regtest`, `--usage`, …), leave the
   command untouched — not record-processing chains.
5. **Uniform left-to-right consumes-arg walk:**
   - Start in *global* context. Skip the value of each consuming global flag.
     The first non-flag, non-consumed token is the **first verb**.
   - At each un-consumed bareword `then`/`+` → **separator**; the token
     immediately after it *is* the next verb (positional — no verb-name
     membership test, so a value equal to a verb name can't misfire).
   - Within a verb, use that verb's consumes-arg bits to skip flag values.
   - **`=`-attachment:** a `--long=…` token is self-contained → consumes **0**
     following tokens; a bare `--long` consults the bit → 1 if set; a short `-x`
     always uses space-form (consult the bit). Verified: mlr global long flags
     accept `=` (`--ofmt='%.2f'` applies); short flags do not (`-f=x` →
     "not recognized").
6. **Emit** per Emission/reflow: canonicalize known flags; apply the `--from`
   rewrite under its guard; reprint everything else verbatim; splice back
   preserving surrounding shell and computed indentation.

### Re-parse behavior — the plan's former "blocker", now dissolved (verified)

Spiked against the installed tree-sitter-zsh (`georgeharker` fork, via nvim's
compiled `zsh.so`). The plan previously asserted `+\`-continued chains parse as
three command nodes and that "the space is not what splits them." **Both were
wrong — verified backwards:**

| Input form | `command` nodes |
|---|---|
| `+ \` (space — the **emitted** form) | **1** |
| `+\` (no space — the skill's old style) | **3** |
| `then` | **1** |
| `"…then…"` double-quoted DSL body | **1** (opaque) |
| inside a function | **1** |

Consequences:

- **Emitted `+ \` parses as a single command → idempotence on our own output is
  free.** No pre-join, no stitch needed for what we emit.
- **Reading `+\` (existing scripts / whatever Claude writes) → stitch post-parse**
  on trailing-`+` (Algorithm step 2). The split fragments are siblings under
  `program`; fragment 1 ends in a `+` word (verified structure). ~10 lines. The
  nvim config documents the identical split (`queries/zsh/injections.scm:17-23`).
- **Whole-file pre-join rejected.** It runs before command boundaries are known,
  so it would delete a `\⏎` inside an unrelated quoted string (`x='a\⏎b'`)
  elsewhere in the file → silent corruption → violates cosmetic-or-noop. Stitch
  touches only mlr chains; zero corruption risk.

### Verified rare edge cases (mlr 6.20.2, exit 0)

`--ifs +`, `--ips +` (separator value = `+`), `cut -f then`, `sort -nf +` (field
name = separator token), `--ifs sort` (global flag value = verb name). The
uniform consumes-arg walk covers these; anything it can't resolve → refuse.

## Data dependency and generation

Needed, per (context, flag): a single **consumes-arg** bit (verified: mlr has no
>1-arity flags — comma-lists like `-f a,b,c` are one token). Plus: verb list, the
non-chain mode list, and the long↔short alias map.

**The bit is derived behaviorally from mlr, not from `.opt` convention.** The
`{…}`-leading-bracket heuristic is wrong for prose-bracket consuming flags
(`--gen-start`/`--gen-stop`/`--gen-step`/`--gen-field-name` all consume but have
pure-prose brackets), and `verb/*.help.opt` is a lossy completion artifact.

**Generation pipeline** (build-time, output is a checked-in static table):

1. **Flag inventory** from `config/miller/completion/` (`flags.help` for globals,
   `verb/*.help.opt` for verbs) — used *only* to enumerate flag names per context.
   Filter lossy shapes: drop wrap fragments (`-x.`/`-x,`), compsys positional
   specs (`N:…:`, `:…:_fn`), dedup repeated flag lines.
2. **Behavioral arity probe** — for each (context, flag), run `mlr <verb> <flag>`
   with the flag last and no value; set the bit **TRUE iff** stderr matches
   `option "<flag>" missing argument(s)` *keyed to that flag name*; FALSE on
   success / `not recognized` / other. Side-effect-free (errors before
   processing). **Error masking:** a verb requiring another flag may error first
   and hide the signal (e.g. `join -j` masked by missing `-f`); for such verbs,
   probe against a minimal valid skeleton, or mark inconclusive → **refuse to
   rewrite** any command using that flag. This replaces the `{…}` heuristic + LLM
   audit as the authoritative, deterministic source of truth.
3. **Rename map** (long↔short) from
   `mlr help format-conversion-keystroke-saver-flags` (authoritative), curated.
   Do **not** infer aliases from identical description text: `--t2t`/`--c2c`/
   `--j2j` share `-t`/`-c`/`-j` descriptions but are *distinct* format-pair flags
   — exclude from the fold.

Stamp the mlr version (currently **6.20.2**) in the generated table header;
regenerate on any mlr version bump.

## Architecture and placement

- **Name: `fmt-zsh-mlr`.** Scheme is `fmt-zsh-<what>` so the formatter family is
  discoverable in the binary namespace (`fmt-zsh<TAB>`) while config dirs stay
  flat. `zsh` (not `sh`): the tool parses tree-sitter-zsh, relies on zsh
  word-split semantics, runs under shfmt `-ln zsh`, and scopes out bash. This
  reserves `mlrfmt` / `fmt-mlr-*` for a future mlr-*DSL* (language) formatter —
  no rename needed if that ships.
- **Home: `config/fmt-zsh-mlr/`** (flat per-program dir, matching the dotfiles
  "check `config/<program>/` first" rule; no category-grouping subdir — the repo
  has 80+ flat program dirs and grouping happens in the binary name instead).
  Holds: the generator, the checked-in mlr-version-stamped arity/alias table, the
  Rust formatter, `test.sh`, and `install.sh` (builds + symlinks the binary into
  `~/.local/bin/`). The behavioral-probe generator no longer needs the
  completion-parsing tooling; it reads `config/miller/completion/` only to
  enumerate flag names.
- **zsh grammar: tree-sitter-zsh**, pinned to the maintained `georgeharker` fork
  (not the archived `tree-sitter-grammars` one — the nvim config uses georgeharker
  and it parses the mlr-embedding constructs cleanly). Byte-parity with nvim is
  not required; pin a version, build its C source via the `tree-sitter` crate. Not
  tree-sitter-bash. **Heredoc case spiked (verified):** `mlr … then …` inside a
  `<<EOF` heredoc parses as a single opaque `heredoc_body` node, *not* a `command`
  — the command-node visitor never sees it, and a real sibling `mlr` command
  parses normally. Zero corruption risk; no special handling. The
  `+\`-continuation behavior is likewise already spiked (above).

## nvim integration / shfmt coexistence (settled — order-independent)

Register as an external formatter (`formatprg` / conform.nvim / `gq`), like
`shfmt`. Verified: shfmt (`-ln zsh -i 4 -bn -ci -sr`) leaves our style-A `+ \`
output byte-identical, including nested-in-function, and re-indents continuations
to 4 spaces. So the two never fight in any order — no "run ours last", no
span-gating. `+ \` is required for this (see Emission). Note: the `/mlr` skill's
markdown fences are *not* processed by shfmt, so we cannot lean on shfmt to
pre-join `+\`; the formatter owns the continuation re-parse itself regardless
(the stitch above).

## Testing

- **Fixtures:** real mlr commands from the skills' fences; the verified collision
  cases; multi-line inputs; commands embedded in surrounding shell (pipes,
  `$(…)`, a genuine `<<EOF` heredoc, varied/nested indentation).
- **Idempotence** including on already-`+ \`-formatted input and on `+\`
  (no-space, stitch path); refuse-cases; round-trip where meaningful.
- **Reflow:** the N=80 boundary (a command at exactly 80 vs 81 cols); single-verb
  short (inline) vs long (break); indentation for commands in a function body, a
  `$(…)`, and a pipe.
- **`--from` guard:** single literal → moved; glob / `$var` / `$(…)` / `{…}` /
  multiple → untouched.
- **Behavioral arity probe's own test:** assert the probed bit against a live mlr
  run for the known-tricky flags (`--gen-*`, `cut -f`, `sort -f`, `nest --evar`),
  including a masked verb (`join`).

## Follow-on work (part of landing the tool)

- **Delete** the now-tool-enforced formatting prose from the `/mlr` skill: *Short
  flags only*, the *Line breaks* (`+\`) section, filename-placement guidance.
  Keep semantic guidance (chain-vs-pipe preference, `--from` over piping as
  advice, verb selection, all Gotchas).

## Decisions (all settled)

- **Oversized-inline-DSL advisory: deferred out of v1.** It rewrites nothing, so
  it retires no skill prose (zero movement on the primary benefit), is
  manual-CLI-only (suppressed in the hook anyway), and is the lowest-priority
  feature. v1 ships the four computation-preserving rewrites that actually shrink
  the skill. The `newline`-or-`≥3;`-or-~120-char metric stays documented for v1.1.
- **Staging order vs the `Skill(commit)` hook: resolved** — see Invocation model.
  No re-stage in the hook.
- **Heredoc-embedded-mlr: spiked, passes** — see Architecture/placement. Opaque
  `heredoc_body`, no special handling.
