# fmt-zsh-mlr

Computation-preserving formatter for [Miller](https://miller.readthedocs.io)
(`mlr`) invocations in zsh source.

```zsh
fmt-zsh-mlr [FILE]       # format FILE (or stdin) to stdout
fmt-zsh-mlr -i FILE...   # format files in place
```

Only mlr chains change (flag spelling, `then` → `+`, `+ \` reflow, trailing file
→ `--from`, dead `cat` elimination). Every other byte is preserved.
Unformattable chains are left as-is.

## Install

Needs cargo, curl and a C compiler.

```zsh
./install.sh   # fetch the grammar (grammar/fetch.sh), then cargo install
```

The zsh parser is the [georgeharker fork of
tree-sitter-zsh](https://github.com/georgeharker/tree-sitter-zsh) at the commit
pinned in `grammar/REVISION`.

## Development

`mlr-table.json` holds mlr's flag arities and aliases. It is tracked and embedded
at compile time. Regenerate it with `./mlr-table.json.py` after an mlr version
bump. `./test.sh` checks that it is current. Dependencies of both scripts:

- `mlr` and `python3` on PATH.
- [completion_zsh_miller](https://github.com/degnbol/completion_zsh_miller): the
  generator reads its `data/` dir from `$MLR_COMPLETION_DATA`, default
  `${XDG_CONFIG_HOME:-~/.config}/miller/completion/data`.
