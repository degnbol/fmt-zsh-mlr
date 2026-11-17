//! The mlr-chain model and the left-to-right consumes-arg walk.
//!
//! `parse_chain` turns a flat list of argument tokens (already quote-resolved by
//! tree-sitter) into globals / verbs / trailing-files, refusing (returning None,
//! i.e. leave the command byte-for-byte unchanged) on any unknown flag, unknown
//! verb, non-chain mode, or structural ambiguity. It never guesses an arity.

use crate::table::Table;

#[derive(Clone, Copy, PartialEq)]
pub enum TokKind {
    /// A bareword (tree-sitter `word`): a flag, a separator, a verb, or a literal value/file.
    Word,
    /// A `--flag=...` where the value is quoted (tree-sitter `concatenation`): self-contained.
    FlagConcat,
    /// A quoted string the shell does not expand (`'…'`, `$'…'`), e.g. a DSL body.
    Literal,
    /// Anything else — `"…"`, glob, `$var`, `$(...)`: an opaque value.
    Opaque,
}

#[derive(Clone, Copy)]
pub struct Tok<'a> {
    pub text: &'a str,
    pub kind: TokKind,
}

impl<'a> Tok<'a> {
    pub fn classify(node_kind: &str, text: &'a str) -> Tok<'a> {
        let kind = match node_kind {
            "word" => TokKind::Word,
            "concatenation" if text.starts_with('-') => TokKind::FlagConcat,
            "raw_string" | "ansi_c_string" => TokKind::Literal,
            _ => TokKind::Opaque,
        };
        Tok { text, kind }
    }

    /// A flag: a bareword `-x`/`--long` (not a lone `-`, which means stdin), or a
    /// self-contained `--long=quoted` concatenation.
    pub fn is_flag(&self) -> bool {
        matches!(self.kind, TokKind::FlagConcat)
            || (matches!(self.kind, TokKind::Word) && self.text.starts_with('-') && self.text != "-")
    }

    /// A chain separator: an unquoted `then` or `+`.
    pub fn is_sep(&self) -> bool {
        matches!(self.kind, TokKind::Word) && (self.text == "then" || self.text == "+")
    }

    /// Whether the shell may turn this token into several words, a flag, or no
    /// word: anything but a bareword or a non-expanding quoted string (`"$@"`,
    /// `$=x`, `{-a,-b}`, a glob that can match a file named `-n`). Conservative:
    /// `"text"` or a `--flag=value` concatenation also counts.
    pub fn may_expand(&self) -> bool {
        !matches!(self.kind, TokKind::Word | TokKind::Literal)
    }

    /// A single bare literal filename — the only shape safely movable to `--from`.
    /// A `word` node is already literal (globs/vars/subs get their own node kinds);
    /// the metachar check is belt-and-braces per the `--from` guard.
    pub fn is_literal_file(&self) -> bool {
        matches!(self.kind, TokKind::Word)
            && !self.text.starts_with('-')
            && !self.text.chars().any(|c| "*?[]{}$()".contains(c))
    }
}

pub struct Verb<'a> {
    pub name: Tok<'a>,
    pub args: Vec<Tok<'a>>,
}

/// A global flag and the value token it consumes, if any.
#[derive(Clone, Copy)]
pub struct Global<'a> {
    pub flag: Tok<'a>,
    pub value: Option<Tok<'a>>,
}

pub struct Chain<'a> {
    pub globals: Vec<Global<'a>>,
    pub verbs: Vec<Verb<'a>>,
    pub trailing: Vec<Tok<'a>>,
}

/// Consumes-arg bit for a flag token in a given context, or None if the flag is
/// unknown (→ refuse). A `--long=value` / `--long='value'` is self-contained (0).
fn flag_consumes(t: &Table, verb: Option<&str>, a: &Tok) -> Option<bool> {
    let known_zero = |name: &str| -> Option<bool> {
        let known = match verb {
            Some(v) => t.verb_consumes(v, name).is_some(),
            None => t.global_consumes(name).is_some(),
        };
        known.then_some(false)
    };
    match a.kind {
        TokKind::FlagConcat => known_zero(a.text.split('=').next().unwrap()),
        TokKind::Word if a.text.starts_with("--") && a.text.contains('=') => {
            known_zero(&a.text[..a.text.find('=').unwrap()])
        }
        // A short flag never takes `=`-form (mlr rejects `-f=x`); such a token is
        // looked up verbatim, missed, and refused — intentionally, not by oversight.
        TokKind::Word => match verb {
            Some(v) => t.verb_consumes(v, a.text),
            None => t.global_consumes(a.text),
        },
        TokKind::Literal | TokKind::Opaque => None,
    }
}

/// A verb token must be a bareword, a known verb, and not a non-chain mode.
fn accept_verb<'a>(t: &Table, a: &Tok<'a>) -> Option<Tok<'a>> {
    if matches!(a.kind, TokKind::Word) && !t.is_non_chain_mode(a.text) && t.is_verb(a.text) {
        Some(*a)
    } else {
        None
    }
}

/// Parse a flat token list into a chain, or None to leave the command untouched.
pub fn parse_chain<'a>(args: &[Tok<'a>], t: &Table) -> Option<Chain<'a>> {
    let mut i = 0;
    let mut globals = Vec::new();

    // Global context: skip global flags (and their values) up to the first verb.
    let first_verb = loop {
        let a = args.get(i)?; // no verb at all → leave untouched
        if a.is_sep() {
            return None; // separator before any verb → malformed
        }
        if a.is_flag() {
            let bare = a.text.split('=').next().unwrap();
            if t.is_non_chain_mode(bare) {
                return None; // --version / --usage etc.
            }
            let consumes = flag_consumes(t, None, a)?;
            i += 1;
            let value = if consumes {
                let v = *args.get(i)?;
                i += 1;
                Some(v)
            } else {
                None
            };
            globals.push(Global { flag: *a, value });
        } else {
            let verb = accept_verb(t, a)?;
            i += 1;
            break verb;
        }
    };

    // Verb context: separators, verb flags (+values), and loose positionals
    // (put/filter DSL, grep pattern, trailing files). `run` tracks the current
    // tail of consecutive loose positionals — the trailing file group is the
    // end-run on the last verb; positionals interrupted by a flag are not files.
    let mut verbs = vec![Verb { name: first_verb, args: Vec::new() }];
    let mut run: usize = 0;
    while let Some(a) = args.get(i) {
        if a.is_sep() {
            i += 1;
            let verb = accept_verb(t, args.get(i)?)?;
            verbs.push(Verb { name: verb, args: Vec::new() });
            i += 1;
            run = 0;
        } else if a.is_flag() {
            let verb = verbs.last().unwrap().name.text;
            let consumes = flag_consumes(t, Some(verb), a)?;
            verbs.last_mut().unwrap().args.push(*a);
            i += 1;
            if consumes {
                verbs.last_mut().unwrap().args.push(*args.get(i)?);
                i += 1;
            }
            run = 0;
        } else {
            verbs.last_mut().unwrap().args.push(*a);
            i += 1;
            run += 1;
        }
    }

    // The trailing file group is the last verb's tail loose-positional run minus
    // the operands the verb itself consumes (grep regex, sub old/new, put DSL, …).
    // An underfilled run (fewer positionals than the arity — malformed mlr) leaves
    // no trailing files: saturating_sub clamps at 0 so the split never underflows.
    let last = verbs.last_mut().unwrap();
    let n_trailing = run.saturating_sub(operand_arity(t, last));
    let trailing = last.args.split_off(last.args.len() - n_trailing);
    Some(Chain { globals, verbs, trailing })
}

/// Positional operands the last verb consumes before its trailing file list.
/// `put`/`filter` take their one DSL operand only when neither `-f` nor `-e`
/// supplies the expression; either flag drops the arity to 0.
fn operand_arity(t: &Table, verb: &Verb) -> usize {
    if matches!(verb.name.text, "put" | "filter")
        && verb.args.iter().any(|a| a.text == "-f" || a.text == "-e")
    {
        return 0;
    }
    t.operand_arity(verb.name.text)
}
