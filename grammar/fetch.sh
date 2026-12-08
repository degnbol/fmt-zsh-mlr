#!/usr/bin/env zsh
# Vendor the tree-sitter-zsh generated C source (georgeharker fork) at the
# revision pinned in REVISION. The generated parser.c is ~34 MB, so it is
# gitignored and fetched here rather than committed.
# Idempotent: re-running is a no-op until REVISION changes.
set -euo pipefail
cd ${0:A:h}

rev=$(<REVISION)

stamp=.revision
[[ -f $stamp && -f parser.c && $(head -1 $stamp) == $rev ]] && exit 0

base=https://raw.githubusercontent.com/georgeharker/tree-sitter-zsh/$rev/src
mkdir -p tree_sitter
for f in parser.c scanner.c node-types.json tree_sitter/alloc.h tree_sitter/array.h tree_sitter/parser.h; do
    curl -fsSL "$base/$f" -o "$f"
done
print $rev > $stamp
