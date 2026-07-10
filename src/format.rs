//! Locate `mlr` invocations in zsh source, stitch `+\`-split chains, and splice
//! canonical renderings back in — leaving everything else byte-for-byte.

use crate::chain::{parse_chain, Tok};
use crate::render::render_guarded;
use crate::table::Table;
use tree_sitter::{Node, Parser};

extern "C" {
    fn tree_sitter_zsh() -> tree_sitter::Language;
}

fn parser() -> Parser {
    let mut p = Parser::new();
    p.set_language(&unsafe { tree_sitter_zsh() }).unwrap();
    p
}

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

/// Walk `node`'s children, collecting edits for every mlr chain found (recursing
/// into non-mlr subtrees to catch chains nested in `$(...)`, functions, etc.).
fn visit(node: Node, src: &[u8], t: &Table, edits: &mut Vec<Edit>) {
    let children: Vec<Node> = {
        let mut cursor = node.walk();
        node.children(&mut cursor).collect()
    };
    let mut i = 0;
    while i < children.len() {
        let c = children[i];
        if is_mlr_command(c, src) {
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
            if let Some(chain) = parse_chain(&args, t) {
                if let Some(text) = render_guarded(&chain, &args, indent_col(src, start), t) {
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
