#!/usr/bin/env python3
"""Generate the mlr-version-stamped arity/alias table for fmt-zsh-mlr.

The `fmt-zsh-mlr` formatter rewrites mlr invocations in zsh source. To walk a
chain left-to-right it must know, per (context, flag), whether the flag consumes
the following token (the *consumes-arg bit*), plus the verb list, how many
positional operands each verb consumes before its trailing filename list (so
genuine input files can be told from operands and moved to `--from`), the
non-chain mode list, the long->short rename map, and the flag-sequence folds
with the flags that block each fold. This script derives all of that and writes
`mlr-table.json`.

Three data sources:

  completion data dir         flag-name inventory only (flags.help for globals,
                              verb/*.help.opt for verbs). Never used to infer
                              arity -- the {…}-leading-bracket heuristic is wrong
                              for prose-bracket consuming flags.
  mlr itself (behavioral)     the consumes-arg bit, probed per (context, flag).
  mlr Go source at the        the option writes of each global flag's parser
  installed version's tag     (pkg/cli/option_parse.go), which prove each fold
                              and give the flags that block it.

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

The completion data dir is `data/` of completion_zsh_miller
(https://github.com/degnbol/completion_zsh_miller), read from env var
MLR_COMPLETION_DATA, default ${XDG_CONFIG_HOME:-~/.config}/miller/completion/data.

Run with no args to regenerate mlr-table.json; needs mlr
on PATH. Run with `test` to self-check the offline parsing/curation logic (no
mlr, no network).
"""
import gzip
import json
import os
import re
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
COMPLETION = Path(
    os.environ.get("MLR_COMPLETION_DATA")
    or Path(os.environ.get("XDG_CONFIG_HOME") or Path.home() / ".config")
    / "miller" / "completion" / "data"
)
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

# A flag *sequence* that collapses to a single short flag. Kept separate from
# RENAME because it is a many->one emission rewrite, not a token rename. The
# format pairs are the conversions to TSV and JSON in common use; any other
# `--iX --oY` -> `--X2Y` needs only an entry here.
COMBINE = {
    "-N": ["--hi", "--ho"],
    "--c2t": ["--icsv", "--otsv"],
    "--j2t": ["--ijson", "--otsv"],
    "--c2j": ["--icsv", "--ojson"],
    "--t2j": ["--itsv", "--ojson"],
}

# Parser statements by which a fold may differ from its sequence. Each is a no-op
# when no other flag writes the option, as each fold's guard ensures:
# - `irsWasSpecified = true` skips the input format's default IRS, but the
#   initial IRS "\n" is already the CSV/TSV default.
# - `--otsv` sets `OFS = "\t"` and `ofsWasSpecified = true`; without them OFS
#   takes the TSV default "\t". Not a no-op if .mlrrc sets ofs, which the
#   formatter cannot see.
NOOP_STATEMENTS = {
    "options.ReaderOptions.irsWasSpecified = true",
    'options.WriterOptions.OFS = "\\t"',
    "options.WriterOptions.ofsWasSpecified = true",
}

MLR_REPO = "https://github.com/johnkerl/miller.git"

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


def mlr_cli_source(version):
    """Return mlr's pkg/cli source directory at a release tag.

    Clones from GitHub on first use per version; later calls reuse the clone
    cached under $XDG_CACHE_HOME/fmt-zsh-mlr/.

    Args:
        version: mlr version, e.g. '6.22.0'.

    Returns:
        Path of the clone's pkg/cli directory.

    Raises:
        subprocess.CalledProcessError: The clone fails, e.g. no tag `v{version}`.
    """
    cache = Path(os.environ.get("XDG_CACHE_HOME", Path.home() / ".cache")) / "fmt-zsh-mlr"
    clone = cache / f"miller-v{version}"
    if not clone.exists():
        cache.mkdir(parents=True, exist_ok=True)
        with tempfile.TemporaryDirectory(dir=cache) as partial:
            subprocess.run(
                ["git", "-c", "advice.detachedHead=false", "clone", "--quiet", "--depth", "1",
                 "--branch", f"v{version}", MLR_REPO, partial],
                check=True,
            )
            Path(partial).rename(clone)
    return clone / "pkg" / "cli"


def parse_flag_parsers(src):
    """Map each flag defined in mlr's option_parse.go to its parser's statements.

    Args:
        src: Text of pkg/cli/option_parse.go.

    Returns:
        {flag name or alt name: frozenset of the parser body's statements}, minus
        comments, the argument-index advance and `return nil`. A `NoOpParse<n>`
        parser gives an empty set. Absent: flags with any other named parser, and
        flags whose inline parser assigns no option, as mlr's main() handles
        their effect (`-s` argsfile, `-P` profile).
    """
    boilerplate = {"*pargi += 1", "*pargi += 2", "return nil"}
    parsers = {}
    for block in re.split(r"\n\t\t\{\n", src):
        name = re.search(r'^\t\t\tname:\s*"([^"]+)"', block, re.MULTILINE)
        alts = re.search(r"^\t\t\taltNames:\s*\[\]string\{([^}]*)\}", block, re.MULTILINE)
        inline = re.search(r"parser: func\([^)]*\) error \{\n(.*?)\n\t\t\t\},", block, re.DOTALL)
        named = re.search(r"^\t\t\tparser:\s*NoOpParse\d+,", block, re.MULTILINE)
        if not name or not (inline or named):
            continue
        lines = inline.group(1).splitlines() if inline else []
        statements = frozenset(
            s for s in map(str.strip, lines) if s and not s.startswith("//") and s not in boilerplate
        )
        if inline and not written_options(statements):
            continue
        for flag in [name.group(1), *re.findall(r'"([^"]+)"', alts.group(1) if alts else "")]:
            parsers[flag] = statements
    return parsers


def check_noop_statements(cli_dir):
    """Assert the mlr defaults that make NOOP_STATEMENTS no-ops.

    Args:
        cli_dir: mlr's pkg/cli source directory.

    Raises:
        AssertionError: The initial IRS, the CSV/TSV default RS, or the TSV
            default FS is not what NOOP_STATEMENTS relies on.
    """
    types = (cli_dir / "option_types.go").read_text()
    separators = (cli_dir / "separators.go").read_text()

    def default(table, fmt):
        body = re.search(rf"var {table} = map\[string\]string\{{(.*?)\n\}}", separators, re.DOTALL)
        assert body, f"{table} not found in separators.go"
        value = re.search(rf'^\s*"{fmt}":\s*("[^"]*")', body.group(1), re.MULTILINE)
        return value and value.group(1)

    initial_irs = re.findall(r'^\s*IRS:\s*("[^"]*"),', types, re.MULTILINE)
    assert initial_irs == ['"\\n"'], f"initial IRS: {initial_irs}"
    for fmt in ("csv", "tsv"):
        assert default("defaultRSes", fmt) == '"\\n"', f"default RS for {fmt}"
    assert default("defaultFSes", "tsv") == '"\\t"', "default FS for tsv"


def written_options(statements):
    """Return the option fields that Go parser statements assign.

    Args:
        statements: Go statements, e.g. `options.WriterOptions.OFS = "\\t"`.

    Returns:
        Assigned field names, e.g. {'OFS'}.
    """
    return {m for s in statements for m in re.findall(r"Options\.(\w+)\s*=", s)}


def combine_guards(parsers, global_flags):
    """Prove each COMBINE fold and return the flags that block it.

    A fold `short` == `seq` is exact when no other flag on the command line writes
    an option that `short` or `seq` write: flag order then does not matter, and
    the statements by which `short` differs from `seq` are no-ops
    (NOOP_STATEMENTS).

    Args:
        parsers: {flag: statements of the flag's mlr parser}.
        global_flags: Global flag names of this mlr version. Flags absent from
            `parsers` block every fold, as their writes are unknown.

    Returns:
        {short: sorted global flags that block the fold}. The fold's own flags
        are included, so a repeated one blocks it.

    Raises:
        AssertionError: A fold flag is missing from `parsers`, two flags of `seq`
            write the same option, or `short` and `seq` differ by a statement
            outside NOOP_STATEMENTS.
    """
    guards = {}
    for short, seq in COMBINE.items():
        missing = {short, *seq} - parsers.keys()
        assert not missing, f"fold flags not found in mlr source: {sorted(missing)}"
        member_options = [written_options(parsers[f]) for f in seq]
        assert sum(map(len, member_options)) == len(set().union(*member_options)), (
            f"{' '.join(seq)} write a shared option, so their order matters"
        )
        seq_statements = frozenset().union(*(parsers[f] for f in seq))
        diff = parsers[short] ^ seq_statements
        assert diff <= NOOP_STATEMENTS, f"{short} != {' '.join(seq)}: {sorted(diff)}"
        options = written_options(parsers[short] | seq_statements)
        guards[short] = sorted(
            f for f in global_flags if f not in parsers or written_options(parsers[f]) & options
        )
    return guards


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
    version = mlr_version()
    cli_dir = mlr_cli_source(version.split()[-1])
    check_noop_statements(cli_dir)
    guards = combine_guards(parse_flag_parsers((cli_dir / "option_parse.go").read_text()), global_flags)

    globals_out, verbs_out, inconclusive = probe_all(global_flags, verb_flags)
    if inconclusive:
        print(f"warning: {len(inconclusive)} inconclusive probes (recorded, "
              f"will be refused): {inconclusive}", file=sys.stderr)

    table = {
        "mlr_version": version,
        "note": "Generated by mlr-table.json.py; regenerate on mlr version bump.",
        "gz_autodetect": probe_gz_autodetect(),
        "non_chain_modes": NON_CHAIN_MODES,
        "rename": RENAME,
        "combine": COMBINE,
        "combine_guard": guards,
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

    go = (
        '\n\t\t{\n\t\t\tname: "--icsv",\n\t\t\thelp: "x",\n'
        "\t\t\tparser: func(args []string, argc int, pargi *int, options *TOptions) error {\n"
        '\t\t\t\t// comment\n'
        '\t\t\t\toptions.ReaderOptions.InputFileFormat = "csv"\n\t\t\t\t*pargi += 1\n\t\t\t\treturn nil\n\t\t\t},\n\t\t},\n'
        '\n\t\t{\n\t\t\tname: "-s",\n'
        "\t\t\tparser: func(args []string, argc int, pargi *int, options *TOptions) error {\n"
        "\t\t\t\t// Already handled in main()\n\t\t\t\t*pargi += 2\n\t\t\t\treturn nil\n\t\t\t},\n\t\t},\n"
        '\n\t\t{\n\t\t\tname:     "--jsonx",\n\t\t\taltNames: []string{"--jx"},\n\t\t\tparser:   NoOpParse1,\n\t\t},\n'
    )
    assert parse_flag_parsers(go) == {
        "--icsv": {'options.ReaderOptions.InputFileFormat = "csv"'},
        "--jsonx": frozenset(),
        "--jx": frozenset(),
    }, parse_flag_parsers(go)
    assert written_options({"options.WriterOptions.OFS = \"\\t\"", "x := 1"}) == {"OFS"}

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
