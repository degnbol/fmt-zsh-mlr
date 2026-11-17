//! Locate `mlr` invocations in zsh source, stitch `+\`-split chains, and splice
//! canonical renderings back in — leaving everything else byte-for-byte.

use crate::chain::{parse_chain, Tok};
use crate::eliminate::{eliminate_dead_reorder, eliminate_dead_verbs};
use crate::parse::{has_bare_newline_gap, parser};
use crate::render::render_guarded;
use crate::table::Table;
use tree_sitter::Node;

fn node_text<'a>(node: Node, src: &'a [u8]) -> &'a str {
    node.utf8_text(src).unwrap()
}

fn is_mlr_command(node: Node, src: &[u8]) -> bool {
    node.kind() == "command"
        && node
            .child_by_field_name("name")
            .or_else(|| node.child(0))
            .map(|n| node_text(n, src) == "mlr")
            .unwrap_or(false)
}

/// A `+`-continued chain the grammar split across sibling `command` nodes reunites
/// here: a fragment whose last argument word is `+` *immediately followed by a
/// line-continuation backslash* absorbs the next command sibling. The backslash
/// check is essential — a bare `+` at end of a line is a normal argument to a
/// standalone command, and the next line is an unrelated statement that must not
/// be swallowed (even if its head word happens to be an mlr verb like `cat`).
fn is_continuation_fragment(node: Node, src: &[u8]) -> bool {
    let ends_with_plus = node
        .child(node.child_count().saturating_sub(1))
        .map(|last| last.kind() == "word" && node_text(last, src) == "+")
        .unwrap_or(false);
    ends_with_plus && src.get(node.end_byte()) == Some(&b'\\')
}

/// Argument tokens of a stitched chain: the first fragment minus its `mlr` head,
/// then every child (verb name included) of each continuation fragment.
fn collect_args<'a>(frags: &[Node], src: &'a [u8]) -> Vec<Tok<'a>> {
    let mut args = Vec::new();
    for (fi, frag) in frags.iter().enumerate() {
        let mut cursor = frag.walk();
        for (ci, child) in frag.children(&mut cursor).enumerate() {
            if fi == 0 && ci == 0 {
                continue; // skip the `mlr` command_name of the first fragment
            }
            // A continuation fragment's head is its verb, wrapped in a
            // `command_name` node; unwrap it to a bareword so the walk sees a verb.
            let kind = if child.kind() == "command_name" { "word" } else { child.kind() };
            args.push(Tok::classify(kind, node_text(child, src)));
        }
    }
    args
}

fn indent_col(src: &[u8], start: usize) -> usize {
    match src[..start].iter().rposition(|&b| b == b'\n') {
        Some(p) => start - p - 1,
        None => start,
    }
}

/// A byte range to overwrite with `text`.
struct Edit {
    start: usize,
    end: usize,
    text: String,
}

/// The gz decompressors we fold into `--from`, each with the exact flag list it
/// must carry (mlr auto-decompresses by `.gz` suffix, so these three all feed the
/// original bytes). Anything else — extra/wrong flags, ≠1 operand — refuses.
const DECOMPRESSORS: &[(&str, &[&str])] = &[("gzcat", &[]), ("gunzip", &["-c"]), ("gzip", &["-dc"])];

/// The single `.gz` bareword operand of a decompressor `command`, or None unless
/// it is exactly `<gzcat>` / `<gunzip> -c` / `<gzip> -dc` followed by one literal
/// `word` file ending in `.gz`. The command_name is child 0; the rest must match
/// the decompressor's flag list, then the lone operand.
fn decompressor_gz_operand<'a>(cmd: Node, src: &'a [u8]) -> Option<&'a str> {
    let name = cmd.child_by_field_name("name").or_else(|| cmd.child(0)).map(|n| node_text(n, src))?;
    let flags = DECOMPRESSORS.iter().find(|(n, _)| *n == name).map(|(_, f)| *f)?;

    let mut cursor = cmd.walk();
    let args: Vec<Node> = cmd.children(&mut cursor).skip(1).collect();
    if args.len() != flags.len() + 1 {
        return None; // wrong flag count or ≠1 operand
    }
    for (arg, want) in args.iter().zip(flags) {
        if arg.kind() != "word" || node_text(*arg, src) != *want {
            return None;
        }
    }
    let operand = args[flags.len()];
    let text = node_text(operand, src);
    let is_gz = operand.kind() == "word"
        && Tok::classify("word", text).is_literal_file()
        && text.ends_with(".gz");
    is_gz.then_some(text)
}

/// If `children` are a decompressor head piped straight into an stdin-reading mlr
/// (`<decompressor> FILE.gz | mlr …`), build the edit that drops the decompressor
/// and moves `FILE.gz` into the mlr chain's `--from`. Returns the edit plus the
/// mlr command's node id (so the caller skips re-rendering it standalone). The
/// deletion's safety rests on the closed decompressor set + probed mlr facts
/// (`gz_autodetect`, stdin-ignored-when-file-present), not on the multiset guard —
/// the guard only proves `FILE.gz` survived and no mlr arg was added or dropped.
fn gz_pipe_to_from(children: &[Node], src: &[u8], t: &Table) -> Option<(Edit, usize)> {
    if !t.gz_autodetect() {
        return None; // a future mlr without extension auto-detect would mis-rewrite
    }
    let decomp = *children.first()?;
    if decomp.kind() != "command" || children.get(1)?.kind() != "|" {
        return None; // head must be a bare command (not a redirected_statement) then a pipe
    }
    let mlr = *children.get(2)?;
    if !is_mlr_command(mlr, src) {
        return None; // intervening stage, or mlr not the next stage
    }
    if has_bare_newline_gap(mlr, src) {
        return None; // the node spans two statements (parser bug)
    }
    let file = decompressor_gz_operand(decomp, src)?;

    let args = collect_args(&[mlr], src);
    let mut chain = parse_chain(&args, t)?;
    if chain.globals.iter().any(|g| g.flag.text == "--from") || !chain.trailing.is_empty() {
        return None; // mlr already reads a file → rewriting would feed it both
    }

    // Feed FILE.gz through the phase-4 trailing→--from move. The guard's `original`
    // gains the same token so the before/after bags balance (--from normalizes away).
    let file_tok = Tok::classify("word", file);
    chain.trailing.push(file_tok);
    let mut original = args.clone();
    original.push(file_tok);
    let mut removed = eliminate_dead_verbs(&mut chain);
    removed.extend(eliminate_dead_reorder(&mut chain));
    let text = render_guarded(&chain, &original, &removed, indent_col(src, decomp.start_byte()), t)?;

    Some((Edit { start: decomp.start_byte(), end: mlr.end_byte(), text }, mlr.id()))
}

/// Walk `node`'s children, collecting edits for every mlr chain found (recursing
/// into non-mlr subtrees to catch chains nested in `$(...)`, functions, etc.).
fn visit(node: Node, src: &[u8], t: &Table, edits: &mut Vec<Edit>) {
    let children: Vec<Node> = {
        let mut cursor = node.walk();
        node.children(&mut cursor).collect()
    };
    // A `<decompressor> FILE.gz | mlr …` pipeline collapses to `mlr … --from FILE.gz`
    // in one edit; skip re-rendering the matched mlr standalone (it would overlap).
    let skip_mlr = (node.kind() == "pipeline")
        .then(|| gz_pipe_to_from(&children, src, t))
        .flatten()
        .map(|(edit, id)| {
            edits.push(edit);
            id
        });
    let mut i = 0;
    while i < children.len() {
        let c = children[i];
        if Some(c.id()) == skip_mlr {
            i += 1;
        } else if is_mlr_command(c, src) {
            let mut frags = vec![c];
            let mut j = i;
            while is_continuation_fragment(*frags.last().unwrap(), src)
                && children.get(j + 1).map(|n| n.kind() == "command").unwrap_or(false)
            {
                j += 1;
                frags.push(children[j]);
            }
            let start = frags[0].start_byte();
            let end = frags.last().unwrap().end_byte();
            let args = collect_args(&frags, src);
            let spans_statements = frags.iter().any(|f| has_bare_newline_gap(*f, src));
            let chain = if spans_statements { None } else { parse_chain(&args, t) };
            if let Some(mut chain) = chain {
                let mut removed = eliminate_dead_verbs(&mut chain);
                removed.extend(eliminate_dead_reorder(&mut chain));
                if let Some(text) = render_guarded(&chain, &args, &removed, indent_col(src, start), t) {
                    edits.push(Edit { start, end, text });
                }
            }
            i = j + 1;
        } else {
            visit(c, src, t, edits);
            i += 1;
        }
    }
}

/// One formatting pass: rewrite every safely-formattable mlr chain in `src`.
pub fn format_pass(src: &str, t: &Table) -> String {
    let tree = parser().parse(src, None).unwrap();
    let mut edits = Vec::new();
    visit(tree.root_node(), src.as_bytes(), t, &mut edits);
    edits.sort_by_key(|e| std::cmp::Reverse(e.start));
    let mut out = src.to_string();
    for e in edits {
        out.replace_range(e.start..e.end, &e.text);
    }
    out
}

/// Format `src`, asserting idempotence (a second pass is a no-op). Returns None if
/// the pass is not a fixed point — a bug guard that leaves the file untouched.
pub fn format_source(src: &str, t: &Table) -> Option<String> {
    let once = format_pass(src, t);
    (format_pass(&once, t) == once).then_some(once)
}
