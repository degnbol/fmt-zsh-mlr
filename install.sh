#!/usr/bin/env zsh
# REQ: cargo
# Builds the fmt-zsh-mlr formatter and links it onto PATH. The mlr arity/alias
# table (mlr-table.json) is tracked and embedded at compile time; regenerate it
# with ./mlr-table.json.py after an mlr version bump (test.sh gates that).
set -euo pipefail
cd ${0:A:h}

# Vendor the tree-sitter-zsh C source (gitignored, ~34 MB); no-op when already
# at nvim's parser revision.
./grammar/fetch.sh

cargo build --release

# Symlink (not copy) so a rebuild is picked up automatically. target/ is gitignored.
bin=~/.local/bin/fmt-zsh-mlr
if [[ -L $bin ]]; then rm $bin; fi
ln -s "$PWD/target/release/fmt-zsh-mlr" $bin
