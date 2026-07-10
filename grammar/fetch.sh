#!/usr/bin/env zsh
# Vendor the tree-sitter-zsh generated C source (georgeharker fork) at the pinned
# revision. The generated parser.c is ~34 MB, so it is gitignored and fetched here
# rather than committed. Pin matches nvim's compiled parser
# (~/.local/share/nvim/site/parser-info/zsh.revision) so editor and formatter agree.
set -euo pipefail
cd ${0:A:h}

REV=$(head -1 REVISION)
base=https://raw.githubusercontent.com/georgeharker/tree-sitter-zsh/$REV/src
mkdir -p tree_sitter
for f in parser.c scanner.c node-types.json tree_sitter/alloc.h tree_sitter/array.h tree_sitter/parser.h; do
    curl -fsSL "$base/$f" -o "$f"
done
