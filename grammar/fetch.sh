#!/usr/bin/env zsh
# Vendor the tree-sitter-zsh generated C source (georgeharker fork) at whatever
# revision nvim's compiled parser is built from, so editor and formatter agree by
# construction rather than by a hand-maintained pin. The generated parser.c is
# ~34 MB, so it is gitignored and fetched here rather than committed.
# Idempotent: re-running is a no-op until nvim's parser moves.
set -euo pipefail
cd ${0:A:h}

info=${XDG_DATA_HOME:-$HOME/.local/share}/nvim/site/parser-info/zsh.revision
if [[ ! -f $info ]]; then
    print -u2 "fetch.sh: no nvim zsh parser at $info — install it (:TSInstall zsh) first"
    exit 1
fi
rev=$(head -1 $info)

stamp=.revision
[[ -f $stamp && -f parser.c && $(head -1 $stamp) == $rev ]] && exit 0

base=https://raw.githubusercontent.com/georgeharker/tree-sitter-zsh/$rev/src
mkdir -p tree_sitter
for f in parser.c scanner.c node-types.json tree_sitter/alloc.h tree_sitter/array.h tree_sitter/parser.h; do
    curl -fsSL "$base/$f" -o "$f"
done
print $rev > $stamp
