//! Locate `mlr` invocations in zsh source, stitch `+\`-split chains, and splice
//! canonical renderings back in. Everything else stays byte-for-byte. A call of
//! an mlr wrapper (a function that ends its one mlr chain with `"$@"`) that
//! continues the chain with a separator gets canonical separators and line
//! breaks.

use crate::chain::{parse_chain, Tok};
use crate::eliminate::{eliminate_dead_reorder, eliminate_dead_verbs};
use crate::parse::{descendants, has_bare_newline_gap, parser};
use crate::render::{render_guarded, Place};
use crate::table::Table;
use std::collections::HashMap;
use tree_sitter::Node;

fn node_text<'a>(node: Node, src: &'a [u8]) -> &'a str {
    node.utf8_text(src).unwrap()
}

/// The name of a `command` node.
///
/// Args:
///     node: Any node.
///     src: The source `node` was parsed from.
///
/// Returns:
///     The name (`mlr` in `mlr -t cat`), or None if `node` is not a `command`.
fn command_name<'a>(node: Node, src: &'a [u8]) -> Option<&'a str> {
    if node.kind() != "command" {
        return None;
    }
    node.child_by_field_name("name").or_else(|| node.child(0)).map(|n| node_text(n, src))
}

fn is_mlr_command(node: Node, src: &[u8]) -> bool {
    command_name(node, src) == Some("mlr")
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

/// The fragments of the `+\`-split chain that starts at `children[i]`.
///
/// Args:
///     children: Sibling nodes; `children[i]` is a `command`.
///     i: Index of the chain's first fragment.
///     src: The source the nodes were parsed from.
///
/// Returns:
///     `children[i..=j]`, where `children[j]` is the last fragment.
fn stitch<'c, 't>(children: &'c [Node<'t>], i: usize, src: &[u8]) -> &'c [Node<'t>] {
    let mut j = i;
    while is_continuation_fragment(children[j], src)
        && children.get(j + 1).is_some_and(|n| n.kind() == "command")
    {
        j += 1;
    }
    &children[i..=j]
}

/// Argument tokens of a `+\`-split chain.
///
/// Args:
///     frags: The fragments of the chain, in source order.
///     src: The source the nodes were parsed from.
///
/// Returns:
///     The children of the first fragment minus its command name, then every
///     child (verb name included) of each continuation fragment. None if a
///     fragment spans two statements (`has_bare_newline_gap`).
fn collect_args<'a>(frags: &[Node], src: &'a [u8]) -> Option<Vec<Tok<'a>>> {
    if frags.iter().any(|f| has_bare_newline_gap(*f, src)) {
        return None;
    }
    let mut args = Vec::new();
    for (fi, frag) in frags.iter().enumerate() {
        let mut cursor = frag.walk();
        for (ci, child) in frag.children(&mut cursor).enumerate() {
            if fi == 0 && ci == 0 {
                continue; // skip the command_name of the first fragment
            }
            // A continuation fragment's head is its verb, wrapped in a
            // `command_name` node; unwrap it to a bareword so the walk sees a verb.
            let kind = if child.kind() == "command_name" { "word" } else { child.kind() };
            args.push(Tok::classify(kind, node_text(child, src)));
        }
    }
    Some(args)
}

/// Find where a byte sits on its line.
///
/// Args:
///     src: The source text.
///     start: The byte offset in `src`, at a character boundary.
///
/// Returns:
///     The number of characters before `start` on its line (a tab counts as
///     one), and the leading whitespace of the line.
fn place(src: &[u8], start: usize) -> Place<'_> {
    let line_start = src[..start].iter().rposition(|&b| b == b'\n').map_or(0, |p| p + 1);
    let before = std::str::from_utf8(&src[line_start..start]).unwrap();
    let indent = &before[..before.len() - before.trim_start_matches([' ', '\t']).len()];
    Place { col: before.chars().count(), indent }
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
    let name = command_name(cmd, src)?;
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
    let file = decompressor_gz_operand(decomp, src)?;

    let args = collect_args(&[mlr], src)?;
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
    let text = render_guarded(&chain, "mlr", &original, &removed, place(src, decomp.start_byte()), t)?;

    Some((Edit { start: decomp.start_byte(), end: mlr.end_byte(), text }, mlr.id()))
}

/// The edit that renders an `mlr` chain.
///
/// Args:
///     frags: The fragments of the chain, `mlr` first.
///     src: The source the nodes were parsed from.
///     t: The mlr table.
///
/// Returns:
///     The edit, or None to leave the chain as it is.
fn mlr_chain_edit(frags: &[Node], src: &[u8], t: &Table) -> Option<Edit> {
    let args = collect_args(frags, src)?;
    let mut chain = parse_chain(&args, t)?;
    let mut removed = eliminate_dead_verbs(&mut chain);
    removed.extend(eliminate_dead_reorder(&mut chain));
    let start = frags[0].start_byte();
    let text = render_guarded(&chain, "mlr", &args, &removed, place(src, start), t)?;
    Some(Edit { start, end: frags.last().unwrap().end_byte(), text })
}

/// The edit that renders a call that continues the chain of an mlr wrapper
/// (`w then cut -f x`). Only separators and line breaks change: a `--from` move
/// and a flag fold need the flags of the wrapper, and some dead verbs (`reorder`)
/// need its verbs. The call shows neither.
///
/// Args:
///     frags: The fragments of the call, the wrapper name first.
///     src: The source the nodes were parsed from.
///     t: The mlr table.
///
/// Returns:
///     The edit, or None to leave the call as it is. None if the call does not
///     start with a separator or gives global flags.
fn wrapper_call_edit(frags: &[Node], src: &[u8], t: &Table) -> Option<Edit> {
    let args = collect_args(frags, src)?;
    let (sep, rest) = args.split_first()?;
    if !sep.is_sep() {
        return None;
    }
    let mut chain = parse_chain(rest, t)?;
    if !chain.globals.is_empty() {
        return None;
    }
    // Make the files verb arguments: render moves only trailing files to `--from`.
    let files = std::mem::take(&mut chain.trailing);
    chain.verbs.last_mut().unwrap().args.extend(files);
    let head = format!("{} +", command_name(frags[0], src)?);
    let start = frags[0].start_byte();
    let text = render_guarded(&chain, &head, rest, &[], place(src, start), t)?;
    Some(Edit { start, end: frags.last().unwrap().end_byte(), text })
}

/// Whether a function body runs one mlr chain whose trailing files are exactly
/// `"$@"`, and reads no other parameter: every other argument is a literal.
///
/// Args:
///     body: The body of a `function_definition`.
///     src: The source `body` was parsed from.
///     t: The mlr table.
///
/// Returns:
///     True if `body` is such a chain.
fn is_mlr_chain_prefix(body: Node, src: &[u8], t: &Table) -> bool {
    if body.kind() != "compound_statement" {
        return false;
    }
    let statements: Vec<Node> = {
        let mut cursor = body.walk();
        body.named_children(&mut cursor).collect()
    };
    if !statements.first().is_some_and(|s| is_mlr_command(*s, src)) {
        return false;
    }
    let frags = stitch(&statements, 0, src);
    if frags.len() != statements.len() {
        return false; // a second statement or a comment
    }
    let Some(args) = collect_args(frags, src) else {
        return false;
    };
    let Some((_, before_last)) = args.split_last() else {
        return false;
    };
    if before_last.iter().any(Tok::may_expand) {
        return false;
    }
    parse_chain(&args, t).is_some_and(|chain| matches!(chain.trailing.as_slice(), [only] if only.text == "\"$@\""))
}

/// The mlr wrappers defined in a tree: functions whose body is one mlr chain
/// that ends with `"$@"` and reads no other parameter. A name defined more than
/// once is left out.
///
/// Args:
///     root: The tree's root node.
///     src: The source the tree was parsed from.
///     t: The mlr table.
///
/// Returns:
///     Wrapper name → end byte of its definition.
fn mlr_wrappers<'a>(root: Node, src: &'a [u8], t: &Table) -> HashMap<&'a str, usize> {
    let defs: Vec<Node> = descendants(root).into_iter().filter(|n| n.kind() == "function_definition").collect();
    let names = |def: Node| -> Vec<&'a str> {
        let mut cursor = def.walk();
        def.children_by_field_name("name", &mut cursor).map(|n| node_text(n, src)).collect()
    };
    let mut n_defs: HashMap<&str, usize> = HashMap::new();
    for def in &defs {
        for name in names(*def) {
            *n_defs.entry(name).or_default() += 1;
        }
    }
    defs.into_iter()
        .filter(|def| def.child_by_field_name("body").is_some_and(|body| is_mlr_chain_prefix(body, src, t)))
        .flat_map(|def| names(def).into_iter().map(move |name| (name, def.end_byte())))
        .filter(|(name, _)| n_defs[name] == 1)
        .collect()
}

/// Walk `node`'s children, collecting edits for every mlr chain and wrapper call
/// found (recursing into other subtrees to catch chains nested in `$(...)`,
/// functions, etc.).
///
/// Args:
///     node: Any node.
///     src: The source `node` was parsed from.
///     t: The mlr table.
///     wrappers: Wrapper name → end byte of its definition. Calls that start
///         before that byte are not formatted.
///     edits: Receives the edits.
fn visit(node: Node, src: &[u8], t: &Table, wrappers: &HashMap<&str, usize>, edits: &mut Vec<Edit>) {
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
        let frags = stitch(&children, i, src);
        let is_wrapper_call = command_name(c, src)
            .and_then(|name| wrappers.get(name))
            .is_some_and(|&def_end| c.start_byte() >= def_end);
        let consumed = if Some(c.id()) == skip_mlr {
            &children[i..=i]
        } else if is_mlr_command(c, src) {
            edits.extend(mlr_chain_edit(frags, src, t));
            frags
        } else if let Some(edit) = is_wrapper_call.then(|| wrapper_call_edit(frags, src, t)).flatten() {
            edits.push(edit);
            frags
        } else {
            &children[i..=i]
        };
        for n in consumed {
            visit(*n, src, t, wrappers, edits);
        }
        i += consumed.len();
    }
}

/// Rewrite every mlr chain that is safe to format, in one pass.
///
/// If a chain is nested in another chain (`mlr … -f <(mlr …)`), only the outer
/// chain changes. A second pass can change the nested chain. An edit that
/// changes nothing is dropped, so that it does not block a nested edit.
///
/// Args:
///     src: The zsh source.
///     t: The mlr table.
///
/// Returns:
///     The source with the rewritten chains, and whether `src` has a chain
///     nested in another chain.
pub fn format_pass(src: &str, t: &Table) -> (String, bool) {
    let tree = parser().parse(src, None).unwrap();
    let root = tree.root_node();
    let wrappers = mlr_wrappers(root, src.as_bytes(), t);
    let mut edits = Vec::new();
    visit(root, src.as_bytes(), t, &wrappers, &mut edits);
    edits.sort_by_key(|e| (e.start, std::cmp::Reverse(e.end)));
    // Edits are nested or disjoint, so an edit nests in another one if it
    // starts before the previous edit ends.
    let has_nested = edits.windows(2).any(|w| w[1].start < w[0].end);
    edits.retain(|e| src[e.start..e.end] != e.text);
    let mut outermost: Vec<Edit> = Vec::new();
    for e in edits {
        if outermost.last().is_none_or(|prev| e.start >= prev.end) {
            outermost.push(e);
        }
    }
    let mut out = src.to_string();
    for e in outermost.into_iter().rev() {
        out.replace_range(e.start..e.end, &e.text);
    }
    (out, has_nested)
}

/// The maximum number of formatting passes. Each level of nested chains needs
/// about one pass.
const MAX_PASSES: usize = 8;

/// Format `src`. Repeat `format_pass` until the text stops changing. Only a pass
/// whose input has nested chains can be followed by a pass that changes the
/// text; without nesting, a second pass must be a no-op.
///
/// Args:
///     src: The zsh source.
///     t: The mlr table.
///
/// Returns:
///     The formatted source. None if a pass changes the text that it must not
///     change, or the text still changes after `MAX_PASSES` passes. This is a
///     bug guard.
pub fn format_source(src: &str, t: &Table) -> Option<String> {
    let mut text = src.to_string();
    let mut may_change = true;
    for _ in 0..MAX_PASSES {
        let (next, has_nested) = format_pass(&text, t);
        if next == text {
            return Some(text);
        }
        if !may_change {
            return None;
        }
        may_change = has_nested;
        text = next;
    }
    None
}
