#!/usr/bin/env python3
"""Generate the mlr-version-stamped arity/alias table for fmt-zsh-mlr.

The `fmt-zsh-mlr` formatter rewrites mlr invocations in zsh source. To walk a
chain left-to-right it must know, per (context, flag), whether the flag consumes
the following token (the *consumes-arg bit*), plus the verb list, how many
positional operands each verb consumes before its trailing filename list (so
genuine input files can be told from operands and moved to `--from`), the
non-chain mode list, and the long->short rename map. This script derives all of
that and writes `mlr-table.json`.

Two data sources:

  config/miller/completion/data/
                              flag-name inventory only (flags.help for globals,
                              verb/*.help.opt for verbs). Never used to infer
                              arity -- the {…}-leading-bracket heuristic is wrong
                              for prose-bracket consuming flags.
  mlr itself (behavioral)     the consumes-arg bit, probed per (context, flag).

Operand arity is NOT behaviorally probed -- a probe distinguishes only
operand/no-operand, misses sub/gsub/ssub's two positionals, and misclassifies
verbs like aux-list/seqgen; help usage lines omit the positionals too. It is a
hand-curated table (OPERAND_ARITY), source-derived from the mlr Go source
(pkg/transformers/) and integrity-checked against the enumerated verb list.

The bit is TRUE iff `mlr [verb] <flag>` (flag last, no value, empty stdin) fails
to read the value, which mlr signals two ways: the clean `option "<flag>" missing
argument(s)` error, or -- for flags whose value-read indexes the arg list without
a bounds check -- a Go `panic: ... index out of range` (exit 2). Both mean the
flag consumes; e.g. `head -n`/`tail -n` panic rather than erroring cleanly. mlr
parses flags left-to-right *before* semantic validation, so a consuming flag
placed last always trips one of these regardless of other required flags -- no
masking, no skeleton needed (verified: `join -j` reports its own missing-argument,
not a masked `-f` error).

Run with no args (install.sh does this) to regenerate mlr-table.json; needs mlr
on PATH. Run with `test` to self-check the offline parsing/curation logic (no
mlr, no network).
"""
import gzip
import json
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
COMPLETION = HERE.parent / "miller" / "completion" / "data"
OUT = HERE / "mlr-table.json"

# A clean flag token: one or two leading dashes, then alnum, then alnum/dash.
# Keeps -t, --tsv, -N, -1..-9 (sec2gmt); rejects the completion file's lossy
# shapes -- description wrap fragments (-g., -u,, -v/-d/-D,), compsys positional
# specs (1:old:, :…:_fn), and trailing-colon arg hints (--mono:, -r:).
FLAG_RE = re.compile(r"^--?[A-Za-z0-9][A-Za-z0-9-]*$")

# First token is a standalone mode, not a record-processing chain -> leave the
# whole command untouched. Sourced from `mlr help topics` / aux-list; these take
# no verb chain.
NON_CHAIN_MODES = [
    "help", "version", "--version", "--usage", "repl",
    "lecat", "termcvt", "hex", "unhex", "aux-list", "regtest",
]

# Long -> canonical short spelling. Curated from
# `mlr help format-conversion-keystroke-saver-flags` (the single-letter
# format keystroke-savers -c/-t/-j) plus the headerless forms. The --X2X
# diagonal flags (--c2c/--t2t/--j2j) share descriptions with -c/-t/-j but are
# distinct format-pair flags -- deliberately excluded from the fold. Headerless
# short forms --hi/--ho are format-generic (behaviorally verified identical to
# the per-format long spellings for both csv and tsv).
RENAME = {
    "--csv": "-c",
    "--tsv": "-t",
    "--json": "-j",
    "--headerless-csv-output": "--ho",
    "--headerless-tsv-output": "--ho",
    "--implicit-csv-header": "--hi",
    "--implicit-tsv-header": "--hi",
    "--headerless-csv-input": "--hi",
}

# A flag *sequence* that collapses to a single short flag. `-N` == `--hi --ho`
# (behaviorally verified). Kept separate from RENAME because it is a many->one
# emission rewrite, not a token rename.
COMBINE = {"-N": ["--hi", "--ho"]}

# Positional operands each verb consumes before its trailing filename list, from
# the mlr Go source (pkg/transformers/). Verbs absent from this map take 0 (a
# trailing bareword is a file). put/filter's single DSL operand is present ONLY
# when neither -f nor -e supplies the expression -- that conditional lives in the
# formatter's walk, not here (this table records the unconditional operand count).
# sub/gsub/ssub take two (old text, new text); `sub --help` omits both, so the Go
# source is the only reliable authority for arity.
OPERAND_ARITY = {
    "sub": 2, "gsub": 2, "ssub": 2,
    "put": 1, "filter": 1, "grep": 1, "group-by": 1, "label": 1,
    "rename": 1, "sec2gmt": 1, "sec2gmtdate": 1, "tee": 1,
}


def parse_flag_names(line):
    """Extract clean flag names from one completion-file line.

    A line is `<flag>[description…]`, a bare `<flag>`, or a comma-joined pair
    like `--c2c,-c`, optionally followed by a compsys `:spec:_fn` suffix. Returns
    the list of flag tokens that pass FLAG_RE (drops lossy/wrap/positional
    shapes); empty list if none.
    """
    head = line.split("[", 1)[0].split(":", 1)[0].strip()   # drop desc + compsys spec
    parts = [p.strip() for p in head.split(",")]
    if len(parts) > 1 and all(FLAG_RE.match(p) for p in parts):
        return parts                                # genuine pair, e.g. --c2c,-c
    return [head] if FLAG_RE.match(head) else []    # else a trailing comma is a wrap fragment


def enumerate_global_flags():
    """Return the set of global flag names from flags.help."""
    names = set()
    for line in (COMPLETION / "flags.help").read_text().splitlines():
        names.update(parse_flag_names(line))
    return names


def enumerate_verb_flags():
    """Return {verb: set of flag names} for every verb with a .help.opt file.

    `-h`/`--help` appear in every verb and are dropped -- they are help modes,
    never part of a formatted chain.
    """
    verbs = (COMPLETION / "verbs.list").read_text().split()
    out = {}
    for verb in verbs:
        opt = COMPLETION / "verb" / f"{verb}.help.opt"
        names = set()
        for line in opt.read_text().splitlines():
            names.update(parse_flag_names(line))
        names.discard("-h")
        names.discard("--help")
        out[verb] = names
    return out


def mlr_version():
    """Return mlr's self-reported version string, e.g. 'mlr 6.20.2'."""
    return subprocess.run(
        ["mlr", "--version"], capture_output=True, text=True, check=True
    ).stdout.strip()


def probe_arity(verb, flag, cwd):
    """Return the consumes-arg bit for one (context, flag): 1, 0, or None.

    `verb` is None for global context. Runs `mlr [verb] <flag>` with the flag
    last, no value, empty stdin. Returns 1 if the missing value trips either the
    clean missing-argument error or a bounds-check panic (index out of range),
    0 if the flag parses without either (bare boolean flag), and None if the flag
    is unrecognized in this context (should not happen for an enumerated flag;
    signals inventory/probe disagreement -> refuse to rewrite).

    Runs in `cwd` (a throwaway dir): a parsed-but-not-erroring flag lets mlr
    start up, and a few flags (`--traceprofile`) write a file before failing on
    the absent verb, so probes are contained rather than littering the source.
    """
    argv = ["mlr"] + ([verb] if verb else []) + [flag]
    proc = subprocess.run(
        argv, capture_output=True, text=True,
        stdin=subprocess.DEVNULL, timeout=10, cwd=cwd,
    )
    err = proc.stderr
    if f'option "{flag}" missing argument(s)' in err:
        return 1
    if f'option "{flag}" not recognized' in err:
        return None
    if proc.returncode == 2 and "index out of range" in err:
        return 1  # panicked reading the absent value -> the flag consumes it
    return 0


def probe_gz_autodetect():
    """Return True iff mlr auto-decompresses a `.gz` input file by suffix.

    Gzips a one-row CSV to `<tmp>.gz`, runs `mlr --csv --from <f>.gz cat`, and
    checks the decompressed row round-trips. Guards the decompressor-pipe →
    `--from` rewrite: were a future mlr to drop extension auto-detect, this flips
    false and the formatter refuses the rewrite.
    """
    with tempfile.TemporaryDirectory() as sandbox:
        path = Path(sandbox) / "probe.csv.gz"
        with gzip.open(path, "wt") as fh:
            fh.write("x,y\n1,2\n")
        proc = subprocess.run(
            ["mlr", "--csv", "--from", str(path), "cat"],
            capture_output=True, text=True, timeout=10,
        )
    return proc.stdout == "x,y\n1,2\n"


def probe_all(global_flags, verb_flags):
    """Probe every (context, flag) concurrently.

    Returns (globals, verbs, inconclusive) where globals is {flag: bit},
    verbs is {verb: {flag: bit}}, and inconclusive lists (context, flag) pairs
    whose probe returned None.
    """
    jobs = [(None, f) for f in global_flags]
    jobs += [(v, f) for v, flags in verb_flags.items() for f in flags]
    with tempfile.TemporaryDirectory() as sandbox, ThreadPoolExecutor(max_workers=16) as pool:
        bits = list(pool.map(lambda vf: probe_arity(vf[0], vf[1], sandbox), jobs))

    # Seed every verb -- including flagless ones (only -h/--help, dropped above) --
    # so a verb with no consuming flags is still known to the formatter.
    globals_out, verbs_out, inconclusive = {}, {v: {} for v in verb_flags}, []
    for (verb, flag), bit in zip(jobs, bits):
        if bit is None:
            inconclusive.append((verb or "<global>", flag))
        target = globals_out if verb is None else verbs_out[verb]
        target[flag] = bit
    return globals_out, verbs_out, inconclusive


def check_operand_arity_integrity(verb_flags):
    """Assert every OPERAND_ARITY key is a real enumerated verb.

    Raises AssertionError naming any unknown verb -- guards the hand-curated arity
    table against drifting out of sync with the mlr version's verb inventory.
    """
    unknown = {v for v in OPERAND_ARITY if v not in verb_flags}
    assert not unknown, f"operand-arity table references non-existent verbs: {sorted(unknown)}"


def check_rename_integrity(global_flags):
    """Assert every RENAME/COMBINE flag is a real enumerated global flag.

    Raises AssertionError naming any unknown flag -- guards against a curated map
    drifting out of sync with the mlr version's actual flag inventory.
    """
    unknown = {
        f for f in (*RENAME, *RENAME.values(), *COMBINE, *sum(COMBINE.values(), []))
        if f not in global_flags
    }
    assert not unknown, f"rename map references non-existent flags: {sorted(unknown)}"


def generate():
    """Probe mlr and write the version-stamped table to mlr-table.json."""
    global_flags = enumerate_global_flags()
    verb_flags = enumerate_verb_flags()
    check_rename_integrity(global_flags)
    check_operand_arity_integrity(verb_flags)

    globals_out, verbs_out, inconclusive = probe_all(global_flags, verb_flags)
    if inconclusive:
        print(f"warning: {len(inconclusive)} inconclusive probes (recorded, "
              f"will be refused): {inconclusive}", file=sys.stderr)

    table = {
        "mlr_version": mlr_version(),
        "note": "Generated by gen-table.py; regenerate on mlr version bump.",
        "gz_autodetect": probe_gz_autodetect(),
        "non_chain_modes": NON_CHAIN_MODES,
        "rename": RENAME,
        "combine": COMBINE,
        "operand_arity": dict(sorted(OPERAND_ARITY.items())),
        "global_flags": dict(sorted(globals_out.items())),
        "verb_flags": {v: dict(sorted(f.items())) for v, f in sorted(verbs_out.items())},
    }
    OUT.write_text(json.dumps(table, indent=2) + "\n")
    print(f"wrote {OUT.name}: {table['mlr_version']}, {len(globals_out)} globals, "
          f"{len(verbs_out)} verbs ({len(OPERAND_ARITY)} operand-taking)")


def selftest():
    """Offline self-check of parsing and rename-map integrity (no mlr)."""
    cases = {
        "-f[{a,b,c} field names]": ["-f"],
        "--from[{filename}]: :->from_file": ["--from"],
        "--c2c,-c": ["--c2c", "-c"],
        "-h": ["-h"],
        "-u,": [],                       # description wrap fragment
        "-g.": [],                       # description wrap fragment
        "-v/-d/-D,": [],                 # slash-combined wrap fragment
        "--mono:[don't colorize]": ["--mono"],   # real flag; strip compsys colon
        "1:old,new pairs:_fn": [],       # compsys positional spec
        "-1[Format with 1 decimal place.]": ["-1"],
    }
    for line, want in cases.items():
        got = parse_flag_names(line)
        assert got == want, f"parse_flag_names({line!r}) = {got}, want {want}"

    check_rename_integrity(enumerate_global_flags())

    verb_flags = enumerate_verb_flags()
    check_operand_arity_integrity(verb_flags)

    # gz_autodetect is behaviorally probed at generate time (needs mlr); offline
    # we can only assert the committed table still records the true the rewrite needs.
    committed = json.loads(OUT.read_text())
    assert committed["gz_autodetect"] is True, "committed table must have gz_autodetect true"
    # Arity against the Go-source facts: the 2-operand trio, the 1-operand verbs,
    # and a spot-check that a plain 0-operand verb is absent from the map.
    for v in ("sub", "gsub", "ssub"):
        assert OPERAND_ARITY[v] == 2, f"{v} must be arity 2"
    for v in ("put", "filter", "grep", "group-by", "label", "rename",
              "sec2gmt", "sec2gmtdate", "tee"):
        assert OPERAND_ARITY[v] == 1, f"{v} must be arity 1"
    for v in ("cat", "sort", "cut", "head", "split", "seqgen", "aux-list"):
        assert v not in OPERAND_ARITY, f"{v} must be arity 0 (absent from map)"
    print("selftest ok")


if __name__ == "__main__":
    if len(sys.argv) > 1 and sys.argv[1] == "test":
        selftest()
    else:
        generate()
