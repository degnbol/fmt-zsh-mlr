//! Computation-preserving formatter for `mlr` invocations in zsh source.
//!
//!   fmt-zsh-mlr [FILE]      format FILE (or stdin) to stdout
//!   fmt-zsh-mlr -i FILE...  format files in place
//!
//! Only mlr chains change (flag spelling, `then`→`+`, `+ \` reflow, trailing file
//! → `--from`, dead `cat` elimination); every other byte is preserved.
//! Unformattable chains are left as-is.

mod chain;
mod eliminate;
mod format;
mod parse;
mod render;
mod table;

use std::io::{Read, Write};
use std::process::ExitCode;

use format::format_source;
use parse::misparses;
use table::Table;

fn read_stdin() -> std::io::Result<String> {
    let mut s = String::new();
    std::io::stdin().read_to_string(&mut s)?;
    Ok(s)
}

fn format_or_report(src: &str, name: &str, t: &Table) -> Option<String> {
    for m in misparses(src) {
        eprintln!(
            "fmt-zsh-mlr: {name}:{}: parsed as part of row {} (tree-sitter-zsh bug); \
             mlr chains there may be left unformatted",
            m.row, m.host_row
        );
    }
    match format_source(src, t) {
        Some(out) => Some(out),
        None => {
            eprintln!("fmt-zsh-mlr: {name}: formatting does not reach a fixed point, left unchanged (please report)");
            None
        }
    }
}

fn run() -> std::io::Result<bool> {
    let t = Table::load();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let in_place = matches!(args.first().map(String::as_str), Some("-i") | Some("--in-place"));
    let files = if in_place { &args[1..] } else { &args[..] };

    let mut ok = true;
    if in_place {
        for path in files {
            let src = std::fs::read_to_string(path)?;
            if let Some(out) = format_or_report(&src, path, &t) {
                if out != src {
                    std::fs::write(path, out)?;
                }
            } else {
                ok = false;
            }
        }
    } else {
        let (src, name) = match files.first() {
            Some(p) if p != "-" => (std::fs::read_to_string(p)?, p.clone()),
            _ => (read_stdin()?, "<stdin>".to_string()),
        };
        match format_or_report(&src, &name, &t) {
            Some(out) => std::io::stdout().write_all(out.as_bytes())?,
            None => {
                std::io::stdout().write_all(src.as_bytes())?;
                ok = false;
            }
        }
    }
    Ok(ok)
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("fmt-zsh-mlr: {e}");
            ExitCode::FAILURE
        }
    }
}
