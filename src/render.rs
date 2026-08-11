//! Emit a canonical, computation-preserving rendering of a parsed chain, and the
//! token-multiset guard that must pass before the rendering is written back.

use crate::chain::{Chain, Tok};
use crate::table::Table;

const MAX_WIDTH: usize = 80;

/// A chain rendered to text, plus the flat multiset of argument tokens it emits
/// (used by the guard). None if a per-command safety check fails → leave untouched.
pub struct Rendered {
    pub text: String,
    tokens: Vec<String>,
}

/// Long → canonical global-flag spelling (`--csv` → `-c`); identity otherwise.
/// Applied only to global flags — the rename map holds global format flags only.
fn canon_global(text: &str, t: &Table) -> String {
    t.rename.get(text).cloned().unwrap_or_else(|| text.to_string())
}

/// Fold flag sequences into their single-flag equivalent (`--hi --ho` → `-N`).
fn apply_combine(flags: &mut Vec<String>, t: &Table) {
    for (short, seq) in &t.combine {
        if seq.iter().all(|s| flags.contains(s)) {
            for s in seq {
                let at = flags.iter().position(|f| f == s).unwrap();
                flags.remove(at);
            }
            flags.push(short.clone());
        }
    }
}

/// Render a chain. `base_col` is the on-screen column of `mlr` (its indentation),
/// used both for the width gate and for the hang indent of continuation lines.
pub fn render(chain: &Chain, base_col: usize, t: &Table) -> Rendered {
    let mut globals: Vec<String> = chain.globals.iter().map(|tk| canon_global(tk.text, t)).collect();
    apply_combine(&mut globals, t);

    // Move a single bare-literal trailing file into --from. The parse walk has
    // already consumed each verb's positional operands, so anything left in
    // `trailing` is an input file; guard only on it being a single bare literal
    // with no --from already present (avoid emitting a second one).
    let mut trailing: Vec<String> = chain.trailing.iter().map(|tk| tk.text.to_string()).collect();
    let has_from = globals.iter().any(|g| g == "--from");
    if let [only] = chain.trailing.as_slice() {
        if only.is_literal_file() && !has_from {
            globals.push("--from".into());
            globals.push(only.text.into());
            trailing.clear();
        }
    }

    // Per-verb line content: verb name + its args (verbatim; rename is global-only).
    let mut segments: Vec<String> = chain
        .verbs
        .iter()
        .map(|v| {
            let mut parts = vec![v.name.text.to_string()];
            parts.extend(v.args.iter().map(|a| a.text.to_string()));
            parts.join(" ")
        })
        .collect();
    if !trailing.is_empty() {
        let last = segments.last_mut().unwrap();
        last.push(' ');
        last.push_str(&trailing.join(" "));
    }

    let head = if globals.is_empty() {
        "mlr".to_string()
    } else {
        format!("mlr {}", globals.join(" "))
    };

    let oneline = format!("{} {}", head, segments.join(" + "));
    let text = if base_col + oneline.chars().count() <= MAX_WIDTH {
        oneline
    } else {
        let cont = " ".repeat(base_col + 4);
        let tail = |k: usize| if k + 1 < segments.len() { " + \\" } else { "" };
        // A global flag carrying a value (`--from PATH`, `--ofmt FMT`, `--ifs …`)
        // earns the head its own line — that value is what makes the head long and
        // worth reading apart from the verbs. A head of only bare toggles (`-t`,
        // `--hi`) rides with the first verb instead: splitting `mlr -t` onto its own
        // line is pointless churn. A single-verb chain of that shape therefore stays a
        // one-liner — an inherent overflow we leave alone rather than break at a seam
        // that saves nothing.
        let head_carries_value = globals.iter().any(|g| match g.split_once('=') {
            Some(_) => g.starts_with("--"),                 // --name=value, inline value
            None => t.global_consumes(g) == Some(true),     // --name <value>, flag only
        });
        let mut lines = Vec::new();
        let first_cont = if head_carries_value {
            lines.push(format!("{head} \\"));
            0
        } else {
            lines.push(format!("{head} {}{}", segments[0], tail(0)));
            1
        };
        for k in first_cont..segments.len() {
            lines.push(format!("{cont}{}{}", segments[k], tail(k)));
        }
        lines.join("\n")
    };

    // Flat emitted-token multiset for the guard: globals, then each verb's tokens
    // with `+` separators between verbs, then any trailing files.
    let mut tokens = globals;
    for (k, v) in chain.verbs.iter().enumerate() {
        if k > 0 {
            tokens.push("+".into());
        }
        tokens.push(v.name.text.into());
        tokens.extend(v.args.iter().map(|a| a.text.to_string()));
    }
    tokens.extend(trailing);

    Rendered { text, tokens }
}

/// Normalize one argument token to a representation-independent form, so that our
/// intentional rewrites (`then`↔`+`, long↔short, `--hi --ho`↔`-N`, trailing↔`--from`)
/// don't register as changes. Returns 0+ canonical tokens.
fn normalize(tok: &str, t: &Table) -> Vec<String> {
    if tok == "then" || tok == "+" {
        return vec!["+".into()]; // separators unify
    }
    if tok == "--from" {
        return vec![]; // positional-file ↔ --from is a safe equivalence
    }
    let canon = t.rename.get(tok).map(String::as_str).unwrap_or(tok);
    if let Some(seq) = t.combine.get(canon) {
        return seq.clone(); // -N → --hi --ho
    }
    vec![canon.to_string()]
}

fn normalized_bag(tokens: impl IntoIterator<Item = String>, t: &Table) -> Vec<String> {
    let mut bag: Vec<String> = tokens.into_iter().flat_map(|tk| normalize(&tk, t)).collect();
    bag.sort();
    bag
}

/// Render a chain and verify the guard: the multiset of resolved argument tokens
/// is preserved modulo the known alias map, once the tokens a rewrite pass
/// declared it `removed` are credited to the after bag. On mismatch, return None
/// (refuse).
pub fn render_guarded(
    chain: &Chain,
    original: &[Tok],
    removed: &[String],
    base_col: usize,
    t: &Table,
) -> Option<String> {
    let rendered = render(chain, base_col, t);
    let before = normalized_bag(original.iter().map(|tk| tk.text.to_string()), t);
    let after = normalized_bag(rendered.tokens.iter().cloned().chain(removed.iter().cloned()), t);
    (before == after).then_some(rendered.text)
}
