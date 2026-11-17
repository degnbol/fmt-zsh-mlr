//! End-to-end tests: pipe source through the compiled binary, check stdout.
//! Fixtures are real mlr shapes from the /mlr skill plus the plan's verified
//! collision and edge cases.

use std::io::Write;
use std::process::{Command, Stdio};

/// Run the binary on `input` and assert that it exits with status 0.
///
/// Args:
///     input: Text fed to stdin.
///
/// Returns:
///     stdout and stderr.
fn run(input: &str) -> (String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fmt-zsh-mlr"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "non-zero exit for:\n{input}");
    (String::from_utf8(out.stdout).unwrap(), String::from_utf8(out.stderr).unwrap())
}

fn fmt(input: &str) -> String {
    run(input).0
}

/// Assert the exact formatting. The binary itself checks that it is a fixed point.
fn check(input: &str, want: &str) {
    assert_eq!(fmt(input), want, "\n--- input ---\n{input}");
}

/// Assert the command is left byte-for-byte unchanged (refused).
fn unchanged(input: &str) {
    assert_eq!(fmt(input), input, "expected no change");
}

#[test]
fn then_to_plus_and_short_flags() {
    check(
        "mlr --tsv filter '$x>0' then head -n 5 data.tsv\n",
        "mlr -t --from data.tsv filter '$x>0' + head -n 5\n",
    );
    check("mlr --csv cat a.tsv\n", "mlr -c --from a.tsv cat\n");
    check("mlr --json cat a.tsv\n", "mlr -j --from a.tsv cat\n");
}

#[test]
fn headerless_combine() {
    check("mlr --hi --ho cat a.tsv\n", "mlr -N --from a.tsv cat\n");
    check(
        "mlr --implicit-csv-header --headerless-csv-output cat a.tsv\n",
        "mlr -N --from a.tsv cat\n",
    );
    // Only one half present → no fold.
    check("mlr --hi cat a.tsv\n", "mlr --hi --from a.tsv cat\n");
}

#[test]
fn format_pair_combine() {
    check("mlr --icsv --otsv cat a.csv\n", "mlr --c2t --from a.csv cat\n");
    check("mlr --ijson --otsv head then tac\n", "mlr --j2t head + tac\n");
    check("mlr --ojson --icsv --hi cat\n", "mlr --c2j --hi cat\n");
    check("mlr --itsv --ojson cat\n", "mlr --t2j cat\n");
    // Another flag writing a format or separator option makes the pair differ
    // from its fold (`--j2t` leaves an earlier `--ofs` in place, `--otsv` resets it).
    check("mlr --ofs ';' --ijson --otsv head then tac\n", "mlr --ofs ';' --ijson --otsv head + tac\n");
    check("mlr --ofs=';' --ijson --otsv head then tac\n", "mlr --ofs=';' --ijson --otsv head + tac\n");
    check("mlr --icsv --otsv --ojson head then tac\n", "mlr --icsv --otsv --ojson head + tac\n");
    check("mlr --icsv --icsv --otsv head then tac\n", "mlr --icsv --icsv --otsv head + tac\n");
    check("mlr --csv --otsv head then tac\n", "mlr -c --otsv head + tac\n");
    // The fold takes the first flag's place; flags that write other options stay.
    check("mlr --icsv --ifs ';' --otsv cat\n", "mlr --c2t --ifs ';' cat\n");
    check("mlr --hi --icsv --ho --otsv cat\n", "mlr -N --c2t cat\n");
}

#[test]
fn flag_values_are_not_flags() {
    check("mlr --from --icsv --otsv head then tac\n", "mlr --from --icsv --otsv head + tac\n");
    check("mlr --from --csv head then tac\n", "mlr --from --csv head + tac\n");
}

#[test]
fn reflow_is_width_gated() {
    // Short chain stays inline.
    check(
        "mlr -t filter '$x>0' + head -n 5\n",
        "mlr -t filter '$x>0' + head -n 5\n",
    );
    // Long chain reflows to style A (+ \ continuations).
    check(
        "mlr -t --from d.tsv filter '$score > 0.5' then cut -f aaaa,bbbb,cccc then sort -nr score\n",
        "mlr -t --from d.tsv \\\n    filter '$score > 0.5' + \\\n    cut -f aaaa,bbbb,cccc + \\\n    sort -nr score\n",
    );
}

#[test]
fn reflow_width_boundary() {
    // Non-eliminable filler (`+ sort -f x`) so the fixture round-trips: the fixed
    // head+tail `mlr -t cut -f ` + ` + sort -f x` is 26 chars, so pad(54) = 80
    // (inline) and pad(55) = 81 (break).
    let pad = |n: usize| format!("mlr -t cut -f {} + sort -f x\n", "a".repeat(n));
    // 80 columns → one line; 81 → break. No `--from`, so the head rides with the
    // first verb and only the verb boundary breaks.
    assert_eq!(fmt(&pad(54)), pad(54));
    assert!(fmt(&pad(55)).starts_with("mlr -t cut"));
    assert!(fmt(&pad(55)).contains(" + \\\n    sort"));
}

#[test]
fn head_isolated_only_when_it_carries_a_value() {
    // Bare toggles only (`-t`): an over-width chain keeps the head on the first verb's
    // line and breaks only between verbs — `mlr -t \` alone would be pointless churn.
    check(
        "mlr -t join -j mcsa_id,mechanism_id,step_id -f left.tsv + sort -nf mcsa_id,mechanism_id,step_id\n",
        "mlr -t join -j mcsa_id,mechanism_id,step_id -f left.tsv + \\\n    sort -nf mcsa_id,mechanism_id,step_id\n",
    );
    // Toggle-only single verb has no verb boundary to break at, so an over-width
    // chain stays a one-liner (nothing to gain from splitting the head).
    unchanged(&format!("mlr -t join -j {} -f left.tsv\n", "k".repeat(80)));
    // A value-carrying global flag makes the head worth isolating — `--from` and,
    // just as well, any other value flag (`--ofmt`).
    let with_from = format!("mlr -t --ho --from ./{}.tsv join -j k\n", "d".repeat(50));
    assert!(fmt(&with_from).contains(" \\\n    join"));
    let with_ofmt = format!("mlr -t --ofmt %.6f sort -nf {}\n", "col".repeat(25));
    assert!(fmt(&with_ofmt).contains(" \\\n    sort"));
}

#[test]
fn from_move_guarded() {
    check("mlr -t cat data.tsv\n", "mlr -t --from data.tsv cat\n");
    // Non-literal or multiple trailing tokens are left in place.
    unchanged("mlr -t cat raw/*.tsv\n");
    unchanged("mlr -t cat $files\n");
    unchanged("mlr -t cat {a,b}.tsv\n");
    check("mlr -t cat a.tsv b.tsv\n", "mlr -t cat a.tsv b.tsv\n"); // multiple → untouched trailing
}

#[test]
fn dead_cat() {
    check("mlr -t --from f.tsv cat + uniq -a\n", "mlr -t --from f.tsv uniq -a\n");
    check("mlr -t cat + uniq -a f.tsv\n", "mlr -t --from f.tsv uniq -a\n");
    check("mlr -t uniq -a + cat\n", "mlr -t uniq -a\n");
    check("mlr -t uniq -a + cat + sort -nr x\n", "mlr -t uniq -a + sort -nr x\n");
    check("mlr -t cat + cat + uniq -a\n", "mlr -t uniq -a\n");
    check("mlr -t cat then uniq -a\n", "mlr -t uniq -a\n"); // then variant
    // cat with args is not identity — kept.
    check("mlr -t cat -g x + uniq -a\n", "mlr -t cat -g x + uniq -a\n");
    // Only verb — kept (Phase-4 --from move still applies).
    check("mlr -t cat data.tsv\n", "mlr -t --from data.tsv cat\n");
    // All-cats — keep one, move file.
    check("mlr -t cat + cat data.tsv\n", "mlr -t --from data.tsv cat\n");
    // A glob may expand to flags of the last verb, so its cat is kept.
    check("mlr -t uniq -a + cat raw/*.tsv\n", "mlr -t uniq -a + cat raw/*.tsv\n");
}

#[test]
fn dead_reorder() {
    // Adjacent reorder before a flag-ordered terminator → reorder dropped.
    check("mlr -t reorder -f b,a + uniq -f a,b,c f.tsv\n",
          "mlr -t --from f.tsv uniq -f a,b,c\n");
    check("mlr -t reorder -f c,b + uniq -g a,b,c f.tsv\n",
          "mlr -t --from f.tsv uniq -g a,b,c\n");
    check("mlr -t reorder -e -f a + template -f a,b,c f.tsv\n",
          "mlr -t --from f.tsv template -f a,b,c\n");
    check("mlr -t reorder -f c,b + uniq -g a,b -c f.tsv\n",
          "mlr -t --from f.tsv uniq -g a,b -c\n");
    // then→+ / short-flag canon rides along; no trailing file, reorder still dead.
    check("mlr --tsv reorder -f b,a then uniq -f a,b,c\n",
          "mlr -t uniq -f a,b,c\n");
    // Consecutive reorders both die in one pass.
    check("mlr -t reorder -f c + reorder -f b + uniq -g a,b,c f.tsv\n",
          "mlr -t --from f.tsv uniq -g a,b,c\n");
    // Downstream verb after the terminator is irrelevant to deadness.
    check("mlr -t reorder -f b,a + uniq -g a,b + sort -nr a f.tsv\n",
          "mlr -t --from f.tsv uniq -g a,b + sort -nr a\n");
    // Composes with dead-cat.
    check("mlr -t reorder -f b,a + cat + uniq -f a,b,c f.tsv\n",
          "mlr -t --from f.tsv uniq -f a,b,c\n");
    // Value-consuming reorder flag (-a is arity-1): guard's removed-bag still
    // reconciles (reorder args are verbatim, none in the rename/combine maps).
    check("mlr -t reorder -a c,b + uniq -g a,b,c f.tsv\n",
          "mlr -t --from f.tsv uniq -g a,b,c\n");
    // template with both -f and -t → accepted (has(-f) true), and safe.
    check("mlr -t reorder -f c,b + template -f a,b -t tmpl.csv f.tsv\n",
          "mlr -t --from f.tsv template -f a,b -t tmpl.csv\n");

    // Traps — reorder is LIVE, leave the chain's verbs intact.
    check("mlr -t reorder -f c,b + uniq -x a f.tsv\n",
          "mlr -t --from f.tsv reorder -f c,b + uniq -x a\n");
    check("mlr -t reorder -f c,b + uniq -a f.tsv\n",
          "mlr -t --from f.tsv reorder -f c,b + uniq -a\n");
    // Conservative miss (NOT a live-reorder trap): `template -t` w/o -f is safe to
    // eliminate before, but the recognizer keys on -f, so it's left untouched.
    check("mlr -t reorder -f c,b + template -t t.csv f.tsv\n",
          "mlr -t --from f.tsv reorder -f c,b + template -t t.csv\n");
    // Strict adjacency — intervening verb blocks elimination.
    check("mlr -t reorder -f c,b + sort -nr a + uniq -g a,b,c f.tsv\n",
          "mlr -t --from f.tsv reorder -f c,b + sort -nr a + uniq -g a,b,c\n");
}

#[test]
fn expansion_can_carry_verb_flags() {
    // `"$@"`, `$opts`, a glob or a brace can expand to flags of the verb that
    // holds it (`w -n f`), so that verb is not dead and imposes nothing.
    unchanged("w() { mlr -t sort -f a + cat \"$@\" }\n");
    unchanged("mlr -t sort -f a + cat $opts\n");
    unchanged("mlr -t reorder -f b + uniq -g a $(args)\n");
    unchanged("w() { mlr -t reorder -f b + uniq -g \"$@\" + sort -f a }\n");
    unchanged("mlr -t reorder -f b + uniq -g a,b {-a,-c} + sort -f a\n");
    // Single-quoted strings do not expand.
    check("mlr -t reorder -f b + uniq -g 'a,b' f.tsv\n", "mlr -t --from f.tsv uniq -g 'a,b'\n");
    // A dead verb that is not last still goes.
    check("w() { mlr -t cat + sort -f a \"$@\" }\n", "w() { mlr -t sort -f a \"$@\" }\n");
}

#[test]
fn separator_value_collisions() {
    // `+` is the value of --ifs, not a separator; `then` is the -f field value.
    check("mlr --ifs + cat data.tsv\n", "mlr --ifs + --from data.tsv cat\n");
    check("mlr -t cut -f then data.tsv\n", "mlr -t --from data.tsv cut -f then\n");
}

#[test]
fn positional_dsl_body() {
    // put/filter consume the DSL as their 1 operand; a trailing file still moves.
    check("mlr -t put '$y=$x*2' data.tsv\n", "mlr -t --from data.tsv put '$y=$x*2'\n");
    check("mlr -t filter '$x>0' data.tsv\n", "mlr -t --from data.tsv filter '$x>0'\n");
    // No trailing file → nothing to move.
    check("mlr -t put '$y=$x*2'\n", "mlr -t put '$y=$x*2'\n");
    // -f/-e supplies the expression: the DSL operand is gone, so the positional is
    // a file (one → moved; two → left as trailing files).
    check("mlr -t put -f s.mlr data.tsv\n", "mlr -t --from data.tsv put -f s.mlr\n");
    check("mlr -t filter -e '$x>0' data.tsv\n", "mlr -t --from data.tsv filter -e '$x>0'\n");
    unchanged("mlr -t put -f s.mlr a.tsv b.tsv\n");
}

#[test]
fn quoted_body_is_opaque() {
    // A `then` inside a double-quoted DSL body is never a separator. The body is
    // put's operand, so the trailing file still moves.
    check(
        "mlr -t put \"if (NR==1) {print}\" data.tsv\n",
        "mlr -t --from data.tsv put \"if (NR==1) {print}\"\n",
    );
}

#[test]
fn stitch_backslash_continuation() {
    // The `+\` (no space) split-chain form is stitched, canonicalized, re-emitted.
    check(
        "mlr --tsv filter '$x>0' +\\\n    cut -f name,score,category +\\\n    sort -nr score\n",
        "mlr -t filter '$x>0' + cut -f name,score,category + sort -nr score\n",
    );
}

#[test]
fn nested_in_function_and_subshell() {
    check(
        "process() {\n    mlr --tsv --from d.tsv filter '$score > 0.5' then cut -f aaaa,bbbb,cccc then sort -nr score\n}\n",
        "process() {\n    mlr -t --from d.tsv \\\n        filter '$score > 0.5' + \\\n        cut -f aaaa,bbbb,cccc + \\\n        sort -nr score\n}\n",
    );
    check("n=$(mlr --tsv --ho count data.tsv)\n", "n=$(mlr -t --ho --from data.tsv count)\n");
}

#[test]
fn pipe_is_not_joined() {
    check(
        "mlr --tsv cat a.tsv | mlr --tsv head -n 3\n",
        "mlr -t --from a.tsv cat | mlr -t head -n 3\n",
    );
}

#[test]
fn operand_consumed_then_file_moves() {
    // A verb's operand (field list / regex / rename pairs / group fields) is kept
    // with the verb; with no trailing file the command is left untouched.
    unchanged("mlr -t sec2gmt time\n");
    unchanged("mlr -c grep needle\n");
    unchanged("mlr -c rename old,new\n");
    unchanged("mlr -t label a,b,c\n");
    unchanged("mlr -t group-by shape\n");
    // A real trailing file after the operand is consumed → moved to --from.
    check("mlr -t sec2gmt time other.tsv\n", "mlr -t --from other.tsv sec2gmt time\n");
    check("mlr -c grep needle data.csv\n", "mlr -c --from data.csv grep needle\n");
    check("mlr -t group-by shape data.tsv\n", "mlr -t --from data.tsv group-by shape\n");
    // A non-operand verb still gets the move.
    check("mlr -t sort -nr x data.tsv\n", "mlr -t --from data.tsv sort -nr x\n");
}

#[test]
fn two_operand_verbs_not_mangled() {
    // sub/gsub/ssub take two positionals (old, new); the load-bearing case is a
    // no-file invocation, which must stay byte-for-byte put.
    unchanged("mlr -t sub -f x old new\n");
    unchanged("mlr -t gsub -f x old new\n");
    unchanged("mlr -t ssub -f x old new\n");
    // With a trailing file the two operands are kept and only the file moves.
    check("mlr -t sub -f x old new data.tsv\n", "mlr -t --from data.tsv sub -f x old new\n");
    // Underfilled (invalid mlr): one operand where two are due → no move, no panic.
    unchanged("mlr -t sub -f x old\n");
}

#[test]
fn tee_operand_is_output_file() {
    // tee's single operand is its output file; a following bareword is the chain
    // input file and moves to --from. The operand alone is left in place.
    unchanged("mlr -t tee out.tsv\n");
    check("mlr -t tee out.tsv in.tsv\n", "mlr -t --from in.tsv tee out.tsv\n");
}

#[test]
fn no_duplicate_from() {
    // A trailing file is left in place when a --from is already present.
    unchanged("mlr -t --from a.tsv cat b.tsv\n");
}

#[test]
fn bare_plus_does_not_swallow_next_command() {
    // A bare `+` ending a line (no backslash) is an argument, and the following
    // line is a separate statement — never absorbed, even with a verb-name head.
    unchanged("mlr -t cat +\nhead -n 5 foo\n");
    unchanged("mlr -t cat +\nsort foo\n");
    unchanged("mlr -t cat +\ncat foo\n");
}

/// The stderr line reported for a statement joined to an earlier one.
///
/// Args:
///     row: 1-based row of the joined statement.
///     host_row: 1-based row of the statement it was joined to.
fn swallow_report(row: usize, host_row: usize) -> String {
    format!(
        "fmt-zsh-mlr: <stdin>:{row}: parsed as part of row {host_row} (tree-sitter-zsh bug); \
         mlr chains there may be left unformatted\n"
    )
}

#[test]
fn newline_swallow_refused_and_reported() {
    // tree-sitter-zsh joins the next statement into the host across the newline.
    // Rewriting the host would move code between statements.
    for (input, row) in [
        // swallowed into the mlr command's arguments
        ("a | b | mlr -t head -n 1\nprint done > o\n", 2),
        // the escaped newline inside the host is not a swallow; the bare one is
        ("a | b | mlr -t cat +\\\n    head -n 1\nx y > o\n", 3),
        // swallowed into the mlr stage of a decompressor pipe
        ("a | gzcat f.gz | mlr -t cat\nthen head -n 1 > o\n", 2),
        // swallowed into a `file_redirect`; already unchanged, guards the report
        ("a | b | c | d > o\nmlr -t cat then head -n 1 | y > p\n", 2),
        // a `\` that ends a comment does not continue the line
        ("a | b | mlr -t cat then head -n 1 # x \\\nprint done > o\n", 2),
        ("a | b | c | d > o # x \\\nmlr -t cat then head -n 1 | y > p\n", 2),
        // zsh reads `\` + CRLF as an escaped `\r`, not a line continuation
        ("a | b | mlr -t cat then head -n 1 \\\r\nprint done > o\n", 2),
        ("a | b | mlr -t cat then head -n 1\r\nprint done > o\r\n", 2),
    ] {
        assert_eq!(run(input), (input.to_string(), swallow_report(row, 1)), "\n--- input ---\n{input}");
    }
}

#[test]
fn newline_swallow_in_error_tree_refused_silently() {
    let input = "a | b | mlr -t head -n 1\nprint done > o\n)\n";
    assert_eq!(run(input), (input.to_string(), String::new()));
}

#[test]
fn newline_swallow_into_redirect_keeps_mlr_formatting() {
    // Only the `file_redirect` spans the newline, not the mlr command's own children.
    let input = "a | b | c | mlr -t cat then head -n 1 > o\nx | y > p\n";
    check(input, "a | b | c | mlr -t head -n 1 > o\nx | y > p\n");
    assert_eq!(run(input).1, swallow_report(2, 1));
}

#[test]
fn refuse_unknown_and_modes() {
    unchanged("mlr --bogus-flag cat data.tsv\n");
    unchanged("mlr -t frobnicate -x data.tsv\n");
    unchanged("mlr --version\n");
    unchanged("mlr help topics\n");
    // A `then` inside a heredoc body is not a command.
    unchanged("cat <<EOF\nmlr -t foo then bar\nEOF\n");
}

#[test]
fn gz_pipe_folds_to_from() {
    // Each decompressor spelling folds into --from; the mlr chain reformats too.
    check("gzcat a.tsv.gz | mlr -t cat\n", "mlr -t --from a.tsv.gz cat\n");
    check("gunzip -c a.tsv.gz | mlr -t cat\n", "mlr -t --from a.tsv.gz cat\n");
    check("gzip -dc a.tsv.gz | mlr -t cat\n", "mlr -t --from a.tsv.gz cat\n");
    // then→+ and short-flag canonicalization ride along.
    check(
        "gzcat a.tsv.gz | mlr --tsv filter '$x>0' then head -n 5\n",
        "mlr -t --from a.tsv.gz filter '$x>0' + head -n 5\n",
    );
    // A downstream stage after mlr survives, outside the folded span.
    check(
        "gzcat a.tsv.gz | mlr -t cat | head -n 3\n",
        "mlr -t --from a.tsv.gz cat | head -n 3\n",
    );
}

#[test]
fn gz_pipe_refuses() {
    // Operand not a bare `.gz` literal.
    unchanged("gzcat \"a.tsv.gz\" | mlr -t cat\n");
    unchanged("gzcat $f | mlr -t cat\n");
    unchanged("gzcat *.tsv.gz | mlr -t cat\n");
    unchanged("gzcat a.tsv | mlr -t cat\n");
    // Wrong operand count.
    unchanged("gzcat | mlr -t cat\n");
    unchanged("gzcat a.tsv.gz b.tsv.gz | mlr -t cat\n");
    // Wrong / extra decompressor flags.
    unchanged("gunzip a.tsv.gz | mlr -t cat\n");
    unchanged("gzcat -f a.tsv.gz | mlr -t cat\n");
    unchanged("gzip -d -c a.tsv.gz | mlr -t cat\n");
    // A redirect on the decompressor is not unwrapped.
    unchanged("gzcat 2>/dev/null a.tsv.gz | mlr -t cat\n");
    // Decompressor not the pipeline head; an intervening stage before mlr.
    unchanged("cat x | gzcat a.tsv.gz | mlr -t cat\n");
    unchanged("gzcat a.tsv.gz | grep x | mlr -t cat\n");
    // mlr already reads a file → the fold refuses (the decompressor pipe stays);
    // the inner mlr still reformats on its own (trailing b.tsv → --from).
    unchanged("gzcat a.tsv.gz | mlr -t --from b.tsv cat\n");
    check(
        "gzcat a.tsv.gz | mlr -t cat b.tsv\n",
        "gzcat a.tsv.gz | mlr -t --from b.tsv cat\n",
    );
}

#[test]
fn nested_chain_in_formatted_chain() {
    check(
        "mlr --icsv --otsv join -j k -f <(mlr --icsv --otsv cat x.csv) then head y.csv\n",
        "mlr --c2t --from y.csv join -j k -f <(mlr --c2t --from x.csv cat) + head\n",
    );
    // A chain that starts in the middle of a line: its continuation lines are
    // indented 4 past the line's indent.
    check(
        "  x=$(mlr --icsv --otsv filter '$aaaaaaaaaaaa > 1000000' then cut -o -f name,value,category then head -n 10 x.csv)\n",
        "  x=$(mlr --c2t --from x.csv \\\n      filter '$aaaaaaaaaaaa > 1000000' + \\\n      cut -o -f name,value,category + \\\n      head -n 10)\n",
    );
    // The continuation lines repeat the line's indent: a tab stays a tab.
    check(
        "\tx=$(mlr --icsv --otsv filter '$aaaaaaaaaaaa > 1000000' then cut -o -f name,value,category then head -n 10 x.csv)\n",
        "\tx=$(mlr --c2t --from x.csv \\\n\t    filter '$aaaaaaaaaaaa > 1000000' + \\\n\t    cut -o -f name,value,category + \\\n\t    head -n 10)\n",
    );
    // The outer chain is already formatted; only the nested one changes.
    check(
        "mlr -t --from y.tsv join -j k -f <(mlr --icsv --otsv cat x.csv) + head\n",
        "mlr -t --from y.tsv join -j k -f <(mlr --c2t --from x.csv cat) + head\n",
    );
    // A nested chain in a decompressor pipe.
    check(
        "gzcat a.tsv.gz | mlr --tsv join -j k -f <(mlr --icsv --otsv cat x.csv) then head\n",
        "mlr -t --from a.tsv.gz join -j k -f <(mlr --c2t --from x.csv cat) + head\n",
    );
    // Columns count characters, not bytes: `ø` is 2 bytes. The result is 78
    // characters, so both chains fit.
    check(
        "mlr -t put '$x=\"øøøøa\"' + join -j k -f <(mlr -t --from x.tsv cat) y.tsv\n",
        "mlr -t --from y.tsv put '$x=\"øøøøa\"' + join -j k -f <(mlr -t --from x.tsv cat)\n",
    );
}

#[test]
fn format_wrapper_call() {
    const W: &str = "w() { mlr -t head \"$@\" }\n";
    let check_after = |call: &str, want: &str| check(&format!("{W}{call}"), &format!("{W}{want}"));
    let unchanged_after = |call: &str| unchanged(&format!("{W}{call}"));

    check_after("w then filter '$x>1' then cut -f x\n", "w + filter '$x>1' + cut -f x\n");
    check_after(
        "w then filter '$value > 1000' then cut -o -f name,value,category then sort -nr value then head -n 10\n",
        "w + filter '$value > 1000' + \\\n    cut -o -f name,value,category + \\\n    sort -nr value + \\\n    head -n 10\n",
    );
    // No `--from` move and no dead-verb elimination: both need the wrapper's flags.
    check_after("w then cut -f x data.tsv\n", "w + cut -f x data.tsv\n");
    check_after("w then cat then head\n", "w + cat + head\n");
    // A call that is a chain of its own continues over `+\`.
    check_after("w + cat +\\\n  head\n", "w + cat + head\n");
    // Global flags in the call are refused.
    unchanged_after("w then -n 2 cat\n");
    // No leading separator.
    unchanged_after("w data.tsv\n");
    // A chain in the arguments of a call is formatted, whether the call is or not.
    check_after(
        "w x.tsv <(mlr --icsv --otsv cat x.csv)\n",
        "w x.tsv <(mlr --c2t --from x.csv cat)\n",
    );
    check_after(
        "w then join -j k -f <(w then cat) then cat\n",
        "w + join -j k -f <(w + cat) + cat\n",
    );

    let call = "w then cat then head\n";
    let formatted = "w + cat + head\n";
    for def in [
        "w() { mlr -c filter '$x>1' \"$@\" }\n",
        "function w { mlr --ifs $' ' -t head \"$@\" }\n",
    ] {
        check(&format!("{def}{call}"), &format!("{def}{formatted}"));
    }
    // tree-sitter-zsh parses a body split with `+\` as two commands.
    check(
        &format!("w() {{\n    mlr -t filter '$x>1' +\\\n        head \"$@\"\n}}\n{call}"),
        &format!("w() {{\n    mlr -t filter '$x>1' + head \"$@\"\n}}\n{formatted}"),
    );
    unchanged(&format!("{call}{W}"));
    for def in [
        "w() { mlr -t head \"$@\" | sort }\n",
        "w() { echo hi; mlr -t head \"$@\" }\n",
        "w() {\n    # rows\n    mlr -t head \"$@\"\n}\n",
        "w() { mlr -t head \"$@\" > out.tsv }\n",
        "w() { mlr -t head -n $1 \"$@\" }\n",
        "w() { mlr -t head $@ }\n",
        "w() { mlr -t grep \"$@\" }\n",
        "w() { mlr -t cut -f \"$@\" }\n",
        "w() { mlr -t cat a.tsv \"$@\" }\n",
        "w() { mlr -t head \"$@\" }\nw() { mlr -t cat \"$@\" }\n",
    ] {
        unchanged(&format!("{def}{call}"));
    }
}

#[test]
fn non_mlr_left_alone() {
    unchanged("awk '{print $1}' data.tsv\n");
    unchanged("echo mlr then cat\n");
}
