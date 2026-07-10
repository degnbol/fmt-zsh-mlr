// Compile the vendored tree-sitter-zsh grammar (georgeharker fork, revision in
// grammar/REVISION — the same parser nvim runs). install.sh fetches the generated
// C into grammar/; it is gitignored (parser.c is ~34 MB).
use std::path::Path;

fn main() {
    let grammar = Path::new("grammar");
    if !grammar.join("parser.c").exists() {
        panic!(
            "grammar/parser.c missing — run ./install.sh (or grammar/fetch.sh) \
             to vendor the tree-sitter-zsh source before building"
        );
    }
    cc::Build::new()
        .include(grammar)
        .file(grammar.join("parser.c"))
        .file(grammar.join("scanner.c"))
        .warnings(false)
        .compile("tree-sitter-zsh");
    println!("cargo:rerun-if-changed=grammar/parser.c");
    println!("cargo:rerun-if-changed=grammar/scanner.c");
}
