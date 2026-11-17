//! The zsh parser, and detection of statements that tree-sitter-zsh joins across a
//! newline without an `ERROR` node: `a | b | c⏎x y > o` puts `x y` into the
//! arguments of `c`, and `a | b | c | d > o⏎x | y > p` puts `x` into the
//! destinations of `> o`.

use tree_sitter::{Node, Parser};

extern "C" {
    fn tree_sitter_zsh() -> tree_sitter::Language;
}

/// A parser for zsh source.
pub fn parser() -> Parser {
    let mut p = Parser::new();
    p.set_language(&unsafe { tree_sitter_zsh() }).unwrap();
    p
}

/// Whether `gap` holds a newline not directly preceded by `\`. zsh does not treat
/// `\` + `\r\n` as a line continuation (the `\` escapes the `\r`).
///
/// Args:
///     gap: Source bytes.
fn has_bare_newline(gap: &[u8]) -> bool {
    gap.iter().enumerate().any(|(i, &b)| b == b'\n' && !gap[..i].ends_with(b"\\"))
}

/// Non-extra children of `node` that are separated from the previous non-extra
/// child by a bare newline. Gaps are measured between all adjacent children,
/// extras (comments) included, so a comment's own text, e.g. a trailing `\`,
/// never escapes the newline that ends it. A comment between two statements gives
/// one entry, not two.
///
/// Args:
///     node: Any node.
///     src: The source `node` was parsed from.
///
/// Returns:
///     The child after each such gap, in source order.
fn children_after_bare_newline<'t>(node: Node<'t>, src: &[u8]) -> Vec<Node<'t>> {
    let mut after = Vec::new();
    let mut prev: Option<Node> = None;
    let mut seen_non_extra = false;
    let mut crossed = false;
    let mut cursor = node.walk();
    for child in node.children(&mut cursor) {
        crossed |= prev.is_some_and(|p| has_bare_newline(&src[p.end_byte()..child.start_byte()]));
        if !child.is_extra() {
            if crossed && seen_non_extra {
                after.push(child);
            }
            seen_non_extra = true;
            crossed = false;
        }
        prev = Some(child);
    }
    after
}

/// Whether two adjacent non-extra children of `node` are separated by a newline
/// that is not escaped. Such a node spans two statements.
///
/// Args:
///     node: Any node.
///     src: The source `node` was parsed from.
pub fn has_bare_newline_gap(node: Node, src: &[u8]) -> bool {
    !children_after_bare_newline(node, src).is_empty()
}

/// A statement that the parser joined to an earlier statement.
#[derive(Debug, PartialEq)]
pub struct Misparse {
    /// 1-based row of the joined statement.
    pub row: usize,
    /// 1-based row of the statement it was joined to.
    pub host_row: usize,
}

/// Statements in `src` that tree-sitter-zsh joins to an earlier statement across a
/// newline.
///
/// Args:
///     src: zsh source.
///
/// Returns:
///     One entry per joined statement, in source order. Empty if the tree has
///     errors, where bare-newline gaps come from error recovery instead.
pub fn misparses(src: &str) -> Vec<Misparse> {
    let tree = parser().parse(src, None).unwrap();
    let root = tree.root_node();
    if root.has_error() {
        return Vec::new();
    }
    let mut misparses = Vec::new();
    for node in descendants(root) {
        if matches!(node.kind(), "command" | "file_redirect") {
            misparses.extend(children_after_bare_newline(node, src.as_bytes()).iter().map(|c| Misparse {
                row: c.start_position().row + 1,
                host_row: node.start_position().row + 1,
            }));
        }
    }
    misparses.sort_by_key(|m| m.row);
    misparses
}

/// All nodes in the subtree of `root`, `root` included, in no set order.
pub fn descendants<'t>(root: Node<'t>) -> Vec<Node<'t>> {
    let mut nodes = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        let mut cursor = node.walk();
        stack.extend(node.children(&mut cursor));
        nodes.push(node);
    }
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bare_newline() {
        assert!(has_bare_newline(b" \n "));
        assert!(has_bare_newline(b"\\\n\n"));
        assert!(has_bare_newline(b" \\\r\n "));
        assert!(!has_bare_newline(b" \\\n    "));
        assert!(!has_bare_newline(b"  "));
    }

    #[test]
    fn misparses_by_host() {
        let bare = "a | b | c\nx y > o\n";
        assert_eq!(misparses(bare), vec![Misparse { row: 2, host_row: 1 }]);
        let redirected = "f\na | b | c | d > o\n\n# note\nx | y > p\n";
        assert_eq!(misparses(redirected), vec![Misparse { row: 5, host_row: 2 }]);
        // only gaps between children count, not newlines inside an argument
        let multiline_arg = "a | b | c \"1\n2\"\nx y > o\n";
        assert_eq!(misparses(multiline_arg), vec![Misparse { row: 3, host_row: 1 }]);
    }

    #[test]
    fn no_misparse() {
        for src in [
            "a | b\nx y > o\n",
            "a | b | c > o\nx | y > p\n",
            "a | b | c;\nx y > o\n",
            "mlr -t cat +\\\n    head -n 1\n",
            "echo > \"a\nb\" c\n",
            "echo > f # comment\nnext\n",
            "cat <<EOF\nx\nEOF\n",
        ] {
            assert_eq!(misparses(src), vec![], "\n--- src ---\n{src}");
        }
    }
}
