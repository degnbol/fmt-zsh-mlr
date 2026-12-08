#!/usr/bin/env zsh
# REQ: cargo
# Builds the fmt-zsh-mlr formatter and installs it onto PATH. The mlr arity/alias
# table (mlr-table.json) is tracked and embedded at compile time; regenerate it
# with ./mlr-table.json.py after an mlr version bump (test.sh gates that).
set -euo pipefail
cd ${0:A:h}

# Vendor the tree-sitter-zsh C source (gitignored, ~34 MB); no-op when already
# at the pinned grammar/REVISION.
./grammar/fetch.sh

# Install a copy, not a symlink into target/, because target/ can be deleted.
# Rerun after a source change.
cargo install --locked --path .
